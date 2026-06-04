//! server + interfaces configuration bundles and the axum layer constants.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use mars_config::{CorsConfig, RateLimitConfig};
use mars_features::{FeatureSource, FeatureWriteSource};
use mars_ogc_features::OgcFeaturesConfig;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_wfs::WfsConfig;
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;

use crate::middleware::forwarded::ResolverState;

pub(crate) const BODY_LIMIT_BYTES: usize = 1 << 20; // 1 MiB
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// HTTP server configuration.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub listen: SocketAddr,
}

/// Per-interface configuration bundle threaded into [`crate::router`] and
/// [`crate::serve`]. Grouping the WMS / WMTS / CORS knobs keeps both
/// entry-point signatures bounded as more interfaces land.
pub struct InterfacesConfig {
    pub wms: WmsConfig,
    pub wmts: WmtsConfig,
    /// OGC API - Tiles. Empty / disabled config still mounts the routes;
    /// per-request gating drives 4xx behaviour.
    pub ogc_tiles: OgcTilesConfig,
    /// OGC API - Maps. Disabled config returns 503 on every route so clients
    /// see a clear "not configured" signal.
    pub ogc_maps: OgcMapsConfig,
    /// OGC API - Styles. Metadata-only; disabled config returns 503 on every
    /// route so clients see a clear "not configured" signal.
    pub ogc_styles: OgcStylesConfig,
    /// OGC API - Features. When `enabled: false`, the routes are not mounted
    /// (returns 404 from axum). The dual lever - cfg + a backing feature
    /// source - is needed because live PG access is the only feature path.
    pub ogc_features: OgcFeaturesConfig,
    /// WFS 2.0. Same enabled-or-unmounted semantics as `ogc_features`.
    pub wfs: WfsConfig,
    pub cors: Option<CorsConfig>,
    /// Optional per-IP token-bucket rate limit. `None` skips the layer.
    pub rate_limit: Option<RateLimitConfig>,
    /// Pre-parsed per-layer GFI templates. Empty when no layer carries one.
    pub gfi_templates: GfiTemplates,
    /// Live `FeatureSource` adapter shared between WFS + OGC API Features.
    /// `None` disables both protocols regardless of their `enabled` flags so
    /// the bin never wires a feature endpoint without a backing source.
    pub feature_source: Option<Arc<dyn FeatureSource>>,
    /// Optional write adapter for OGC API - Features Part 4 transactions.
    /// `None` leaves the collection read-only - the write routes mount but
    /// reject with a typed error. Writes target the source DB and are not
    /// visible in rendered output until the next compile.
    pub feature_write_source: Option<Arc<dyn FeatureWriteSource>>,
    /// Trust policy + optional public-url override for the forwarded-headers
    /// resolver middleware.
    pub resolver: ResolverState,
}
