//! shared per-request state and capabilities-document handles.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_runtime::Runtime;
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;

use crate::capabilities_cache::{CapabilitiesBundle, WmsCapabilitiesCache};

/// Capabilities document with a precomputed strong ETag. `body` is held as
/// `Bytes` so the per-request response can clone a refcount instead of the
/// underlying buffer on every GetCapabilities hit.
#[derive(Debug)]
pub struct CapabilitiesDoc {
    pub body: bytes::Bytes,
    pub etag: String,
}

impl CapabilitiesDoc {
    #[must_use]
    pub fn new(body: String) -> Self {
        let etag = etag_for(body.as_bytes());
        Self {
            body: bytes::Bytes::from(body),
            etag,
        }
    }
}

/// Shared per-request state.
#[derive(Clone)]
pub struct AppState {
    pub(crate) runtime: Arc<Runtime>,
    pub(crate) wms_capabilities: WmsCapabilitiesCache,
    pub(crate) wmts_capabilities: Arc<crate::capabilities_cache::CapabilitiesCache>,
    pub(crate) wms_cfg: Arc<WmsConfig>,
    pub(crate) wmts_cfg: Arc<WmtsConfig>,
    pub(crate) ogc_tiles_cfg: Arc<OgcTilesConfig>,
    pub(crate) ogc_styles_cfg: Arc<OgcStylesConfig>,
    pub(crate) ogc_maps_cfg: Arc<OgcMapsConfig>,
    /// Stable per-config component of every tile ETag. Combined with the
    /// runtime's current manifest version inside the tile handler. Set once
    /// at router construction.
    pub(crate) ogc_tiles_config_etag_seed: u64,
    /// Stable per-config component of every map ETag. Combined with the
    /// runtime's current manifest version inside the map handler.
    pub(crate) ogc_maps_config_etag_seed: u64,
    pub(crate) gfi_templates: Arc<GfiTemplates>,
    pub(crate) metrics: Metrics,
    pub(crate) request_counter: Arc<AtomicU64>,
}

impl AppState {
    /// Re-export the bundle shape used at construction time. Consumers
    /// pass the bundle into [`crate::router`]; the router decomposes it
    /// into the per-protocol fields stored here.
    #[must_use]
    pub fn capabilities_bundle(&self) -> CapabilitiesBundle {
        CapabilitiesBundle {
            wms: self.wms_capabilities.clone(),
            wmts: self.wmts_capabilities.clone(),
        }
    }
}

/// strong validator for capability documents. blake3-truncated to 64 bits;
/// collision-safe for the handful of documents we serve.
pub(crate) fn etag_for(bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes);
    format!("\"{}\"", &hash.to_hex().as_str()[..16])
}
