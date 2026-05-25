//! Tile -> [`DecodedImage`] decoding. Two input shapes are handled:
//!
//! * [`RasterTile::Encoded`] (PNG / JPEG / WebP) - dispatched on content
//!   type, identical semantics to the legacy `decode_to_rgba`.
//! * [`RasterTile::Scalar`] (u8 / u16 / i16 / u32 / i32 / f32 / f64) - the
//!   runtime folds typed scalar samples into RGBA so the renderer's blit
//!   path never has to grow a typed-array variant. When the caller passes
//!   a `RasterSymbol` with a `color_map`, the ramp is sampled directly
//!   against the source values (not a quantised 8-bit proxy). When no
//!   `color_map` is configured, the runtime falls back to a min/max
//!   linear stretch into grayscale so a u16 / f32 COG still produces a
//!   viewable tile under the default symbol.
//!
//! Centralising decode keeps the image registry and raster-tile render
//! path from diverging on subtle decode semantics.

use std::sync::Arc;

use mars_render_port::DecodedImage;
use mars_source::{RasterTile, TileSamples};
use mars_style::{ColorMap, ColorMapMode, ColorMapStop, RasterSymbol};

/// Decode a port-level [`RasterTile`] into a runtime-side RGBA
/// [`DecodedImage`]. `symbol` is consulted only for the `Scalar` arm; the
/// `Encoded` arm goes through the existing PNG / JPEG decoders and is
/// byte-identical to the pre-redesign path.
pub(crate) fn tile_to_decoded_image(tile: &RasterTile, symbol: Option<&RasterSymbol>) -> Result<DecodedImage, String> {
    match tile {
        RasterTile::Encoded { bytes, content_type } => decode_to_rgba(bytes, content_type),
        RasterTile::Scalar {
            width,
            height,
            bands,
            samples,
            nodata,
        } => scalar_to_decoded_image(*width, *height, *bands, samples, *nodata, symbol),
    }
}

/// Decode encoded image bytes into straight RGBA, dispatching on the
/// caller-provided media type. Unknown / unsupported types surface as a
/// `Err` string the caller wraps into its local error type.
pub(crate) fn decode_to_rgba(bytes: &[u8], content_type: &str) -> Result<DecodedImage, String> {
    match content_type {
        "image/png" => decode_png_to_rgba(bytes),
        "image/jpeg" => decode_jpeg_to_rgba(bytes),
        other => Err(format!("unsupported tile content type {other:?}")),
    }
}

/// Decode PNG bytes into straight RGBA. Handles every channel layout the
/// `png` crate exposes (Rgb / Rgba / Grayscale / GrayscaleAlpha); palette
/// and 16-bit variants are not normalised here and surface as an explicit
/// error so the gap is visible.
pub(crate) fn decode_png_to_rgba(bytes: &[u8]) -> Result<DecodedImage, String> {
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = dec.read_info().map_err(|e| format!("png header: {e}"))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "png buffer size unknown".to_string())?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("png frame: {e}"))?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(buf.len() / 3 * 4);
            for px in buf.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(buf.len() * 4);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(buf.len() * 2);
            for px in buf.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        other => return Err(format!("unsupported png colour type {other:?}")),
    };
    Ok(DecodedImage {
        width: info.width,
        height: info.height,
        rgba: Arc::new(rgba),
    })
}

/// Decode JPEG bytes into straight RGBA. zune-jpeg yields interleaved RGB
/// (alpha is synthesised as opaque) so XYZ tile sources serving JPEG can
/// composite alongside PNG without alpha drift.
pub(crate) fn decode_jpeg_to_rgba(bytes: &[u8]) -> Result<DecodedImage, String> {
    let mut decoder = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(bytes));
    decoder.decode_headers().map_err(|e| format!("jpeg headers: {e}"))?;
    let (width, height) = decoder
        .dimensions()
        .ok_or_else(|| "jpeg dimensions unavailable".to_string())?;
    let rgb = decoder.decode().map_err(|e| format!("jpeg decode: {e}"))?;
    let expected = width.checked_mul(height).and_then(|n| n.checked_mul(3)).unwrap_or(0);
    if rgb.len() != expected {
        return Err(format!(
            "jpeg buffer length {} does not match {}x{}x3",
            rgb.len(),
            width,
            height
        ));
    }
    let mut out = Vec::with_capacity(width.saturating_mul(height).saturating_mul(4));
    for px in rgb.chunks_exact(3) {
        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    let w = u32::try_from(width).map_err(|_| "jpeg width exceeds u32".to_string())?;
    let h = u32::try_from(height).map_err(|_| "jpeg height exceeds u32".to_string())?;
    Ok(DecodedImage {
        width: w,
        height: h,
        rgba: Arc::new(out),
    })
}

/// Fold a typed scalar tile into straight RGBA. The fixed pipeline:
///   1. read the per-pixel scalar (first band; multi-band non-u8 sources
///      collapse to the first sample because no SLD `ChannelSelection` on
///      a scalar source can ask for anything else without bands being
///      named at the source);
///   2. apply the optional `RasterSymbol::color_map` against the *source*
///      value, OR fall back to a min/max linear stretch into grayscale;
///   3. apply the optional `RasterSymbol::opacity` multiplier;
///   4. treat any pixel whose first sample equals `nodata` as transparent.
///
/// u8 scalar input is the cheap zero-roundtrip path - 1/3/4 band layouts
/// reshape directly into RGBA in the same way the PNG decoder above
/// would, without paying the encode+decode dance.
fn scalar_to_decoded_image(
    width: u32,
    height: u32,
    bands: u32,
    samples: &TileSamples,
    nodata: Option<f64>,
    symbol: Option<&RasterSymbol>,
) -> Result<DecodedImage, String> {
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("scalar tile shape overflow: {width}x{height}"))?;
    let bands_usize = bands as usize;
    if bands == 0
        || bands_usize
            .checked_mul(pixel_count)
            .map(|n| n != samples.len())
            .unwrap_or(true)
    {
        return Err(format!(
            "scalar tile sample count {} mismatched with {}x{}x{}",
            samples.len(),
            height,
            width,
            bands
        ));
    }

    // u8 fast path: layout matches the historical PNG decode output for
    // 1 / 2 / 3 / 4 bands. This keeps the runtime byte-identical with the
    // u8-via-PNG path - the PNG roundtrip is purely an optimisation
    // opportunity for a follow-up.
    if let TileSamples::U8(buf) = samples {
        let rgba = match bands {
            1 => {
                let mut out = Vec::with_capacity(buf.len() * 4);
                for &g in buf {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            2 => {
                let mut out = Vec::with_capacity(buf.len() * 2);
                for px in buf.chunks_exact(2) {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            3 => {
                let mut out = Vec::with_capacity(buf.len() / 3 * 4);
                for px in buf.chunks_exact(3) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            4 => buf.clone(),
            other => {
                return Err(format!("u8 scalar tile with {other} bands; supported: 1, 2, 3, 4"));
            }
        };
        let mut img = DecodedImage {
            width,
            height,
            rgba: Arc::new(rgba),
        };
        // u8 nodata + opacity composing happens on the materialised RGBA.
        if nodata.is_some() || symbol.and_then(|s| s.opacity).is_some() {
            img = apply_nodata_and_opacity_u8(img, samples, bands, nodata, symbol);
        }
        return Ok(img);
    }

    // non-u8: collapse to first-band scalar, apply the colour map (or a
    // default linear stretch into grayscale when none is configured).
    let pixels = scalar_pixels(samples, bands_usize, pixel_count);
    let color_map = symbol.and_then(|s| s.color_map.as_ref());
    let (lo, hi) = if color_map.is_some() {
        (0.0_f64, 0.0_f64) // unused when colour map drives output
    } else {
        scalar_extent(&pixels, nodata)
    };
    let stops_sorted = color_map.map(sorted_stops);

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for &value in &pixels {
        let is_nodata = nodata.is_some_and(|n| values_match(value, n));
        let (r, g, b, mut a) = if is_nodata {
            (0u8, 0u8, 0u8, 0u8)
        } else if let (Some(map), Some(cm)) = (stops_sorted.as_ref(), color_map) {
            sample_color_map(map, cm.mode, value)
        } else {
            let v = stretch(value, lo, hi);
            (v, v, v, 255)
        };
        if let Some(sym) = symbol
            && let Some(op) = sym.opacity
        {
            let k = op.clamp(0.0, 1.0);
            a = (f32::from(a) * k).round().clamp(0.0, 255.0) as u8;
        }
        rgba.push(r);
        rgba.push(g);
        rgba.push(b);
        rgba.push(a);
    }

    Ok(DecodedImage {
        width,
        height,
        rgba: Arc::new(rgba),
    })
}

fn apply_nodata_and_opacity_u8(
    mut img: DecodedImage,
    samples: &TileSamples,
    bands: u32,
    nodata: Option<f64>,
    symbol: Option<&RasterSymbol>,
) -> DecodedImage {
    let opacity = symbol.and_then(|s| s.opacity);
    let TileSamples::U8(buf) = samples else { return img };
    let bands_usize = bands as usize;
    let rgba = Arc::make_mut(&mut img.rgba);
    let pixels = rgba.len() / 4;
    for i in 0..pixels {
        let first = buf[i * bands_usize];
        let is_nodata = nodata.is_some_and(|n| values_match(f64::from(first), n));
        if is_nodata {
            rgba[i * 4 + 3] = 0;
        }
        if let Some(op) = opacity {
            let k = op.clamp(0.0, 1.0);
            let a = rgba[i * 4 + 3];
            rgba[i * 4 + 3] = (f32::from(a) * k).round().clamp(0.0, 255.0) as u8;
        }
    }
    img
}

fn scalar_pixels(samples: &TileSamples, bands: usize, pixel_count: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(pixel_count);
    match samples {
        TileSamples::U8(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::U16(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::I16(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::U32(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::I32(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::F32(v) => out.extend((0..pixel_count).map(|i| f64::from(v[i * bands]))),
        TileSamples::F64(v) => out.extend((0..pixel_count).map(|i| v[i * bands])),
    }
    out
}

fn scalar_extent(pixels: &[f64], nodata: Option<f64>) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &v in pixels {
        if !v.is_finite() {
            continue;
        }
        if nodata.is_some_and(|n| values_match(v, n)) {
            continue;
        }
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return (0.0, 1.0);
    }
    (lo, hi)
}

fn stretch(value: f64, lo: f64, hi: f64) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    let span = hi - lo;
    if span <= 0.0 {
        return 0;
    }
    let t = ((value - lo) / span).clamp(0.0, 1.0);
    (t * 255.0).round() as u8
}

fn values_match(value: f64, nodata: f64) -> bool {
    if nodata.is_nan() {
        value.is_nan()
    } else {
        // a tight relative tolerance keeps integer nodata exact while
        // allowing FP round-trips through the float-cast tile pixel
        // accessor (e.g. GDAL writes -9999 as a string, parses as -9999.0).
        (value - nodata).abs() <= f64::EPSILON * nodata.abs().max(1.0)
    }
}

fn sorted_stops(cm: &ColorMap) -> Vec<ColorMapStop> {
    let mut s = cm.stops.clone();
    s.sort_by(|a, b| a.value.partial_cmp(&b.value).unwrap_or(std::cmp::Ordering::Equal));
    s
}

fn sample_color_map(stops: &[ColorMapStop], mode: ColorMapMode, value: f64) -> (u8, u8, u8, u8) {
    if stops.is_empty() {
        return (0, 0, 0, 0);
    }
    let v = value as f32;
    match mode {
        ColorMapMode::Values => {
            for stop in stops {
                if (stop.value - v).abs() < 0.5 {
                    return stop_to_rgba(stop);
                }
            }
            (0, 0, 0, 0)
        }
        ColorMapMode::Intervals => {
            let mut chosen = &stops[0];
            for stop in stops {
                if stop.value <= v {
                    chosen = stop;
                } else {
                    break;
                }
            }
            stop_to_rgba(chosen)
        }
        ColorMapMode::Ramp => {
            if v <= stops[0].value {
                return stop_to_rgba(&stops[0]);
            }
            let last = &stops[stops.len() - 1];
            if v >= last.value {
                return stop_to_rgba(last);
            }
            for pair in stops.windows(2) {
                let lo = &pair[0];
                let hi = &pair[1];
                if v >= lo.value && v <= hi.value {
                    let span = hi.value - lo.value;
                    let t = if span > 0.0 { (v - lo.value) / span } else { 0.0 };
                    return lerp_stop(lo, hi, t);
                }
            }
            stop_to_rgba(last)
        }
    }
}

fn stop_to_rgba(stop: &ColorMapStop) -> (u8, u8, u8, u8) {
    let a = match stop.opacity {
        Some(o) => (o.clamp(0.0, 1.0) * 255.0).round() as u8,
        None => stop.colour.a,
    };
    (stop.colour.r, stop.colour.g, stop.colour.b, a)
}

fn lerp_stop(lo: &ColorMapStop, hi: &ColorMapStop, t: f32) -> (u8, u8, u8, u8) {
    let r = lerp_u8(lo.colour.r, hi.colour.r, t);
    let g = lerp_u8(lo.colour.g, hi.colour.g, t);
    let b = lerp_u8(lo.colour.b, hi.colour.b, t);
    let (_, _, _, alo) = stop_to_rgba(lo);
    let (_, _, _, ahi) = stop_to_rgba(hi);
    let a = lerp_u8(alo, ahi, t);
    (r, g, b, a)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let af = f32::from(a);
    let bf = f32::from(b);
    let mixed = af + (bf - af) * t.clamp(0.0, 1.0);
    mixed.round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests;
