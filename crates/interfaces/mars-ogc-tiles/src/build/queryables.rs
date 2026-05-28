//! Build `/collections/{id}/queryables` for tile-bound collections. The
//! document shape and per-attribute typing live in `mars_ogc_common`, shared
//! verbatim with OGC API - Features so the two endpoints agree.
//!
//! Tiles additionally gates on `OgcTilesGetCollection`: a layer hidden from
//! the tiles collection list must not leak a queryables document either.

use mars_config::{Config, ServiceOp};
use mars_ogc_common::build::queryables::build_queryables_json as build_common;
use mars_types::Manifest;
use serde_json::Value;

/// Build the queryables document for `collection_id`. Returns `None` when the
/// layer is absent, raster-only, or denied by `OgcTilesGetCollection`;
/// handlers translate that to 404.
#[must_use]
pub fn build_queryables_json(cfg: &Config, manifest: &Manifest, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    build_common(cfg, manifest, base_url, collection_id)
}
