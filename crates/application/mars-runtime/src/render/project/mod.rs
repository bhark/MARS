//! coord transforms and pixel mapping used by the render path.
//!
//! pure functions only: bbox reprojection, per-feature reprojection, and
//! world->pixel mapping with the `feature_to_drawops` adapter that turns a
//! decoded `GeomKind` into one or more `DrawOp`s (a single `DrawOp::Path` for
//! tessellatable markers + lines + polygons; one `DrawOp::Symbol` per anchor
//! for non-tessellatable point markers like `Glyph` and `Image`).
//!
//! `GeomKind` is the canonical vocabulary at this seam. each variant has
//! its own module under `project/`; this hub holds the dispatches and
//! the helpers that all variants share (`world_to_pixel`, `project_ring`,
//! `ring_to_subpath`). adding a `GeomKind` variant breaks the build at
//! the two match arms below and forces a new file alongside.

mod geom_transform;
mod linestring;
mod multilinestring;
mod multipoint;
mod multipolygon;
mod point;
mod polygon;

use std::sync::Arc;

use mars_artifact::{Coord, FeatureGeom, GeomKind};
use mars_render_port::{DrawOp, Path, Subpath};
use mars_style::ResolvedStyle;
use mars_types::Bbox;

use crate::RuntimeError;
use crate::plan as planning;
use crate::render::map_proj_err;

pub(super) fn bbox_native(
    viewport: Bbox,
    from: &mars_types::CrsCode,
    to: &mars_types::CrsCode,
) -> Result<Bbox, RuntimeError> {
    planning::reproject_viewport(viewport, from, to)
}

pub(super) fn bbox_to_f32(b: Bbox) -> [f32; 4] {
    [b.min_x as f32, b.min_y as f32, b.max_x as f32, b.max_y as f32]
}

pub(super) fn project_paired_features(
    features: Vec<(u32, FeatureGeom)>,
    from: &mars_types::CrsCode,
    to: &mars_types::CrsCode,
) -> Result<Vec<(u32, FeatureGeom)>, RuntimeError> {
    let xform = mars_proj::cached_transformer(from, to).map_err(map_proj_err)?;
    let mut out = Vec::with_capacity(features.len());
    for (slot, f) in features {
        let geom = project_geom(&f.geom, &xform)?;
        out.push((
            slot,
            FeatureGeom {
                user_id: f.user_id,
                bbox: f.bbox,
                geom,
            },
        ));
    }
    Ok(out)
}

fn project_geom(g: &GeomKind, xform: &mars_proj::Transformer) -> Result<GeomKind, RuntimeError> {
    let mapped = match g {
        GeomKind::Point(c) => GeomKind::Point(point::project(*c, xform)?),
        GeomKind::LineString(coords) => GeomKind::LineString(linestring::project(coords, xform)?),
        GeomKind::Polygon(rings) => GeomKind::Polygon(polygon::project(rings, xform)?),
        GeomKind::MultiPoint(coords) => GeomKind::MultiPoint(multipoint::project(coords, xform)?),
        GeomKind::MultiLineString(parts) => GeomKind::MultiLineString(multilinestring::project(parts, xform)?),
        GeomKind::MultiPolygon(parts) => GeomKind::MultiPolygon(multipolygon::project(parts, xform)?),
    };
    Ok(mapped)
}

pub(super) fn feature_to_drawops(
    g: &GeomKind,
    viewport: Bbox,
    w: u32,
    h: u32,
    style: Arc<ResolvedStyle>,
) -> Vec<DrawOp> {
    // geom_transform short-circuits the per-kind dispatch: we derive a
    // synthetic point set from the input and route through multipoint::subpaths
    // so the existing marker pipeline stamps each derived position.
    let derived_pts = style.geom_transform.map(|t| geom_transform::derived_points(g, t));

    // non-tessellatable markers (Glyph, Image) need DrawOp::Symbol stamps per
    // anchor: the renderer's symbol dispatch knows how to rasterise them, and
    // the single-vertex DrawOp::Path subpath the tessellated path would emit
    // gets silently dropped by tiny-skia's path builder.
    if let Some(m) = style.marker.as_ref()
        && m.shape.needs_symbol_op()
    {
        let anchors = symbol_anchors(g, derived_pts.as_deref(), viewport, w, h);
        return anchors
            .into_iter()
            .map(|pos| DrawOp::Symbol {
                anchor: pos,
                rotation_rad: m.rotation_rad.unwrap_or(0.0),
                style: style.clone(),
            })
            .collect();
    }

    let subpaths: Vec<Subpath> = if let Some(pts) = derived_pts {
        multipoint::subpaths(&pts, viewport, w, h, style.marker.as_ref())
    } else {
        match g {
            GeomKind::Point(c) => point::subpaths(*c, viewport, w, h, style.marker.as_ref()),
            GeomKind::LineString(coords) => linestring::subpaths(coords, viewport, w, h),
            GeomKind::Polygon(rings) => polygon::subpaths(rings, viewport, w, h),
            GeomKind::MultiPoint(coords) => multipoint::subpaths(coords, viewport, w, h, style.marker.as_ref()),
            GeomKind::MultiLineString(parts) => multilinestring::subpaths(parts, viewport, w, h),
            GeomKind::MultiPolygon(parts) => multipolygon::subpaths(parts, viewport, w, h),
        }
    };
    if subpaths.is_empty() {
        return Vec::new();
    }
    vec![DrawOp::Path {
        path: Path { subpaths },
        style,
    }]
}

// anchors at which `DrawOp::Symbol` should be stamped: every projected vertex
// of a point-bearing geometry. line / polygon geoms have no canonical anchor
// for a stamped marker, so they degrade to an empty stamp set rather than
// guessing a centroid (label::position handles centroid placement separately).
fn symbol_anchors(g: &GeomKind, derived_pts: Option<&[Coord]>, viewport: Bbox, w: u32, h: u32) -> Vec<(f32, f32)> {
    if let Some(pts) = derived_pts {
        return pts.iter().map(|&c| world_to_pixel(c, viewport, w, h)).collect();
    }
    match g {
        GeomKind::Point(c) => vec![world_to_pixel(*c, viewport, w, h)],
        GeomKind::MultiPoint(coords) => coords.iter().map(|&c| world_to_pixel(c, viewport, w, h)).collect(),
        _ => Vec::new(),
    }
}

// `Coord` is `[f64; 2]`, the canonical strided layout PROJ wants, so the
// reprojection FFI walks the input vec in place with zero per-ring shuffle.
fn project_ring(coords: &[Coord], xform: &mars_proj::Transformer) -> Result<Vec<Coord>, RuntimeError> {
    if coords.is_empty() {
        return Ok(Vec::new());
    }
    let mut buf: Vec<Coord> = coords.to_vec();
    xform.transform_points(&mut buf).map_err(map_proj_err)?;
    Ok(buf)
}

fn ring_to_subpath(coords: &[Coord], viewport: Bbox, w: u32, h: u32, closed: bool) -> Subpath {
    Subpath {
        points: coords.iter().map(|&c| world_to_pixel(c, viewport, w, h)).collect(),
        closed,
    }
}

/// Longer pixel-space side of `geom`'s axis-aligned bbox. Returns `0.0` for
/// the degenerate viewport. Used by the per-pass `MINFEATURESIZE` gate, so
/// the bbox is taken from the geometry's actual vertices rather than the
/// stored feature bbox (which may be stale post-reproject).
pub(super) fn pixel_extent(geom: &GeomKind, viewport: Bbox, w: u32, h: u32) -> f32 {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut visit = |c: Coord| {
        let (px, py) = world_to_pixel(c, viewport, w, h);
        if px < min_x {
            min_x = px;
        }
        if py < min_y {
            min_y = py;
        }
        if px > max_x {
            max_x = px;
        }
        if py > max_y {
            max_y = py;
        }
    };
    walk_coords(geom, &mut visit);
    if !(min_x.is_finite() && max_x.is_finite()) {
        return 0.0;
    }
    (max_x - min_x).max(max_y - min_y)
}

fn walk_coords(g: &GeomKind, visit: &mut impl FnMut(Coord)) {
    match g {
        GeomKind::Point(c) => visit(*c),
        GeomKind::LineString(coords) | GeomKind::MultiPoint(coords) => coords.iter().copied().for_each(visit),
        GeomKind::Polygon(rings) => {
            for ring in rings {
                ring.iter().copied().for_each(&mut *visit);
            }
        }
        GeomKind::MultiLineString(parts) => {
            for part in parts {
                part.iter().copied().for_each(&mut *visit);
            }
        }
        GeomKind::MultiPolygon(parts) => {
            for poly in parts {
                for ring in poly {
                    ring.iter().copied().for_each(&mut *visit);
                }
            }
        }
    }
}

pub(super) fn world_to_pixel(c: Coord, viewport: Bbox, w: u32, h: u32) -> (f32, f32) {
    let dx = viewport.width();
    let dy = viewport.height();
    if !dx.is_finite() || !dy.is_finite() || dx <= 0.0 || dy <= 0.0 {
        return (0.0, 0.0);
    }
    let nx = (c[0] - viewport.min_x) / dx;
    let ny = (c[1] - viewport.min_y) / dy;
    let px = nx * f64::from(w);
    let py = (1.0 - ny) * f64::from(h);
    (px as f32, py as f32)
}

#[cfg(test)]
mod tests;
