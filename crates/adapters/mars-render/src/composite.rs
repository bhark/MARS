//! per-layer pixmap composite. produces a fresh canvas-sized pixmap, fills the
//! background, then porter-duff source-over blits each layer's premultiplied
//! bytes on top in input order. used by `mars-runtime` to merge per-layer
//! pixmaps painted in parallel into the final response image.

use mars_render_port::{Canvas, Pixmap, RenderError};
use tiny_skia::{PixmapPaint, PixmapRef, Transform};

use crate::canvas::fill_background;
use crate::pool::{self, PooledPixmap};

pub(crate) fn composite_layers(canvas: Canvas, layers: &[&Pixmap]) -> Result<Pixmap, RenderError> {
    if canvas.width == 0 || canvas.height == 0 {
        return Err(RenderError::Backend("canvas has zero dimension".into()));
    }
    for (i, layer) in layers.iter().enumerate() {
        if layer.width != canvas.width || layer.height != canvas.height {
            return Err(RenderError::Backend(format!(
                "composite layer {i}: {}x{} mismatches canvas {}x{}",
                layer.width, layer.height, canvas.width, canvas.height,
            )));
        }
    }
    let mut pm = pool::acquire(canvas.width, canvas.height)
        .ok_or_else(|| RenderError::Backend(format!("pixmap alloc {}x{}", canvas.width, canvas.height)))?;
    if let Some(bg) = canvas.background {
        fill_background(&mut pm, bg);
    }
    let paint = PixmapPaint::default();
    for layer in layers {
        let r = PixmapRef::from_bytes(layer.premultiplied_rgba(), layer.width, layer.height).ok_or_else(|| {
            RenderError::Backend(format!(
                "composite: failed to wrap layer pixmap {}x{}",
                layer.width, layer.height
            ))
        })?;
        pm.draw_pixmap(0, 0, r, &paint, Transform::identity(), None);
    }
    Ok(Pixmap::from_pooled(
        canvas.width,
        canvas.height,
        Box::new(PooledPixmap::new(pm)),
    ))
}

#[cfg(test)]
mod tests;
