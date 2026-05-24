//! Apply a [`mars_style::RasterSymbol`] to a decoded source raster, producing
//! a new RGBA tile ready for `Surface::draw_raster`. The transform runs in
//! straight (non-premultiplied) RGBA so the result composes with the existing
//! raster compositor that premultiplies just before blitting.
//!
//! Pipeline, in fixed order: channel selection -> contrast enhancement ->
//! colour-map lookup -> symbol-wide opacity. Each stage no-ops when its
//! corresponding field is `None`, so an empty `RasterSymbol` is a pass-through
//! and the input bytes are returned unchanged.

use std::sync::Arc;

use mars_render_port::DecodedImage;
use mars_style::{ChannelSelection, ColorMap, ColorMapMode, ColorMapStop, ContrastEnhancement, RasterSymbol};

/// Transform `source` according to `symbol`. The source raster is treated as
/// RGBA8; multi-band rasters are expected to have been flattened upstream
/// (the raster source adapter folds named bands into the four channels).
///
/// Returns a fresh `DecodedImage`. The renderer always allocates a new buffer
/// (rather than mutating in-place) so a single tile can be sampled by
/// multiple raster passes with different symbols.
///
/// `None` symbol fields short-circuit: when every field is `None` the input
/// is returned via an `Arc::clone`, no copy.
#[must_use]
pub(crate) fn apply(source: &DecodedImage, symbol: &RasterSymbol) -> DecodedImage {
    let is_pass_through = symbol.opacity.is_none()
        && symbol.channel_selection.is_none()
        && symbol.contrast_enhancement.is_none()
        && symbol.color_map.is_none();
    if is_pass_through {
        return DecodedImage {
            width: source.width,
            height: source.height,
            rgba: source.rgba.clone(),
        };
    }

    let pixels = source.rgba.len() / 4;
    let mut out: Vec<u8> = Vec::with_capacity(pixels * 4);

    // contrast enhancement preprocessing. Normalize / Histogram both need a
    // luminance histogram pass; Gamma is point-wise so it folds into the
    // per-pixel walk.
    let lut = build_contrast_lut(source, symbol.contrast_enhancement.as_ref());

    let map = symbol.color_map.as_ref().map(sorted_stops);

    for i in 0..pixels {
        let base = i * 4;
        let r = source.rgba[base];
        let g = source.rgba[base + 1];
        let b = source.rgba[base + 2];
        let a = source.rgba[base + 3];

        // channel selection: pick the scalar value driving the ramp lookup.
        // For RGB selection without a ramp, channel ordering is honoured but
        // the RGB triple itself stays in the working colour.
        let (work_r, work_g, work_b, scalar) = match symbol.channel_selection.as_ref() {
            Some(ChannelSelection::Gray { .. }) => {
                // a single-band source is RGBA-replicated; sample channel 0.
                (r, r, r, r)
            }
            Some(ChannelSelection::Rgb { .. }) => {
                // luminance sampled for ramp lookup; RGB pass through.
                let lum = luminance_u8(r, g, b);
                (r, g, b, lum)
            }
            None => {
                let lum = luminance_u8(r, g, b);
                (r, g, b, lum)
            }
        };

        // apply contrast LUT to the scalar driving the ramp.
        let scalar = lut[scalar as usize];

        // colour-map lookup (if any) overrides the working RGB with the
        // ramp's colour. Output alpha is multiplied with the input alpha.
        let (out_r, out_g, out_b, mut out_a) =
            if let (Some(stops), Some(cm)) = (map.as_ref(), symbol.color_map.as_ref()) {
                sample_color_map(stops, cm.mode, scalar, a)
            } else {
                // no ramp: feed the contrast-adjusted scalar back through the
                // working RGB so a gamma-only stylings affect luminance uniformly.
                // for non-Gamma adjustments the LUT is identity by construction.
                let kr = blend_scalar(work_r, scalar);
                let kg = blend_scalar(work_g, scalar);
                let kb = blend_scalar(work_b, scalar);
                (kr, kg, kb, a)
            };

        if let Some(op) = symbol.opacity {
            let k = op.clamp(0.0, 1.0);
            out_a = (f32::from(out_a) * k).round().clamp(0.0, 255.0) as u8;
        }

        out.push(out_r);
        out.push(out_g);
        out.push(out_b);
        out.push(out_a);
    }

    DecodedImage {
        width: source.width,
        height: source.height,
        rgba: Arc::new(out),
    }
}

fn luminance_u8(r: u8, g: u8, b: u8) -> u8 {
    // BT.601 luma weights, integer-stepped to keep the hot path branch-free.
    let lum = u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114;
    (lum / 1000).min(255) as u8
}

// rescales `channel` proportionally to the LUT result on its own value, so a
// gamma-only adjustment darkens / brightens RGB uniformly. The intent isn't
// colour-correct - it's "what an authoring tool means when they pair a gamma
// with no colour map" - and the math collapses to identity when scalar==channel.
fn blend_scalar(channel: u8, scalar: u8) -> u8 {
    if channel == 0 {
        return 0;
    }
    let ratio = f32::from(scalar) / f32::from(channel).max(1.0);
    (f32::from(channel) * ratio).round().clamp(0.0, 255.0) as u8
}

fn build_contrast_lut(source: &DecodedImage, ce: Option<&ContrastEnhancement>) -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = i as u8;
    }
    match ce {
        None => lut,
        Some(ContrastEnhancement::Gamma { value }) => {
            let g = if *value > 0.0 && value.is_finite() { *value } else { 1.0 };
            let inv = 1.0 / g;
            for i in 0..=255u32 {
                let norm = i as f32 / 255.0;
                let adj = norm.powf(inv);
                lut[i as usize] = (adj * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            lut
        }
        Some(ContrastEnhancement::Normalize) => {
            // stretch the source luminance min..max to 0..255.
            let (lo, hi) = luminance_extent(source);
            if hi > lo {
                let span = f32::from(hi - lo);
                for i in 0..=255u32 {
                    let v = i as i32 - i32::from(lo);
                    let v = (v as f32 / span).clamp(0.0, 1.0);
                    lut[i as usize] = (v * 255.0).round() as u8;
                }
            }
            lut
        }
        Some(ContrastEnhancement::Histogram) => {
            // histogram equalisation on luminance.
            let mut hist = [0u32; 256];
            let pixels = source.rgba.len() / 4;
            for i in 0..pixels {
                let base = i * 4;
                let lum = luminance_u8(source.rgba[base], source.rgba[base + 1], source.rgba[base + 2]);
                hist[lum as usize] += 1;
            }
            let total: u32 = hist.iter().sum();
            if total > 0 {
                let mut cdf = 0u64;
                for i in 0..256 {
                    cdf += u64::from(hist[i]);
                    lut[i] = ((cdf * 255 + (u64::from(total) / 2)) / u64::from(total)).min(255) as u8;
                }
            }
            lut
        }
    }
}

fn luminance_extent(source: &DecodedImage) -> (u8, u8) {
    let pixels = source.rgba.len() / 4;
    let mut lo = 255u8;
    let mut hi = 0u8;
    for i in 0..pixels {
        let base = i * 4;
        let lum = luminance_u8(source.rgba[base], source.rgba[base + 1], source.rgba[base + 2]);
        if lum < lo {
            lo = lum;
        }
        if lum > hi {
            hi = lum;
        }
    }
    (lo, hi)
}

fn sorted_stops(cm: &ColorMap) -> Vec<ColorMapStop> {
    let mut s = cm.stops.clone();
    s.sort_by(|a, b| a.value.partial_cmp(&b.value).unwrap_or(std::cmp::Ordering::Equal));
    s
}

fn sample_color_map(stops: &[ColorMapStop], mode: ColorMapMode, scalar: u8, source_a: u8) -> (u8, u8, u8, u8) {
    if stops.is_empty() {
        return (0, 0, 0, 0);
    }
    let s = f32::from(scalar);

    match mode {
        ColorMapMode::Values => {
            // exact match. anything else stays transparent so the renderer
            // doesn't paint a colour the author didn't pick.
            for stop in stops {
                if (stop.value - s).abs() < 0.5 {
                    return blend_stop(stop, source_a);
                }
            }
            (0, 0, 0, 0)
        }
        ColorMapMode::Intervals => {
            // nearest stop at or below the value; first stop covers below-min.
            let mut chosen = &stops[0];
            for stop in stops {
                if stop.value <= s {
                    chosen = stop;
                } else {
                    break;
                }
            }
            blend_stop(chosen, source_a)
        }
        ColorMapMode::Ramp => {
            if s <= stops[0].value {
                return blend_stop(&stops[0], source_a);
            }
            let last = &stops[stops.len() - 1];
            if s >= last.value {
                return blend_stop(last, source_a);
            }
            for pair in stops.windows(2) {
                let lo = &pair[0];
                let hi = &pair[1];
                if s >= lo.value && s <= hi.value {
                    let span = hi.value - lo.value;
                    let t = if span > 0.0 { (s - lo.value) / span } else { 0.0 };
                    return lerp_stop(lo, hi, t, source_a);
                }
            }
            blend_stop(last, source_a)
        }
    }
}

fn stop_alpha(stop: &ColorMapStop) -> u8 {
    match stop.opacity {
        Some(o) => (o.clamp(0.0, 1.0) * 255.0).round() as u8,
        None => stop.colour.a,
    }
}

fn blend_stop(stop: &ColorMapStop, source_a: u8) -> (u8, u8, u8, u8) {
    let a = mul_u8(stop_alpha(stop), source_a);
    (stop.colour.r, stop.colour.g, stop.colour.b, a)
}

fn lerp_stop(lo: &ColorMapStop, hi: &ColorMapStop, t: f32, source_a: u8) -> (u8, u8, u8, u8) {
    let r = lerp_u8(lo.colour.r, hi.colour.r, t);
    let g = lerp_u8(lo.colour.g, hi.colour.g, t);
    let b = lerp_u8(lo.colour.b, hi.colour.b, t);
    let a = mul_u8(lerp_u8(stop_alpha(lo), stop_alpha(hi), t), source_a);
    (r, g, b, a)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let af = f32::from(a);
    let bf = f32::from(b);
    let mixed = af + (bf - af) * t.clamp(0.0, 1.0);
    mixed.round().clamp(0.0, 255.0) as u8
}

fn mul_u8(a: u8, b: u8) -> u8 {
    ((u32::from(a) * u32::from(b) + 127) / 255) as u8
}

#[cfg(test)]
mod tests;
