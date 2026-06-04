//! `axum`-backed HTTP edge.
//!
//! Routes:
//!
//! ```text
//! /wms                                                     WMS 1.3.0
//! /wmts                                                    WMTS 1.0.0 KVP
//! /wmts/{Layer}/{Style}/{TMS}/{z}/{y}/{x}.{ext}            WMTS 1.0.0 REST GetTile
//! /wmts/{Layer}/{Style}/{TMS}/{z}/{y}/{x}/{j}/{i}.{ext}    WMTS 1.0.0 REST GetFeatureInfo
//! /ogc/tiles/                                              OGC API - Tiles 1.0 landing
//! /ogc/tiles/conformance                                   conformance declaration
//! /ogc/tiles/api                                           OpenAPI 3.0 document
//! /ogc/tiles/collections                                   collections list
//! /ogc/tiles/collections/{id}                              collection metadata
//! /ogc/tiles/collections/{id}/queryables                   queryable attributes
//! /ogc/tiles/collections/{id}/map/tiles                    tilesets list
//! /ogc/tiles/collections/{id}/map/tiles/{tms}              tileset metadata
//! /ogc/tiles/collections/{id}/map/tiles/{tms}/{z}/{r}/{c}  rendered tile
//! /ogc/tiles/tileMatrixSets                                TMS catalog
//! /ogc/tiles/tileMatrixSets/{tms}                          TMS document (TMS 2.0)
//! /ogc/maps/                                               OGC API - Maps 1.0 landing
//! /ogc/maps/conformance                                    conformance declaration
//! /ogc/maps/api                                            OpenAPI 3.0 document
//! /ogc/maps/collections                                    collections list
//! /ogc/maps/collections/{id}                               collection metadata
//! /ogc/maps/collections/{id}/map                           rendered map (default style)
//! /ogc/maps/collections/{id}/styles/{styleId}/map          rendered map (styled)
//! /ogc/maps/map?collections=a,b,c                          dataset-level map (default style per collection)
//! /ogc/maps/styles/{styleId}/map?collections=a,b,c         dataset-level map (single style applied to all)
//! /ogc/styles/                                             OGC API - Styles 1.0 landing
//! /ogc/styles/conformance                                  conformance declaration
//! /ogc/styles/api                                          OpenAPI 3.0 document
//! /ogc/styles/styles                                       styles list
//! /ogc/styles/styles/{id}                                  style document (vnd.mars.style+json)
//! /ogc/styles/styles/{id}/metadata                         style metadata
//! /healthz                                                 liveness
//! /readyz                                                  readiness (gated on a usable manifest)
//! /metrics                                                 Prometheus scrape
//! ```
//!
//! WMS, WMTS, and OGC API - Tiles share the same render pipeline; only the
//! wire shape differs. See `docs/ogc-tiles.md` for the OGC API - Tiles
//! surface (config, conformance, ETag formula, gating semantics).

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use axum::serve::ListenerExt;
use mars_config::CorsConfig;
use mars_observability::Metrics;
use mars_runtime::Runtime;
use tokio_util::sync::CancellationToken;
use tower_governor::GovernorLayer;
use tower_governor::governor::GovernorConfigBuilder;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;

mod cache_support;
mod capabilities;
mod capabilities_cache;
mod config;
mod disabled;
mod errors;
mod handlers;
mod metrics_only;
mod middleware;
mod ogc;
mod openapi;
mod state;
mod status;
mod trust;
mod wfs;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests_cors;
#[cfg(test)]
mod tests_format_negotiation;
#[cfg(test)]
mod tests_health;
#[cfg(test)]
mod tests_metrics;
#[cfg(test)]
mod tests_ogc_disabled;
#[cfg(test)]
mod tests_wms;
#[cfg(test)]
mod tests_wmts;

pub use capabilities_cache::{
    CapabilitiesBundle, CapabilitiesCache, RenderError, WfsCapabilitiesCache, WmsCapabilitiesCache,
};
pub use config::{InterfacesConfig, ServerConfig};
pub use errors::*;
pub use handlers::*;
pub use metrics_only::{ReadyGate, serve_metrics_only};
pub use middleware::*;
pub use ogc::features::handlers::*;
pub use ogc::maps::handlers::*;
pub use ogc::styles::handlers::*;
pub use ogc::tiles::handlers::*;
pub use state::{AppState, CapabilitiesDoc};
pub use trust::TrustPolicy;
pub use wfs::handlers::*;

use config::{BODY_LIMIT_BYTES, REQUEST_TIMEOUT};

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("listen error: {0}")]
    Listen(String),
}

/// Build the router. Exposed for in-process testing via `tower::ServiceExt`.
/// When `interfaces.cors` is `Some`, a [`CorsLayer`] is mounted on every
/// route; when `None` no CORS headers are emitted (matches the prior
/// default).
pub fn router(
    runtime: Arc<Runtime>,
    capabilities: CapabilitiesBundle,
    interfaces: InterfacesConfig,
    metrics: Metrics,
) -> Router {
    let InterfacesConfig {
        wms: wms_cfg,
        wmts: wmts_cfg,
        ogc_tiles: ogc_tiles_cfg,
        ogc_maps: ogc_maps_cfg,
        ogc_styles: ogc_styles_cfg,
        ogc_features: ogc_features_cfg,
        wfs: wfs_cfg,
        cors,
        rate_limit,
        gfi_templates,
        feature_source,
        feature_write_source,
        resolver,
    } = interfaces;
    // a wfs endpoint without a backing source is a misconfiguration; the
    // wire surface stays unmounted so probes get a clean 404 from axum.
    // ogc features routes always mount; the handler gates on enabled / source
    // so a disabled-by-config response matches the other ogc api surfaces.
    let wfs_enabled = wfs_cfg.enabled && capabilities.wfs.is_some() && feature_source.is_some();
    let state = AppState {
        runtime,
        wms_capabilities: capabilities.wms,
        wmts_capabilities: capabilities.wmts,
        wfs_capabilities: capabilities.wfs,
        wms_cfg: Arc::new(wms_cfg),
        wmts_cfg: Arc::new(wmts_cfg),
        ogc_tiles_config_etag_seed: ogc::tiles::cache::compute_etag_seed(&ogc_tiles_cfg),
        ogc_maps_config_etag_seed: ogc::maps::cache::compute_etag_seed(&ogc_maps_cfg),
        ogc_tiles_cfg: Arc::new(ogc_tiles_cfg),
        ogc_maps_cfg: Arc::new(ogc_maps_cfg),
        ogc_styles_cfg: Arc::new(ogc_styles_cfg),
        ogc_features_cfg: Arc::new(ogc_features_cfg),
        wfs_cfg: Arc::new(wfs_cfg),
        gfi_templates: Arc::new(gfi_templates),
        feature_source,
        feature_write_source,
        metrics,
        request_counter: Arc::new(AtomicU64::new(0)),
    };
    let mut router = Router::new()
        .route("/wms", get(handle_wms))
        .route("/wmts", get(handle_wmts))
        .route("/wmts/{layer}/{style}/{tms}/{z}/{y}/{x_ext}", get(handle_wmts_rest))
        .route(
            "/wmts/{layer}/{style}/{tms}/{tm}/{row}/{col}/{j}/{i_ext}",
            get(handle_wmts_rest_feature_info),
        )
        .route("/ogc/tiles", get(handle_ogc_tiles_landing_redirect))
        .route("/ogc/tiles/", get(handle_ogc_tiles_landing))
        .route("/ogc/tiles/conformance", get(handle_ogc_tiles_conformance))
        .route("/ogc/tiles/api", get(handle_ogc_tiles_openapi))
        .route("/ogc/tiles/collections", get(handle_ogc_tiles_collections))
        .route(
            "/ogc/tiles/collections/{collection_id}",
            get(handle_ogc_tiles_collection),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/queryables",
            get(handle_ogc_tiles_queryables),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/map/tiles",
            get(handle_ogc_tiles_tilesets),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/map/tiles/{tms}",
            get(handle_ogc_tiles_tileset),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/styles/{style_id}/map/tiles",
            get(handle_ogc_tiles_styled_tilesets),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/styles/{style_id}/map/tiles/{tms}",
            get(handle_ogc_tiles_styled_tileset),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/map/tiles/{tms}/{z}/{row}/{col}",
            get(handle_ogc_tiles_get_tile),
        )
        .route(
            "/ogc/tiles/collections/{collection_id}/map/tiles/{tms}/{z}/{row}/{col}/info",
            get(handle_ogc_tiles_get_feature_info),
        )
        .route("/ogc/tiles/tileMatrixSets", get(handle_ogc_tiles_tilematrixsets))
        .route(
            "/ogc/tiles/tileMatrixSets/{tms_id}",
            get(handle_ogc_tiles_tilematrixset),
        )
        .route("/ogc/maps", get(handle_ogc_maps_landing_redirect))
        .route("/ogc/maps/", get(handle_ogc_maps_landing))
        .route("/ogc/maps/conformance", get(handle_ogc_maps_conformance))
        .route("/ogc/maps/api", get(handle_ogc_maps_openapi))
        .route("/ogc/maps/collections", get(handle_ogc_maps_collections))
        .route("/ogc/maps/collections/{collection_id}", get(handle_ogc_maps_collection))
        .route(
            "/ogc/maps/collections/{collection_id}/map",
            get(handle_ogc_maps_get_map),
        )
        .route(
            "/ogc/maps/collections/{collection_id}/styles/{style_id}/map",
            get(handle_ogc_maps_get_map_styled),
        )
        .route("/ogc/maps/map", get(handle_ogc_maps_dataset_get_map))
        .route(
            "/ogc/maps/styles/{style_id}/map",
            get(handle_ogc_maps_dataset_get_map_styled),
        )
        .route("/ogc/styles", get(handle_ogc_styles_landing_redirect))
        .route("/ogc/styles/", get(handle_ogc_styles_landing))
        .route("/ogc/styles/conformance", get(handle_ogc_styles_conformance))
        .route("/ogc/styles/api", get(handle_ogc_styles_openapi))
        .route("/ogc/styles/styles", get(handle_ogc_styles_list))
        .route("/ogc/styles/styles/{style_id}", get(handle_ogc_styles_style_doc))
        .route(
            "/ogc/styles/styles/{style_id}/metadata",
            get(handle_ogc_styles_style_metadata),
        )
        .route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
        .route("/readyz", get(handle_ready))
        .route("/metrics", get(handle_metrics))
        .route("/status", get(status::handle_status));
    if wfs_enabled {
        router = router.route("/wfs", get(handle_wfs));
    }
    router = router
        .route("/ogc/features", get(handle_ogc_features_landing_redirect))
        .route("/ogc/features/", get(handle_ogc_features_landing))
        .route("/ogc/features/conformance", get(handle_ogc_features_conformance))
        .route("/ogc/features/collections", get(handle_ogc_features_collections))
        .route(
            "/ogc/features/collections/{collection_id}",
            get(handle_ogc_features_collection),
        )
        .route(
            "/ogc/features/collections/{collection_id}/queryables",
            get(handle_ogc_features_queryables),
        )
        .route(
            "/ogc/features/collections/{collection_id}/schema",
            get(handle_ogc_features_schema),
        )
        .route(
            "/ogc/features/collections/{collection_id}/items",
            get(handle_ogc_features_items).post(handle_ogc_features_create_item),
        )
        .route(
            "/ogc/features/collections/{collection_id}/items/{feature_id}",
            get(handle_ogc_features_item)
                .put(handle_ogc_features_replace_item)
                .patch(handle_ogc_features_update_item)
                .delete(handle_ogc_features_delete_item),
        );
    let mut router = router
        .with_state(state.clone())
        .layer(axum::middleware::from_fn_with_state(state, observe_request))
        // forwarded resolver runs FIRST (layers apply bottom-up). it inserts
        // ResolvedPublicUrl into request extensions for downstream consumers.
        .layer(axum::middleware::from_fn_with_state(resolver, resolve_public_url))
        .layer(RequestBodyLimitLayer::new(BODY_LIMIT_BYTES))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ));
    if let Some(rl) = rate_limit {
        // governor's period is "interval between token replenishments". to
        // express N rps we set the period to 1000/N ms. validation already
        // rejected zero values, so reaching the None branch implies an
        // in-process construction bug; silently skipping is preferable to
        // panicking from the http edge.
        let period_ms = 1_000u64.checked_div(u64::from(rl.per_ip_rps)).unwrap_or(0);
        if period_ms > 0
            && let Some(governor) = GovernorConfigBuilder::default()
                .per_millisecond(period_ms)
                .burst_size(rl.burst_size)
                .finish()
        {
            // mounted under cors so cross-origin preflight is not throttled by
            // the bucket; mounted outside the body-limit / timeout stack so
            // shedding happens before any per-request state extraction.
            router = router.layer(GovernorLayer::new(governor));
        }
    }
    if let Some(layer) = cors.and_then(build_cors_layer) {
        router = router.layer(layer);
    }
    router
}

/// Translate a [`CorsConfig`] into a [`CorsLayer`]. Returns `None` when the
/// allowlist is empty (no policy worth applying); the bin treats this as a
/// validation error elsewhere.
fn build_cors_layer(cfg: CorsConfig) -> Option<CorsLayer> {
    if cfg.allow_origins.is_empty() {
        return None;
    }
    let mut layer = CorsLayer::new();
    if cfg.allow_origins.iter().any(|o| o == "*") {
        layer = layer.allow_origin(AllowOrigin::any());
    } else {
        let parsed: Vec<axum::http::HeaderValue> = cfg
            .allow_origins
            .iter()
            .filter_map(|o| axum::http::HeaderValue::from_str(o).ok())
            .collect();
        if parsed.is_empty() {
            return None;
        }
        layer = layer.allow_origin(AllowOrigin::list(parsed));
    }
    let methods: Vec<axum::http::Method> = cfg
        .allow_methods
        .iter()
        .filter_map(|m| axum::http::Method::from_bytes(m.as_bytes()).ok())
        .collect();
    if !methods.is_empty() {
        layer = layer.allow_methods(methods);
    }
    if let Some(secs) = cfg.max_age_seconds {
        layer = layer.max_age(Duration::from_secs(secs));
    }
    Some(layer)
}

/// Run the HTTP server until `shutdown` is cancelled. The caller is
/// responsible for installing a signal handler that triggers the token.
pub async fn serve(
    cfg: ServerConfig,
    runtime: Arc<Runtime>,
    capabilities: CapabilitiesBundle,
    interfaces: InterfacesConfig,
    metrics: Metrics,
    shutdown: CancellationToken,
) -> Result<(), HttpError> {
    let app = router(runtime, capabilities, interfaces, metrics);
    // TCP_NODELAY on accepted sockets: axum::serve does not set it; without
    // it, Nagle + downstream delayed-ACK adds ~40-100ms per request on warm
    // keep-alive connections (e.g. behind Traefik).
    let listener = tokio::net::TcpListener::bind(cfg.listen)
        .await
        .map_err(|e| HttpError::Listen(format!("bind {}: {e}", cfg.listen)))?
        .tap_io(|s| {
            if let Err(err) = s.set_nodelay(true) {
                tracing::warn!(error = %err, "http: set_nodelay failed on accepted connection");
            }
        });
    tracing::info!(addr = %cfg.listen, "http: listening");
    // ConnectInfo<SocketAddr> is required by the forwarded resolver
    // middleware. without into_make_service_with_connect_info the peer
    // address is not surfaced into request extensions.
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
            tracing::info!("http: shutdown requested");
        })
        .await
        .map_err(|e| HttpError::Listen(e.to_string()))
}
