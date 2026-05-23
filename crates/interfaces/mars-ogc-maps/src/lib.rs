//! OGC API - Maps 1.0 (Map Render) protocol crate. Pure: DTOs, JSON builders,
//! request parsing, render-plan resolution. HTTP wiring lives in `mars-http`.
//!
//! shares the `RenderPlan` shape with WMS GetMap so the two protocols funnel
//! into a single `Runtime::render` call after parsing; byte-identical output
//! for equivalent requests is a hard invariant pinned by the parity tests in
//! `mars-http`.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
mod error;
pub mod parse;
pub mod prepare;

use std::collections::BTreeMap;

use mars_config::{Config, ServiceOp};
use mars_types::{ImageFormat, LayerId};

pub use build::{
    build_collection_json, build_collections_json, build_collections_json_paged, build_conformance_json,
    build_landing_json,
};
pub use error::OgcMapsError;
pub use parse::{ParsedGetMap, parse_collections_kvp, parse_get_map};
pub use prepare::{ResolvedGetMap, resolve_get_map};

/// hard upper bound on image dimensions to prevent oom from malicious
/// width / height parameters. matches the wms default.
const DEFAULT_MAX_IMAGE_DIMENSION: u32 = 8192;

/// hard upper bound on `width * height` per request. tighter than
/// `max_image_dimension²` so a 8192-single-axis request stays legal but a
/// full 8192*8192 (256 MiB raw) request trips this first.
const DEFAULT_MAX_PIXELS: u64 = 16_000_000;

/// hard upper bound on collections per dataset map request when the operator
/// leaves the knob unset. mirrors `mars_wms::DEFAULT_MAX_LAYERS` so the WMS
/// LAYERS surface and the OGC Maps `?collections=` surface share the same
/// ceiling out of the box.
const DEFAULT_MAX_COLLECTIONS: usize = 100;

/// hard upper bound on absolute bbox coordinates to prevent infinite cell
/// enumeration from astronomical values.
const DEFAULT_MAX_BBOX_COORD: f64 = 1e9;

/// Per-request configuration distilled from the service [`Config`]. Built
/// once at startup; the edge passes it by reference per request. Mirrors
/// `OgcTilesConfig::from_config` so OGC API crates stay structurally aligned.
#[derive(Debug, Clone)]
pub struct OgcMapsConfig {
    /// Whether the endpoint is mounted (drives 503 at the edge).
    pub enabled: bool,
    /// Output formats accepted on the wire. Empty disables enforcement.
    pub formats: Vec<ImageFormat>,
    /// Format used when a request omits `f=`.
    pub default_format: Option<ImageFormat>,
    /// When true and a request omits `f=`, the edge negotiates `image/webp`
    /// whenever the `Accept` header advertises it.
    pub prefer_webp_when_accepted: bool,
    /// Maximum allowed width or height in pixels.
    pub max_image_dimension: u32,
    /// Maximum allowed `width * height` per request.
    pub max_pixels: u64,
    /// Maximum number of collections per dataset-level map request.
    pub max_collections: usize,
    /// Maximum absolute value of any bbox coordinate.
    pub max_bbox_coord: f64,
    /// Resolved per-layer request gating, distilled from
    /// [`mars_config::Layer::permits_op`] at startup. Unknown layers are
    /// absent; [`Self::permits`] returns `true` for them so the
    /// layer-existence check owns that error.
    pub layer_policies: BTreeMap<LayerId, OgcMapsLayerPolicy>,
    /// Advertised style/class names per layer, in capabilities-emit order.
    /// Mirrors `WmsConfig::layer_styles` so the two GetMap surfaces share a
    /// single style allowlist.
    pub layer_styles: BTreeMap<LayerId, Vec<String>>,
    /// `Cache-Control: max-age=...` value on map image responses.
    pub map_cache_max_age_seconds: u64,
    /// `Cache-Control: max-age=...` value on metadata responses.
    pub metadata_cache_max_age_seconds: u64,
}

/// Per-layer OGC API - Maps operation allow/deny flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OgcMapsLayerPolicy {
    pub get_map: bool,
}

impl OgcMapsConfig {
    /// Derive an [`OgcMapsConfig`] from the service config. Defaults to PNG
    /// when the YAML omits `interfaces.ogc_maps.formats`.
    #[must_use]
    pub fn from_config(cfg: &Config) -> Self {
        let ogc = cfg.interfaces.ogc_maps.as_ref();
        let formats_in = ogc.map(|o| o.formats.as_slice()).unwrap_or(&[]);
        let formats = mars_ows_common::configured_formats(formats_in, ImageFormat::Png);

        let layer_policies = cfg
            .layers
            .iter()
            .map(|l| {
                (
                    l.name.clone(),
                    OgcMapsLayerPolicy {
                        get_map: l.permits_op(ServiceOp::OgcMapsGetMap),
                    },
                )
            })
            .collect();

        let layer_styles = cfg
            .layers
            .iter()
            .map(|l| {
                let names = l
                    .classes
                    .iter()
                    .enumerate()
                    .map(|(idx, c)| {
                        if c.name.is_empty() {
                            format!("class-{idx}")
                        } else {
                            c.name.clone()
                        }
                    })
                    .collect();
                (l.name.clone(), names)
            })
            .collect();

        let default_format = ogc
            .and_then(|o| o.default_format.as_deref())
            .and_then(ImageFormat::from_mime);
        let prefer_webp_when_accepted = ogc.is_some_and(|o| o.prefer_webp_when_accepted);
        let map_cache_max_age_seconds = ogc.map(|o| o.map_cache_max_age_seconds).unwrap_or(3600);
        let metadata_cache_max_age_seconds = ogc.map(|o| o.metadata_cache_max_age_seconds).unwrap_or(300);
        let enabled = ogc.is_some_and(|o| o.enabled);
        let max_image_dimension = ogc
            .and_then(|o| o.max_image_dimension)
            .unwrap_or(DEFAULT_MAX_IMAGE_DIMENSION);
        let max_pixels = ogc.and_then(|o| o.max_pixels).unwrap_or(DEFAULT_MAX_PIXELS);
        let max_collections = ogc
            .and_then(|o| o.max_collections)
            .map_or(DEFAULT_MAX_COLLECTIONS, |n| n as usize);

        Self {
            enabled,
            formats,
            default_format,
            prefer_webp_when_accepted,
            max_image_dimension,
            max_pixels,
            max_collections,
            max_bbox_coord: DEFAULT_MAX_BBOX_COORD,
            layer_policies,
            layer_styles,
            map_cache_max_age_seconds,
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
            ServiceOp::OgcMapsGetMap => p.get_map,
            _ => true,
        }
    }
}
