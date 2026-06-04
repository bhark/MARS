//! OGC API - Tiles 1.0 (Map Tiles) protocol crate. Pure: DTOs, JSON builders,
//! request parsing, render-plan resolution. HTTP wiring lives in `mars-http`.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
mod error;
pub mod parse;
pub mod prepare;

use std::collections::BTreeMap;

use mars_config::{Config, ServiceOp, TileMatrixSet};
use mars_types::{ImageFormat, LayerId};

pub use build::{
    build_collection_json, build_collections_json, build_collections_json_paged, build_conformance_json,
    build_landing_json, build_queryables_json, build_styled_tileset_json, build_styled_tilesets_json,
    build_tilematrixset_json, build_tilematrixsets_json, build_tileset_json, build_tilesets_json,
};
pub use error::OgcTilesError;
pub use mars_wmts::{InfoFormat, MAX_FEATURE_COUNT};
pub use parse::{parse_get_feature_info_path, parse_get_tile_path};
pub use prepare::{
    ParsedGetFeatureInfo, ParsedGetTile, ResolvedGetFeatureInfo, ResolvedGetTile, resolve_get_feature_info,
    resolve_get_tile,
};

/// hard upper bound on absolute bbox coordinates to prevent infinite cell
/// enumeration from astronomical computed values. mirrors the wmts guard.
const DEFAULT_MAX_BBOX_COORD: f64 = 1e9;

/// Per-request configuration distilled from the service [`Config`]. Built
/// once at startup; the edge passes it by reference per request. Mirrors
/// `WmtsConfig::from_config` so the two protocols stay structurally aligned.
#[derive(Debug, Clone)]
pub struct OgcTilesConfig {
    /// Whether the endpoint is mounted (drives 404 / 503 at the edge).
    pub enabled: bool,
    /// Named tile-matrix-set definitions exposed by this service.
    pub tile_matrix_sets: BTreeMap<String, TileMatrixSet>,
    /// Output formats accepted on the wire. Empty disables enforcement.
    pub formats: Vec<ImageFormat>,
    /// Maximum absolute value of any computed bbox coordinate.
    pub max_bbox_coord: f64,
    /// Resolved per-layer request gating, distilled from
    /// [`mars_config::Layer::permits_op`] at startup. Unknown layers
    /// (request names a layer not in config) are absent; [`Self::permits`]
    /// returns `true` for them so the layer-existence check owns that
    /// error.
    pub layer_policies: BTreeMap<LayerId, OgcTilesLayerPolicy>,
    /// Format used when a request omits `f=`.
    pub default_format: Option<ImageFormat>,
    /// When true and a request omits `f=`, the edge negotiates `image/webp`
    /// whenever the `Accept` header advertises it.
    pub prefer_webp_when_accepted: bool,
    /// `Cache-Control: max-age=...` value on tile responses.
    pub tile_cache_max_age_seconds: u64,
    /// `Cache-Control: max-age=...` value on metadata responses.
    pub metadata_cache_max_age_seconds: u64,
}

/// Per-layer OGC API - Tiles operation allow/deny flags. Mirrors the WMTS
/// `WmtsLayerPolicy` shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OgcTilesLayerPolicy {
    pub get_tile: bool,
    pub get_collection: bool,
    pub get_feature_info: bool,
}

impl OgcTilesConfig {
    /// Derive an [`OgcTilesConfig`] from the service config. Defaults to
    /// PNG when the YAML omits `interfaces.ogc_tiles.formats`. Restricts
    /// the exposed TMS set to the names listed under
    /// `interfaces.ogc_tiles.tile_matrix_sets`; empty exposes all sets.
    #[must_use]
    pub fn from_config(cfg: &Config) -> Self {
        let ogc = cfg.interfaces.ogc_tiles.as_ref();
        let formats_in = ogc.map(|o| o.formats.as_slice()).unwrap_or(&[]);
        let formats = mars_ows_common::configured_formats(formats_in, ImageFormat::Png);

        let allow: Option<Vec<&str>> = ogc.map(|o| o.tile_matrix_sets.iter().map(String::as_str).collect());
        let tile_matrix_sets = cfg
            .tile_matrix_sets
            .iter()
            .filter(|(name, _)| match &allow {
                Some(names) if !names.is_empty() => names.contains(&name.as_str()),
                _ => true,
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let layer_policies = cfg
            .layers
            .iter()
            .map(|l| {
                (
                    l.name.clone(),
                    OgcTilesLayerPolicy {
                        get_tile: l.permits_op(ServiceOp::OgcTilesGetTile),
                        get_collection: l.permits_op(ServiceOp::OgcTilesGetCollection),
                        get_feature_info: l.permits_op(ServiceOp::OgcTilesGetFeatureInfo),
                    },
                )
            })
            .collect();

        let default_format = ogc
            .and_then(|o| o.default_format.as_deref())
            .and_then(ImageFormat::from_mime);
        let prefer_webp_when_accepted = ogc.is_some_and(|o| o.prefer_webp_when_accepted);
        let tile_cache_max_age_seconds = ogc.map(|o| o.tile_cache_max_age_seconds).unwrap_or(3600);
        let metadata_cache_max_age_seconds = ogc.map(|o| o.metadata_cache_max_age_seconds).unwrap_or(300);
        let enabled = ogc.is_some_and(|o| o.enabled);
        Self {
            enabled,
            tile_matrix_sets,
            formats,
            max_bbox_coord: DEFAULT_MAX_BBOX_COORD,
            layer_policies,
            default_format,
            prefer_webp_when_accepted,
            tile_cache_max_age_seconds,
            metadata_cache_max_age_seconds,
        }
    }

    /// True when `layer` permits `op`. Unknown layers return `true`; the
    /// downstream layer-existence check owns that error path. Non-OGC ops
    /// passed here default-allow.
    #[must_use]
    pub fn permits(&self, layer: &LayerId, op: ServiceOp) -> bool {
        let Some(p) = self.layer_policies.get(layer) else {
            return true;
        };
        match op {
            ServiceOp::OgcTilesGetTile => p.get_tile,
            ServiceOp::OgcTilesGetCollection => p.get_collection,
            ServiceOp::OgcTilesGetFeatureInfo => p.get_feature_info,
            _ => true,
        }
    }
}
