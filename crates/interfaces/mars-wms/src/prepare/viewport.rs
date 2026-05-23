//! viewport normalisation: collapse the Option-heavy viewport KVP slice
//! (LAYERS, CRS, BBOX, WIDTH/HEIGHT, FORMAT, DPI) into a fully-validated
//! [`mars_runtime::RenderPlan`].
//!
//! shared by `prepare::get_map` and `prepare::get_feature_info`; each op
//! owns its extension fields (EXCEPTIONS / i,j/info_format/...) around this
//! core. mirrors `mars-render/src/prepare.rs::resolve` - a single chokepoint
//! where allowlist, bound, axis-order, and bbox-shape checks live so
//! downstream consumers never re-validate.

use mars_expr::Expr;
use mars_proj::{AxisOrder, axis_order};
use mars_runtime::RenderPlan;
use mars_style::Colour;
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId};

use mars_config::ServiceOp;

use crate::{WmsConfig, WmsError, WmsVersion};

/// option-heavy viewport slice produced by the parse layer.
#[derive(Debug, Default, Clone)]
pub(crate) struct ParsedViewport {
    pub layers: Option<Vec<LayerId>>,
    pub crs: Option<String>,
    pub bbox: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
    /// raw `&DPI=` (or `&MAP_RESOLUTION=`) value; per-request override of the
    /// service-default scale dpi.
    pub dpi: Option<f64>,
    /// WMS 1.3.0 `BGCOLOR` (`0xRRGGBB`). None falls back to the spec-default
    /// white when opaque or transparent black when `transparent=true`.
    pub bgcolor: Option<Colour>,
    /// WMS 1.3.0 `TRANSPARENT`. Default false. When both bgcolor and
    /// transparent are set, bgcolor wins (mapserver/geoserver behaviour).
    pub transparent: bool,
    /// Parsed per-request `FILTER=` / `CQL_FILTER=`. The mars-expr AST is
    /// the same shape as a layer's `when:`; runtime applies it post-spatial-
    /// index, pre-class-resolution. `None` skips the per-row pass entirely.
    pub filter: Option<Expr>,
    /// WMS `BUFFER=` gutter in pixels. Inflates the render canvas and bbox
    /// by `2*buffer_px` on each axis; the seam-gutter is cropped before
    /// encode. Default 0 keeps the hot path allocation-free.
    pub buffer_px: u32,
    /// Parsed WMS `STYLES=` tokens (one per `LAYERS` entry; empty token =>
    /// `None`). The resolve layer validates each against the layer's
    /// advertised classes and rejects unknown names with `StyleNotDefined`.
    /// `None` outer = no `STYLES=` on the wire; resolve treats this as the
    /// all-default case.
    pub styles: Option<Vec<Option<String>>>,
}

pub(crate) fn resolve_viewport(
    p: &ParsedViewport,
    cfg: &WmsConfig,
    version: WmsVersion,
    gate_op: ServiceOp,
) -> Result<RenderPlan, WmsError> {
    let layers = p.layers.as_ref().ok_or(WmsError::MissingParam("layers"))?.clone();
    if layers.is_empty() {
        return Err(WmsError::InvalidParam {
            name: "layers",
            reason: "no layer names".into(),
        });
    }
    if layers.len() > cfg.max_layers {
        return Err(WmsError::InvalidParam {
            name: "layers",
            reason: format!("{} exceeds max {}", layers.len(), cfg.max_layers),
        });
    }
    // gfi pre-filters denied layers in its own resolver, so by the time the
    // call lands here every layer must permit `gate_op`; gating with a
    // single per-op parameter keeps the chokepoint shape uniform.
    for layer in &layers {
        if !cfg.permits(layer, gate_op) {
            return Err(WmsError::OperationNotPermitted {
                layer: layer.clone(),
                op: gate_op,
            });
        }
    }

    let crs_raw = p.crs.as_deref().ok_or(WmsError::MissingParam("crs"))?;
    if !cfg.allowlist_crs.is_empty() && !cfg.allowlist_crs.iter().any(|c| c.as_str() == crs_raw) {
        return Err(WmsError::InvalidParam {
            name: "crs",
            reason: format!("{crs_raw} not in reprojection allowlist"),
        });
    }
    let crs = CrsCode::new(crs_raw);

    let bbox_raw = p.bbox.as_deref().ok_or(WmsError::MissingParam("bbox"))?;
    let bbox = resolve_bbox(bbox_raw, &crs, version, cfg.max_bbox_coord)?;

    let width = p.width.ok_or(WmsError::MissingParam("width"))?;
    let height = p.height.ok_or(WmsError::MissingParam("height"))?;
    if width == 0 || height == 0 {
        return Err(WmsError::InvalidParam {
            name: "width|height",
            reason: "must be > 0".into(),
        });
    }
    if width > cfg.max_image_dimension || height > cfg.max_image_dimension {
        return Err(WmsError::InvalidParam {
            name: "width|height",
            reason: format!("max dimension is {}, got {}x{}", cfg.max_image_dimension, width, height),
        });
    }

    // inflate: WMS BUFFER widens the render canvas + bbox by `2*buffer_px`
    // on each axis so labels and stamped symbols near the requested edge
    // bleed cleanly across the seam. inner crop window happens at encode.
    let (render_width, render_height, render_bbox) = inflate_for_buffer(width, height, bbox, p.buffer_px, cfg)?;

    let pixels = u64::from(render_width) * u64::from(render_height);
    if pixels > cfg.max_pixels {
        return Err(WmsError::InvalidParam {
            name: "width|height",
            reason: format!(
                "max pixels per request is {}, got {} ({}x{})",
                cfg.max_pixels, pixels, render_width, render_height
            ),
        });
    }

    let format_raw = p.format.as_deref().ok_or(WmsError::MissingParam("format"))?;
    let format = resolve_format(format_raw, cfg)?;

    let scale_pixel_size_m = match p.dpi {
        Some(dpi) => {
            if !dpi.is_finite() || dpi <= 0.0 {
                return Err(WmsError::InvalidParam {
                    name: "dpi",
                    reason: "must be a positive, finite number".into(),
                });
            }
            0.0254 / dpi
        }
        None => cfg.scale_pixel_size_m,
    };

    let background = resolve_background(p.bgcolor, p.transparent);

    let styles = resolve_styles(&layers, p.styles.as_deref(), cfg)?;

    Ok(RenderPlan {
        layers,
        bbox: render_bbox,
        width: render_width,
        height: render_height,
        crs,
        format,
        scale_pixel_size_m,
        background,
        filter: p.filter.clone(),
        buffer_px: p.buffer_px,
        styles,
    })
}

/// validate `STYLES=` against the layer's advertised class names. None at
/// the outer level means the wire carried no STYLES; expand to all-None
/// (defaults). length mismatch is an `InvalidParam`; an unknown name is a
/// typed `StyleNotDefined`.
fn resolve_styles(
    layers: &[LayerId],
    styles: Option<&[Option<String>]>,
    cfg: &WmsConfig,
) -> Result<Vec<Option<String>>, WmsError> {
    let Some(styles) = styles else {
        return Ok(vec![None; layers.len()]);
    };
    if styles.len() != layers.len() {
        return Err(WmsError::InvalidParam {
            name: "styles",
            reason: format!(
                "expected {} entries to match layers, got {}",
                layers.len(),
                styles.len()
            ),
        });
    }
    let mut out = Vec::with_capacity(styles.len());
    for (layer, style) in layers.iter().zip(styles.iter()) {
        match style {
            None => out.push(None),
            Some(name) => {
                let advertised = cfg.layer_styles.get(layer).map(Vec::as_slice).unwrap_or(&[]);
                if !advertised.iter().any(|s| s == name) {
                    return Err(WmsError::StyleNotDefined {
                        layer: layer.clone(),
                        style: name.clone(),
                    });
                }
                out.push(Some(name.clone()));
            }
        }
    }
    Ok(out)
}

/// inflate width/height/bbox so the renderer paints a `buffer_px` gutter
/// around the requested viewport. pixel-to-bbox span comes from the
/// requested (output) `width`, not the inflated render width, so the
/// gutter stays at exactly `buffer_px` pixels in the output.
fn inflate_for_buffer(
    width: u32,
    height: u32,
    bbox: Bbox,
    buffer_px: u32,
    cfg: &WmsConfig,
) -> Result<(u32, u32, Bbox), WmsError> {
    if buffer_px == 0 {
        return Ok((width, height, bbox));
    }
    let two = u64::from(buffer_px).saturating_mul(2);
    let render_width = u64::from(width).saturating_add(two);
    let render_height = u64::from(height).saturating_add(two);
    if render_width > u64::from(cfg.max_image_dimension) || render_height > u64::from(cfg.max_image_dimension) {
        return Err(WmsError::InvalidParam {
            name: "buffer",
            reason: format!(
                "inflated dims {render_width}x{render_height} exceed max {}",
                cfg.max_image_dimension
            ),
        });
    }
    let dx = bbox.width() * f64::from(buffer_px) / f64::from(width);
    let dy = bbox.height() * f64::from(buffer_px) / f64::from(height);
    let inflated = Bbox::new(bbox.min_x - dx, bbox.min_y - dy, bbox.max_x + dx, bbox.max_y + dy);
    // u32 fits: dims were just checked against `max_image_dimension` (u32).
    Ok((render_width as u32, render_height as u32, inflated))
}

/// WMS 1.3.0 background rule: bgcolor wins when set; otherwise white if
/// opaque, fully transparent (None) if transparent.
fn resolve_background(bgcolor: Option<Colour>, transparent: bool) -> Option<Colour> {
    match (bgcolor, transparent) {
        (Some(c), _) => Some(c),
        (None, false) => Some(Colour::rgb(0xff, 0xff, 0xff)),
        (None, true) => None,
    }
}

fn resolve_format(raw: &str, cfg: &WmsConfig) -> Result<ImageFormat, WmsError> {
    let format = ImageFormat::from_mime(raw).ok_or_else(|| WmsError::InvalidParam {
        name: "format",
        reason: format!("unsupported {raw}"),
    })?;
    if !cfg.formats.is_empty() && !cfg.formats.contains(&format) {
        return Err(WmsError::InvalidParam {
            name: "format",
            reason: format!("{raw} not enabled"),
        });
    }
    Ok(format)
}

/// Axis-order rule:
/// - WMS 1.3.0: obey the CRS-declared axis order via [`axis_order`].
///   Geographic CRSes (EPSG:4326, EPSG:4258, ...) advertise north/east, so
///   the wire is `miny,minx,maxy,maxx`; projected CRSes use east/north and
///   the natural `minx,miny,maxx,maxy`.
/// - WMS 1.1.1: always east/north on the wire regardless of CRS, matching
///   pre-1.3.0 OGC convention and what legacy clients still send.
fn resolve_bbox(raw: &str, crs: &CrsCode, version: WmsVersion, max_coord: f64) -> Result<Bbox, WmsError> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(WmsError::InvalidParam {
            name: "bbox",
            reason: "expected 4 comma-separated floats".into(),
        });
    }
    let nums: Vec<f64> = parts
        .iter()
        .map(|s| s.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|e| WmsError::InvalidParam {
            name: "bbox",
            reason: e.to_string(),
        })?;
    let order = match version {
        WmsVersion::V111 => AxisOrder::EastNorth,
        WmsVersion::V130 => axis_order(crs).map_err(|e| WmsError::InvalidParam {
            name: "crs",
            reason: format!("axis order lookup failed: {e}"),
        })?,
    };
    let (min_x, min_y, max_x, max_y) = match order {
        AxisOrder::NorthEast => (nums[1], nums[0], nums[3], nums[2]),
        AxisOrder::EastNorth => (nums[0], nums[1], nums[2], nums[3]),
    };
    for v in [min_x, min_y, max_x, max_y] {
        if !v.is_finite() {
            return Err(WmsError::InvalidParam {
                name: "bbox",
                reason: "coordinates must be finite".into(),
            });
        }
        if v.abs() > max_coord {
            return Err(WmsError::InvalidParam {
                name: "bbox",
                reason: format!("coordinate magnitude exceeds {max_coord}"),
            });
        }
    }
    if !(max_x > min_x && max_y > min_y) {
        return Err(WmsError::InvalidParam {
            name: "bbox",
            reason: "max must exceed min on both axes".into(),
        });
    }
    Ok(Bbox::new(min_x, min_y, max_x, max_y))
}

#[cfg(test)]
mod tests;
