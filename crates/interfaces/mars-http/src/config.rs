//! server + interfaces configuration bundles and the axum layer constants.

use std::net::SocketAddr;
use std::time::Duration;

use mars_config::CorsConfig;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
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
    pub cors: Option<CorsConfig>,
    /// Pre-parsed per-layer GFI templates. Empty when no layer carries one.
    pub gfi_templates: GfiTemplates,
    /// Trust policy + optional public-url override for the forwarded-headers
    /// resolver middleware.
    pub resolver: ResolverState,
}
