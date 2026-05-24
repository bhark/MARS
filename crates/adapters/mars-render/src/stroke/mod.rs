//! polyline stroke pipeline.
//!
//! takes a `ResolvedStroke` (already opacity-folded and sub-pixel-clamped)
//! and emits one (or more, for per-segment colour cycles) tiny-skia stroke
//! passes. supports parallel-offset via `path_offset` when `offset_px != 0`.
//! when `stroke_gap` is set, the `gap` submodule stamps the parent style's
//! marker along the line.

pub(crate) mod dash;
pub(crate) mod gap;

use mars_render_port::Path as PortPath;
use mars_style::Colour;
use tiny_skia::{BlendMode, Paint, Pixmap, Stroke, Transform};

use crate::canvas::scaled_alpha;
use crate::path::build_path;
use crate::path_offset::offset_polyline;
use crate::prepare::ResolvedStroke;

pub(crate) fn draw(
    pm: &mut Pixmap,
    port_path: &PortPath,
    tsk_path: &tiny_skia::Path,
    stroke: &ResolvedStroke,
    blend_mode: BlendMode,
) {
    let offset_path = if stroke.offset_px != 0.0 {
        offset_polyline(port_path, stroke.offset_px).and_then(|p| build_path(&p))
    } else {
        None
    };
    let path: &tiny_skia::Path = offset_path.as_ref().map(|p| p.as_path()).unwrap_or(tsk_path);

    match (stroke.dash.as_deref(), stroke.dash_colors.as_deref()) {
        // per-segment colour cycle: render one pass per colour, distributing
        // them evenly across the dash cycle. with N colours the k-th pass is
        // phase-shifted by k * cycle_len / N relative to the base offset, so
        // each colour lands in a distinct slot of the repeating pattern.
        (Some(dashes), Some(colors)) if !colors.is_empty() => {
            let cycle_len: f32 = dashes.iter().sum();
            let n = colors.len() as f32;
            for (k, colour) in colors.iter().enumerate() {
                let phase = stroke.dash_offset - (k as f32) * cycle_len / n;
                draw_one(pm, path, stroke, *colour, dashes, phase, blend_mode);
            }
        }
        (Some(dashes), _) => {
            draw_one(pm, path, stroke, stroke.colour, dashes, stroke.dash_offset, blend_mode);
        }
        (None, _) => {
            draw_one(pm, path, stroke, stroke.colour, &[], 0.0, blend_mode);
        }
    }
}

fn draw_one(
    pm: &mut Pixmap,
    path: &tiny_skia::Path,
    stroke: &ResolvedStroke,
    colour: Colour,
    dashes: &[f32],
    dash_offset: f32,
    blend_mode: BlendMode,
) {
    let mut paint = Paint::default();
    paint.set_color(scaled_alpha(colour, stroke.alpha));
    paint.anti_alias = true;
    paint.blend_mode = blend_mode;

    let dash = if dashes.is_empty() {
        None
    } else {
        dash::build(dashes, dash_offset)
    };
    let tsk_stroke = Stroke {
        width: stroke.width,
        line_cap: stroke.cap,
        line_join: stroke.join,
        dash,
        ..Stroke::default()
    };
    pm.stroke_path(path, &paint, &tsk_stroke, Transform::identity(), None);
}

#[cfg(test)]
mod tests;
