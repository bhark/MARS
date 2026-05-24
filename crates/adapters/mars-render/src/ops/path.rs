//! `DrawOp::Path` handler. assembles the fill + stroke pipeline using
//! `prepare`, `fill`, and `stroke`. uses even-odd fill rule (matches
//! mapserver/qgis expectations for self-intersecting symbol geometry;
//! non-zero would change the visual outcome of holes-as-CCW-rings produced
//! upstream).

use mars_render_port::{ImageRegistry, Path as PortPath, RenderError};
use mars_style::ResolvedStyle;
use mars_text::Fonts;
use tiny_skia::Pixmap;

use crate::fill;
use crate::path::{build_path, has_closed_subpath};
use crate::prepare;
use crate::stroke;

pub(crate) fn draw(
    pm: &mut Pixmap,
    path: &PortPath,
    style: &ResolvedStyle,
    fonts: &Fonts,
    images: &dyn ImageRegistry,
) -> Result<(), RenderError> {
    let Some(tsk_path) = build_path(path) else {
        return Ok(());
    };
    let resolved = prepare::resolve(style);

    if let Some(fill_resolved) = &resolved.fill
        && has_closed_subpath(path)
    {
        fill::draw(pm, tsk_path.as_path(), fill_resolved, resolved.blend_mode)?;
    }

    if let Some(stroke_resolved) = resolved.stroke {
        stroke::draw(pm, path, tsk_path.as_path(), &stroke_resolved, resolved.blend_mode);
        if let (Some(gap), Some(marker)) = (stroke_resolved.gap, style.marker.as_ref()) {
            stroke::gap::stamp(pm, path, marker, style, gap, fonts, images)?;
        }
    }

    Ok(())
}
