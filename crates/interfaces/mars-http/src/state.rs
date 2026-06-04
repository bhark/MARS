//! shared per-request state and capabilities-document handles.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use mars_features::{FeatureSource, FeatureWriteSource};
use mars_observability::Metrics;
use mars_ogc_features::OgcFeaturesConfig;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_runtime::Runtime;
use mars_wfs::WfsConfig;
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;

use crate::capabilities_cache::{CapabilitiesBundle, WfsCapabilitiesCache, WmsCapabilitiesCache};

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
    /// WFS 2.0.0 capabilities cache. `None` when WFS is disabled at router
    /// construction; the handler then short-circuits to a typed exception.
    pub(crate) wfs_capabilities: Option<WfsCapabilitiesCache>,
    pub(crate) wms_cfg: Arc<WmsConfig>,
    pub(crate) wmts_cfg: Arc<WmtsConfig>,
    pub(crate) ogc_tiles_cfg: Arc<OgcTilesConfig>,
    pub(crate) ogc_styles_cfg: Arc<OgcStylesConfig>,
    pub(crate) ogc_maps_cfg: Arc<OgcMapsConfig>,
    pub(crate) ogc_features_cfg: Arc<OgcFeaturesConfig>,
    pub(crate) wfs_cfg: Arc<WfsConfig>,
    /// Stable per-config component of every tile ETag. Combined with the
    /// runtime's current manifest version inside the tile handler. Set once
    /// at router construction.
    pub(crate) ogc_tiles_config_etag_seed: u64,
    /// Stable per-config component of every map ETag. Combined with the
    /// runtime's current manifest version inside the map handler.
    pub(crate) ogc_maps_config_etag_seed: u64,
    pub(crate) gfi_templates: Arc<GfiTemplates>,
    /// Live `FeatureSource` adapter for WFS / OGC API - Features. `None`
    /// when neither protocol is enabled; the router does not mount the
    /// matching routes in that case.
    pub(crate) feature_source: Option<Arc<dyn FeatureSource>>,
    /// Optional Part 4 write adapter. `None` keeps every collection read-only;
    /// the write routes still mount but answer with a typed error.
    pub(crate) feature_write_source: Option<Arc<dyn FeatureWriteSource>>,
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
            wfs: self.wfs_capabilities.clone(),
        }
    }
}

/// strong validator for capability documents. blake3-truncated to 64 bits;
/// collision-safe for the handful of documents we serve.
pub(crate) fn etag_for(bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes);
    format!("\"{}\"", &hash.to_hex().as_str()[..16])
}
