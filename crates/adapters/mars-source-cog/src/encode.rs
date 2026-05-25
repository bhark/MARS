//! Decoded-array -> port-level [`RasterTile`] conversion for the COG adapter.
//!
//! u8 tiles are PNG-encoded (the historical, byte-stable wire shape every
//! caller already understands). Non-u8 tiles cross the port as a typed
//! [`RasterTile::Scalar`] so the runtime can fold them into RGBA via a
//! `RasterSymbol` colour ramp without paying a PNG roundtrip - a u16
//! elevation COG genuinely cannot become a 256-colour PNG without a
//! stretch / colour ramp policy, and the render layer is the right place
//! to make that decision.

use async_tiff::{Array, TypedArray};
use mars_source::{RasterTile, TileSamples};

/// Encoding failure surface. Wrapped into
/// `SourceError::Backend { what: "cog.tile.encode_png", source }` at the
/// call site so the caller sees the same error shape as every other
/// backend-side fault.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    /// PNG encoder rejected the buffer (almost always a programmer error in
    /// the layout calculation below).
    #[error("png encode: {0}")]
    Png(#[from] png::EncodingError),
    /// COG array shape / data-type combo we do not handle today.
    #[error("unsupported COG tile shape: {0}")]
    Unsupported(String),
}

/// Convert an `async_tiff::Array` into a port-level [`RasterTile`].
/// `nodata` is plumbed through verbatim for typed arms; the u8 PNG arm
/// drops it because PNG has no concept of nodata (callers can still
/// surface transparency via the alpha channel).
pub(crate) fn array_to_tile(array: &Array, nodata: Option<f64>) -> Result<RasterTile, EncodeError> {
    // shape interpretation depends on PlanarConfiguration. We support the
    // common chunky layout (PlanarConfiguration=1) which is what every
    // COG-writer in the wild produces; planar (=2) is allowed in the spec
    // but vanishingly rare for tiled COGs and rejected here.
    let shape = array.shape();
    let (height, width, bands) = (shape[0], shape[1], shape[2]);
    let pixel_count = height
        .checked_mul(width)
        .ok_or_else(|| EncodeError::Unsupported(format!("tile shape overflow: {height}x{width}")))?;
    let expected_len = pixel_count
        .checked_mul(bands)
        .ok_or_else(|| EncodeError::Unsupported(format!("tile shape overflow: {height}x{width}x{bands}")))?;

    let w =
        u32::try_from(width).map_err(|_| EncodeError::Unsupported(format!("tile width {width} exceeds u32::MAX")))?;
    let h = u32::try_from(height)
        .map_err(|_| EncodeError::Unsupported(format!("tile height {height} exceeds u32::MAX")))?;
    let b =
        u32::try_from(bands).map_err(|_| EncodeError::Unsupported(format!("tile bands {bands} exceeds u32::MAX")))?;

    match array.data() {
        TypedArray::UInt8(buf) => {
            if buf.len() != expected_len {
                return Err(EncodeError::Unsupported(format!(
                    "decoded buffer length {} does not match shape {height}x{width}x{bands} (expected {expected_len})",
                    buf.len()
                )));
            }
            let bytes = u8_to_png(buf.as_slice(), w, h, bands)?;
            Ok(RasterTile::Encoded {
                bytes: bytes::Bytes::from(bytes),
                content_type: "image/png",
            })
        }
        other => {
            let samples = typed_to_samples(other, expected_len)?;
            Ok(RasterTile::Scalar {
                width: w,
                height: h,
                bands: b,
                samples,
                nodata,
            })
        }
    }
}

fn u8_to_png(raw: &[u8], w: u32, h: u32, bands: usize) -> Result<Vec<u8>, EncodeError> {
    let color_type = match bands {
        1 => png::ColorType::Grayscale,
        2 => png::ColorType::GrayscaleAlpha,
        3 => png::ColorType::Rgb,
        4 => png::ColorType::Rgba,
        other => {
            return Err(EncodeError::Unsupported(format!(
                "u8 COG tile with {other} bands; supported: 1, 2, 3, 4"
            )));
        }
    };
    let mut out = Vec::with_capacity(raw.len() / 2);
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(color_type);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(raw)?;
    }
    Ok(out)
}

fn typed_to_samples(t: &TypedArray, expected_len: usize) -> Result<TileSamples, EncodeError> {
    let got = match t {
        TypedArray::UInt8(_) => unreachable!("u8 handled by caller"),
        TypedArray::UInt16(v) => {
            check_len(v.len(), expected_len, "u16")?;
            TileSamples::U16(v.as_slice().to_vec())
        }
        TypedArray::Int16(v) => {
            check_len(v.len(), expected_len, "i16")?;
            TileSamples::I16(v.as_slice().to_vec())
        }
        TypedArray::UInt32(v) => {
            check_len(v.len(), expected_len, "u32")?;
            TileSamples::U32(v.as_slice().to_vec())
        }
        TypedArray::Int32(v) => {
            check_len(v.len(), expected_len, "i32")?;
            TileSamples::I32(v.as_slice().to_vec())
        }
        TypedArray::Float32(v) => {
            check_len(v.len(), expected_len, "f32")?;
            TileSamples::F32(v.as_slice().to_vec())
        }
        TypedArray::Float64(v) => {
            check_len(v.len(), expected_len, "f64")?;
            TileSamples::F64(v.as_slice().to_vec())
        }
        TypedArray::Int8(_) | TypedArray::UInt64(_) | TypedArray::Int64(_) | TypedArray::Bool(_) => {
            return Err(EncodeError::Unsupported(
                "COG sample type (i8 / u64 / i64 / bool) not supported by the runtime ramp".to_string(),
            ));
        }
    };
    Ok(got)
}

fn check_len(got: usize, expected: usize, kind: &'static str) -> Result<(), EncodeError> {
    if got != expected {
        return Err(EncodeError::Unsupported(format!(
            "{kind} decoded buffer length {got} does not match expected {expected}"
        )));
    }
    Ok(())
}
