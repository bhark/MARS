//! image marker: stamp a registered raster bitmap at the marker anchor,
//! scaled so its longest side matches the marker `size` and rotated by
//! `rotation_rad` around the anchor. resolves through the same
//! `ImageRegistry` that backs `FillPaint::Image`, so the compiler's image
//! pack covers both code paths without duplication.

use mars_render_port::{ImageRegistry, RenderError};
use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::decoded_image::build_premultiplied;

pub(crate) fn draw(
    pm: &mut Pixmap,
    anchor: (f32, f32),
    rotation_rad: f32,
    name: &str,
    size: f32,
    opacity: f32,
    images: &dyn ImageRegistry,
) -> Result<(), RenderError> {
    if !(size.is_finite() && size > 0.0) {
        return Ok(());
    }
    let image = images
        .get(name)
        .ok_or_else(|| RenderError::ImageNotFound { name: name.into() })?;
    if image.width == 0 || image.height == 0 {
        return Err(RenderError::Backend(format!("image marker `{name}` is zero-sized")));
    }
    let tile = build_premultiplied(&image)?;

    // scale so the longest side matches `size`, preserving aspect ratio.
    let long = image.width.max(image.height) as f32;
    let s = size / long;
    let dw = image.width as f32 * s;
    let dh = image.height as f32 * s;

    // centre the bitmap on the anchor, then rotate around the anchor when
    // an angle is set. transform composition order is tile-space -> scale
    // -> translate-to-centre -> rotate.
    let tx = anchor.0 - dw * 0.5;
    let ty = anchor.1 - dh * 0.5;
    let centred = Transform::from_translate(tx, ty).pre_scale(s, s);
    let transform = if rotation_rad.abs() > f32::EPSILON {
        Transform::from_rotate_at(rotation_rad.to_degrees(), anchor.0, anchor.1).pre_concat(centred)
    } else {
        centred
    };

    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };
    pm.draw_pixmap(0, 0, tile.as_ref(), &paint, transform, None);
    Ok(())
}

#[cfg(test)]
mod tests;
