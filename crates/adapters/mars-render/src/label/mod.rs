//! label compositing pipeline.
//!
//! `draw` is the orchestrator: shape and rasterise the text, optionally stamp
//! the halo, then composite the fill colour. axis-aligned labels take the
//! `AxisSampler` fast path; rotated (line-label) runs go through
//! `RotatedSampler`.

pub(crate) mod compose;
pub(crate) mod follow;
mod halo;

use mars_render_port::RenderError;
use mars_style::ResolvedLabelStyle;
use mars_text::{Fonts, measure_block};
use tiny_skia::Pixmap;

pub(crate) fn draw(
    pm: &mut Pixmap,
    anchor: (f32, f32),
    text: &str,
    style: &ResolvedLabelStyle,
    angle_rad: f32,
    fonts: &Fonts,
) -> Result<(), RenderError> {
    let block = measure_block(text, style, fonts).map_err(|e| RenderError::Backend(format!("font measure: {e}")))?;
    if block.lines.is_empty() {
        return Ok(());
    }
    let axis_aligned = angle_rad.abs() < f32::EPSILON;
    for line in &block.lines {
        let mask = mars_text::rasterise(&line.run).map_err(|e| RenderError::Backend(format!("font rasterise: {e}")))?;
        if mask.coverage.is_empty() {
            continue;
        }
        let offset = (line.x_offset, line.y_offset);
        if let Some(h) = &style.halo {
            halo::stamp(pm, &mask, anchor, h, angle_rad, offset);
        }
        if axis_aligned {
            compose::stamp_axis(pm, &mask, anchor, style.fill, offset);
        } else {
            compose::stamp_rotated(pm, &mask, anchor, style.fill, offset, angle_rad);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
