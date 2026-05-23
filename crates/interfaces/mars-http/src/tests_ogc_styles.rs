//! integration tests for the /ogc/styles surface. metadata-only protocol, so
//! the suite focuses on wire shape, ETag round-trips, 404 / 503 / 406, and
//! the native `vnd.mars.style+json` content type on the style document.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use mars_config::Config;
use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_render_port::{Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer};
use mars_runtime::{Deps, Runtime, RuntimeState};
use mars_style::Stylesheet;
use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
use mars_types::{CrsCode, ImageFormat, Manifest};
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WmsCapabilitiesCache, router,
};

// --- shared scaffolding -------------------------------------------------

#[derive(Debug)]
struct NoopRenderer;

impl Renderer for NoopRenderer {
    fn render(&self, canvas: Canvas, _ops: &[mars_render_port::DrawOp]) -> Result<Pixmap, RenderError> {
        Ok(Pixmap {
            width: canvas.width,
            height: canvas.height,
            premultiplied_rgba: Vec::new(),
        })
    }

    fn measure_text(
        &self,
        text: &str,
        style: &mars_style::ResolvedLabelStyle,
    ) -> Result<mars_render_port::TextMetrics, RenderError> {
        let chars = text.chars().count().max(1) as f32;
        let fs = style.font_size.max(1.0);
        Ok(mars_render_port::TextMetrics {
            advance_x: chars * 0.55 * fs,
            ascent: fs * 0.8,
            descent: fs * 0.2,
        })
    }
}

#[derive(Debug)]
struct NoopEncoder;

impl Encoder for NoopEncoder {
    fn encode(&self, _pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
        Ok(b"BLANK".to_vec())
    }
}

fn test_resolver() -> ResolverState {
    ResolverState {
        trust: Arc::new(TrustPolicy::default()),
        override_url: None,
    }
}

fn fixed_cache(body: &str) -> Arc<CapabilitiesCache> {
    let body = body.to_owned();
    Arc::new(CapabilitiesCache::new(
        Arc::new(Manifest::empty(1, "test")),
        move |_m, _p| Ok(body.clone()),
    ))
}

fn empty_runtime(metrics: &Metrics) -> Arc<Runtime> {
    Arc::new(Runtime::empty(Deps {
        store: Arc::new(NotImplementedStore),
        cache: Arc::new(NotImplementedCache),
        renderer: Arc::new(NoopRenderer),
        encoder: Arc::new(NoopEncoder),
        metrics: metrics.clone(),
        fonts: Arc::new(mars_runtime::Fonts::with_default()),
        images: Arc::new(mars_runtime::images::MutableImageRegistry::new()),
        raster_sources: mars_runtime::RasterSourceRegistry::new(),
        render_pool: mars_runtime::new_render_pool(1).unwrap(),
    }))
}

fn test_ogc_features_cfg() -> mars_ogc_features::OgcFeaturesConfig {
    mars_ogc_features::OgcFeaturesConfig {
        enabled: false,
        formats: Vec::new(),
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
        metadata_cache_max_age_seconds: 300,
        items_cache_max_age_seconds: 60,
        html: true,
    }
}

fn test_wfs_cfg() -> mars_wfs::WfsConfig {
    mars_wfs::WfsConfig {
        enabled: false,
        versions: vec!["2.0.0".to_owned()],
        formats: vec!["application/geo+json".to_owned()],
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
    }
}

fn test_wms_cfg() -> WmsConfig {
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832")],
        formats: vec![ImageFormat::Png],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_wmts_cfg() -> WmtsConfig {
    WmtsConfig {
        tile_matrix_sets: BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_ogc_tiles_cfg() -> OgcTilesConfig {
    OgcTilesConfig {
        enabled: false,
        tile_matrix_sets: BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
        tile_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn test_ogc_maps_cfg() -> OgcMapsConfig {
    OgcMapsConfig {
        enabled: false,
        formats: vec![ImageFormat::Png],
        default_format: None,
        prefer_webp_when_accepted: false,
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_collections: 100,
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn enabled_ogc_styles_cfg() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: true,
        exposed_styles: BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

fn disabled_ogc_styles_cfg() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: false,
        exposed_styles: BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

/// shared minimal `Config` carrying two polygon/line styles. Exact contents
/// follow the schema validated by `mars-ogc-styles` build tests; we re-use
/// it through the http edge here.
fn cfg_two_styles() -> Config {
    let yaml = r##"
service: { name: t, title: "MARS Styles Test", abstract: "Long form description", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
reprojection:
  allowlist: [EPSG:25832]
styles:
  road_red:
    type: polygon
    fill: "#ff0000"
  road_blue:
    type: line
    stroke: "#0000ff"
    stroke_width: 1.0
layers: []
"##;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn loaded_state(cfg: Config) -> RuntimeState {
    RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(cfg)),
        index: mars_runtime::PageIndex::default(),
    }
}

fn router_loaded(ogc_styles_cfg: OgcStylesConfig, cfg: Config) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg)));
    router(
        runtime,
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: None,
        },
        InterfacesConfig {
            wms: test_wms_cfg(),
            wmts: test_wmts_cfg(),
            ogc_tiles: test_ogc_tiles_cfg(),
            ogc_maps: test_ogc_maps_cfg(),
            ogc_styles: ogc_styles_cfg,
            ogc_features: test_ogc_features_cfg(),
            wfs: test_wfs_cfg(),
            feature_source: None,
            cors: None,
            gfi_templates: GfiTemplates::default(),
            resolver: test_resolver(),
        },
        metrics,
    )
}

fn router_default_loaded() -> Router {
    router_loaded(enabled_ogc_styles_cfg(), cfg_two_styles())
}

async fn body_bytes(resp: Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec()
}

async fn body_json(resp: Response) -> Value {
    serde_json::from_slice(&body_bytes(resp).await).unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn get_with_inm(uri: &str, etag: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap()
}

// --- 1. landing page ----------------------------------------------------

#[tokio::test]
async fn landing_returns_self_link_and_json() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    assert_eq!(body["title"], "MARS Styles Test");
    let links = body["links"].as_array().unwrap();
    assert!(links.iter().any(|l| l["rel"] == "self"));
}

// --- 2. landing redirect 308 -------------------------------------------

#[tokio::test]
async fn landing_redirect_to_trailing_slash() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/ogc/styles/");
}

// --- 3. conformance -----------------------------------------------------

#[tokio::test]
async fn conformance_advertises_styles_core_uri() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let uris: Vec<&str> = body["conformsTo"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/core"));
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core"));
}

// --- 4. styles list ----------------------------------------------------

#[tokio::test]
async fn styles_list_lists_every_style_in_order() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let ids: Vec<&str> = body["styles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["road_blue", "road_red"]);
}

// --- 5. style document, native content type -----------------------------

#[tokio::test]
async fn style_doc_returns_native_content_type_and_serialized_entry() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles/road_red")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/vnd.mars.style+json",
    );
    let body = body_json(resp).await;
    assert_eq!(body["type"], "polygon");
}

// --- 6. style metadata --------------------------------------------------

#[tokio::test]
async fn style_metadata_describes_polygon() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles/road_red/metadata")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["id"], "road_red");
    assert_eq!(body["description"], "polygon style");
    assert_eq!(body["keywords"], serde_json::json!([]));
}

// --- 7. unknown style 404 ----------------------------------------------

#[tokio::test]
async fn unknown_style_returns_problem_json_404() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles/ghost")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json",
    );
    let body = body_json(resp).await;
    assert_eq!(body["title"], "Style not found");
    assert_eq!(body["status"], 404);
}

#[tokio::test]
async fn unknown_style_metadata_returns_404() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles/ghost/metadata")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// --- 8. allowlist hides everything else ---------------------------------

#[tokio::test]
async fn allowlist_hides_unexposed_styles_with_404() {
    // existence-leak protection: configured-but-not-exposed style -> 404.
    let mut ogc = enabled_ogc_styles_cfg();
    ogc.exposed_styles.insert("road_blue".into());
    let app = router_loaded(ogc, cfg_two_styles());
    let resp = app.oneshot(get("/ogc/styles/styles/road_red")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// --- 9. 304 round-trip on metadata --------------------------------------

#[tokio::test]
async fn style_metadata_etag_round_trip_returns_304() {
    let app = router_default_loaded();
    let first = app
        .clone()
        .oneshot(get("/ogc/styles/styles/road_red/metadata"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm(
            "/ogc/styles/styles/road_red/metadata",
            etag.to_str().unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0);
}

// --- 10. 503 when disabled ---------------------------------------------

#[tokio::test]
async fn disabled_endpoint_returns_503_on_every_route() {
    let app = router_loaded(disabled_ogc_styles_cfg(), cfg_two_styles());
    for path in [
        "/ogc/styles/",
        "/ogc/styles/conformance",
        "/ogc/styles/styles",
        "/ogc/styles/styles/road_red",
        "/ogc/styles/styles/road_red/metadata",
    ] {
        let resp = app.clone().oneshot(get(path)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "path {path}");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/problem+json",
            "path {path}",
        );
    }
}

// --- 11. invalid encoding -> 400 ---------------------------------------

#[tokio::test]
async fn style_doc_with_invalid_encoding_returns_400() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/styles/road_red?f=bogus")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body["title"], "Invalid parameter");
}

// --- 12. openapi doc ----------------------------------------------------

#[tokio::test]
async fn openapi_doc_is_parseable_and_lists_styles_path() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/styles/api")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = body_bytes(resp).await;
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(json.get("openapi").is_some());
    let paths = json["paths"].as_object().unwrap();
    assert!(paths.contains_key("/ogc/styles/styles"));
}
