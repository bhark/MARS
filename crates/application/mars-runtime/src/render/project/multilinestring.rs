//! multilinestring geometry: reproject parts, build one open subpath per part.

use mars_artifact::Coord;
use mars_render_port::Subpath;
use mars_types::Bbox;

use crate::RuntimeError;

pub(super) fn project(parts: &[Vec<Coord>], xform: &mars_proj::Transformer) -> Result<Vec<Vec<Coord>>, RuntimeError> {
    let mut out = Vec::with_capacity(parts.len());
    for ring in parts {
        out.push(super::project_ring(ring, xform)?);
    }
    Ok(out)
}

pub(super) fn subpaths(parts: &[Vec<Coord>], viewport: Bbox, w: u32, h: u32) -> Vec<Subpath> {
    parts
        .iter()
        .map(|r| super::ring_to_subpath(r, viewport, w, h, false))
        .collect()
}
