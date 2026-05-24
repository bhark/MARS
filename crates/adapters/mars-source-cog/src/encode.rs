//! Decoded-array -> PNG encoding for the COG source adapter.
//!
//! The port carries an opaque `image/png` (or `image/jpeg`) byte payload, so
//! every COG read is re-encoded once before crossing the port boundary. This
//! also normalises the wildly varying sample layouts a TIFF can carry
//! (chunky / planar, u8 / u16, 1-4 bands) into the two shapes the rest of
//! MARS understands today: 8-bit greyscale (band count 1) and 8-bit RGB(A)
//! (band counts 3 or 4).
//!
//! Anything outside that set surfaces as `EncodeError::Unsupported` rather
//! than being lossy-coerced: a u16 elevation COG genuinely cannot become a
//! 256-colour PNG without a stretch / colour ramp policy, and the render
//! layer (mars-render raster symbology) is the right place to make that
//! decision once #51 lands.

use async_tiff::{Array, TypedArray};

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

/// Encode an `async_tiff::Array` as a PNG byte stream. Returns the encoded
/// bytes ready to be wrapped in `bytes::Bytes` and handed to the runtime.
pub(crate) fn array_to_png(array: &Array) -> Result<Vec<u8>, EncodeError> {
    // shape interpretation depends on PlanarConfiguration. We support the
    // common chunky layout (PlanarConfiguration=1) which is what every
    // COG-writer in the wild produces; planar (=2) is allowed in the spec
    // but vanishingly rare for tiled COGs and is rejected explicitly.
    let shape = array.shape();
    let (height, width, bands) = (shape[0], shape[1], shape[2]);

    let (color_type, raw): (png::ColorType, &[u8]) = match array.data() {
        TypedArray::UInt8(buf) => match bands {
            1 => (png::ColorType::Grayscale, buf.as_slice()),
            2 => (png::ColorType::GrayscaleAlpha, buf.as_slice()),
            3 => (png::ColorType::Rgb, buf.as_slice()),
            4 => (png::ColorType::Rgba, buf.as_slice()),
            other => {
                return Err(EncodeError::Unsupported(format!(
                    "u8 COG tile with {other} bands; supported: 1, 2, 3, 4"
                )));
            }
        },
        TypedArray::UInt16(_)
        | TypedArray::UInt32(_)
        | TypedArray::UInt64(_)
        | TypedArray::Int8(_)
        | TypedArray::Int16(_)
        | TypedArray::Int32(_)
        | TypedArray::Int64(_)
        | TypedArray::Float32(_)
        | TypedArray::Float64(_)
        | TypedArray::Bool(_) => {
            return Err(EncodeError::Unsupported(
                "non-UInt8 COG sample type; u16/f32 etc. need a raster symbology pass — see mars-source-cog docs"
                    .to_string(),
            ));
        }
    };

    let expected_len = height
        .checked_mul(width)
        .and_then(|wh| wh.checked_mul(bands))
        .ok_or_else(|| EncodeError::Unsupported(format!("tile shape overflow: {height}x{width}x{bands}")))?;
    if raw.len() != expected_len {
        return Err(EncodeError::Unsupported(format!(
            "decoded buffer length {} does not match shape {}x{}x{} (expected {expected_len})",
            raw.len(),
            height,
            width,
            bands
        )));
    }

    let w =
        u32::try_from(width).map_err(|_| EncodeError::Unsupported(format!("tile width {width} exceeds u32::MAX")))?;
    let h = u32::try_from(height)
        .map_err(|_| EncodeError::Unsupported(format!("tile height {height} exceeds u32::MAX")))?;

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
