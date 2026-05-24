//! procedural linear / radial gradient fill.
//!
//! gradient endpoints are bbox-relative (objectBoundingBox style); we map
//! them into pixel space against the path's bounds and build the
//! corresponding `tiny_skia::Shader`. degenerate inputs (empty/<2 stops,
//! zero-length endpoint vector, zero radius, non-finite components) fall
//! through tiny-skia's own constructor degradations and produce either a
//! solid colour or no paint - the validator catches the worst offenders
//! at config load.

use mars_style::{Colour, GradientStop};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop as TskGradientStop, LinearGradient, Paint, Pixmap, RadialGradient, Rect,
    Shader, SpreadMode, Transform,
};

pub(crate) fn draw_linear(
    pm: &mut Pixmap,
    path: &tiny_skia::Path,
    stops: &[GradientStop],
    start: [f32; 2],
    end: [f32; 2],
    alpha: f32,
    blend_mode: BlendMode,
) {
    let bounds = path.bounds();
    let p0 = bbox_point(bounds, start);
    let p1 = bbox_point(bounds, end);
    let Some(shader) = LinearGradient::new(
        p0,
        p1,
        build_stops(stops, alpha),
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    paint_with_shader(pm, path, shader, blend_mode);
}

pub(crate) fn draw_radial(
    pm: &mut Pixmap,
    path: &tiny_skia::Path,
    stops: &[GradientStop],
    center: [f32; 2],
    radius: f32,
    alpha: f32,
    blend_mode: BlendMode,
) {
    let bounds = path.bounds();
    let c = bbox_point(bounds, center);
    // radius scales by the longer bbox extent so authoring stays direction-
    // agnostic; matches the conventional objectBoundingBox interpretation.
    let extent = bounds.width().max(bounds.height());
    let r_px = radius * extent;
    if !(r_px.is_finite() && r_px > 0.0) {
        return;
    }
    // start_radius = 0 -> classic radial; end_point = start_point.
    let Some(shader) = RadialGradient::new(
        c,
        0.0,
        c,
        r_px,
        build_stops(stops, alpha),
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    paint_with_shader(pm, path, shader, blend_mode);
}

fn paint_with_shader(pm: &mut Pixmap, path: &tiny_skia::Path, shader: Shader<'static>, blend_mode: BlendMode) {
    let paint = Paint {
        shader,
        anti_alias: true,
        blend_mode,
        ..Paint::default()
    };
    pm.fill_path(path, &paint, FillRule::EvenOdd, Transform::identity(), None);
}

fn bbox_point(b: Rect, p: [f32; 2]) -> tiny_skia::Point {
    tiny_skia::Point {
        x: b.left() + p[0] * b.width(),
        y: b.top() + p[1] * b.height(),
    }
}

// sanitise + project stops into tiny-skia's vec. clamps offsets to [0, 1] and
// folds style.opacity into the per-stop alpha so a half-opacity gradient
// composes the same way as a half-opacity solid fill.
fn build_stops(stops: &[GradientStop], alpha: f32) -> Vec<TskGradientStop> {
    let a = alpha.clamp(0.0, 1.0);
    stops
        .iter()
        .map(|s| {
            let offset = s.offset.clamp(0.0, 1.0);
            TskGradientStop::new(offset, scaled_colour(s.colour, a))
        })
        .collect()
}

fn scaled_colour(c: Colour, alpha: f32) -> Color {
    let final_a = ((c.a as f32) * alpha).round().clamp(0.0, 255.0) as u8;
    Color::from_rgba8(c.r, c.g, c.b, final_a)
}

#[cfg(test)]
mod tests;
