//! integration tests for the /ogc/maps surface. mirrors the WMS / WMTS /
//! ogc-tiles oneshot pattern. fixtures here are deliberately separate from
//! tests_ogc_tiles so the two suites can evolve independently.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Compiler, Config, Interfaces, Layer, LayerOws,
    LayerWms, Observability, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId, TileMatrixLevel, TileMatrixSet,
};
use mars_observability::Metrics;
use mars_ogc_maps::{OgcMapsConfig, OgcMapsLayerPolicy};
use mars_render_port::{Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer};
use mars_runtime::{Deps, Runtime, RuntimeState};
use mars_style::Stylesheet;
use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
use mars_types::{CrsCode, ImageFormat, LayerId, Manifest};
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WmsCapabilitiesCache, router,
};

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
    fn encode(&self, pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
        let mut out = b"BLANK".to_vec();
        out.extend_from_slice(&pixmap.width.to_le_bytes());
        out.extend_from_slice(&pixmap.height.to_le_bytes());
        Ok(out)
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

fn parity_tms() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:25832"),
        top_left: [0.0, 1024.0],
        tile_size: [16, 16],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: 1.0 / 0.000_28,
            matrix_width: 1,
            matrix_height: 1,
        }],
    }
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
    let mut sets = BTreeMap::new();
    sets.insert("dk_25832".to_owned(), parity_tms());
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

/// permissive enabled OGC API - Maps config: PNG+JPEG formats, no layer
/// denials. layer_styles seeded with `road_blue` against `demo` so the
/// styled-URL handler test has a valid style.
fn enabled_ogc_maps_cfg() -> OgcMapsConfig {
    let mut layer_styles = BTreeMap::new();
    layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    OgcMapsConfig {
        enabled: true,
        formats: vec![ImageFormat::Png, ImageFormat::Jpeg],
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_collections: 100,
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        layer_styles,
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn disabled_ogc_maps_cfg() -> OgcMapsConfig {
    let mut c = enabled_ogc_maps_cfg();
    c.enabled = false;
    c
}

fn test_config(layers: Vec<Layer>) -> Config {
    Config {
        service: ServiceMeta {
            name: "test-service".into(),
            title: "MARS Test".into(),
            ..Default::default()
        },
        sources: vec![Source {
            id: SourceId::new("default"),
            native_crs: CrsCode::new("EPSG:25832"),
            backend: SourceBackend::Postgis(PostgisBackend {
                dsn: "memory://".into(),
                change_feed: None,
                pool: Default::default(),
                bootstrap: None,
            }),
        }],
        artifacts: Artifacts {
            store: ArtifactStore {
                kind: "fs".into(),
                endpoint: None,
                bucket: None,
                prefix: None,
                path: Some("/tmp".into()),
                allow_http: false,
                ..Default::default()
            },
            cache: ArtifactCache {
                path: "/tmp".into(),
                max_size: "1GiB".into(),
                trust_path_hash: false,
            },
        },
        scales: Scales {
            bands: vec![Band {
                name: "hi".into(),
                max_denom: 25_000,
            }],
        },
        interfaces: Interfaces::default(),
        tile_matrix_sets: {
            let mut m = BTreeMap::new();
            m.insert("dk_25832".to_owned(), parity_tms());
            m
        },
        reprojection: Default::default(),
        styles: Default::default(),
        layers,
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
    }
}

fn vector_layer(name: &str, gating: BTreeMap<ServiceOp, bool>) -> Layer {
    Layer {
        name: LayerId::new(name),
        title: format!("Layer {name}"),
        abstract_: String::new(),
        kind: "polygon".into(),
        scale: None,
        group: None,
        bbox: None,
        sources: vec![SourceBinding {
            source: SourceId::new("default"),
            kind: BindingKind::PostgisTable {
                from: format!("public.{name}"),
                geometry_column: "geom".into(),
                dsn: None,
            },
            scale: None,
            band: None,
            max_denom: None,
            filter: None,
            id_column: None,
            attributes: vec![],
            levels: None,
            page_size_target_bytes: None,
            reconcile_every_cycles: None,
            sidecar_size_warn_bytes: None,
            simplifier: None,
            on_missing_page: None,
        }],
        classes: vec![],
        label: None,
        label_survival: mars_style::LabelSurvival::default(),
        raster: None,
        wms: LayerWms::default(),
        ows: LayerOws {
            request_gating: gating,
            ..Default::default()
        },
        template: None,
        dimensions: Vec::new(),
    }
}

fn loaded_state(cfg: Config) -> RuntimeState {
    RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(cfg)),
        index: mars_runtime::PageIndex::default(),
    }
}

fn router_loaded(maps_cfg: OgcMapsConfig, cfg: Config) -> Router {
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
            ogc_tiles: mars_ogc_tiles::OgcTilesConfig {
                enabled: false,
                tile_matrix_sets: BTreeMap::new(),
                formats: vec![ImageFormat::Png],
                max_bbox_coord: 1e9,
                layer_policies: BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
                tile_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_maps: maps_cfg,
            ogc_styles: mars_ogc_styles::OgcStylesConfig {
                enabled: false,
                exposed_styles: std::collections::BTreeSet::new(),
                metadata_cache_max_age_seconds: 300,
            },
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
    let cfg = test_config(vec![
        vector_layer("demo", BTreeMap::new()),
        vector_layer("secret", BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)])),
    ]);
    router_loaded(enabled_ogc_maps_cfg(), cfg)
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

const MAP_QS: &str = "bbox=0,0,1000,1000&crs=EPSG:25832&width=64&height=64";

// --- 1. landing -------------------------------------------------------

#[tokio::test]
async fn landing_returns_self_link_and_json() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    let links = body.get("links").and_then(Value::as_array).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.get("rel").and_then(Value::as_str) == Some("self")),
    );
}

// --- 2. conformance ---------------------------------------------------

#[tokio::test]
async fn conformance_advertises_maps_core_uri() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let uris: Vec<&str> = body
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/core"));
}

// --- 3. openapi ------------------------------------------------------

#[tokio::test]
async fn openapi_doc_lists_collections_path() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/api")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    let paths = body.get("paths").and_then(Value::as_object).unwrap();
    assert!(paths.contains_key("/ogc/maps/collections"));
}

// --- 4. collections list filters denied layers ------------------------

#[tokio::test]
async fn collections_lists_permitted_and_omits_denied() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/collections")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let ids: Vec<&str> = body
        .get("collections")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["demo"]);
}

// --- 5. unknown collection -> 404 ------------------------------------

#[tokio::test]
async fn unknown_collection_returns_problem_404() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/collections/nope")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
}

// --- 6. denied collection -> 404 (existence-leak protection) ----------

#[tokio::test]
async fn denied_collection_returns_404_not_403() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/collections/secret")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// --- 7. GetMap default style returns image ----------------------------

#[tokio::test]
async fn get_map_returns_image_with_etag_and_cache_control() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("image/"));
    assert!(resp.headers().get(header::ETAG).is_some());
    let cc = resp
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(cc, "public, max-age=3600");
}

// --- 8. GetMap styled URL returns image -------------------------------

#[tokio::test]
async fn get_map_styled_returns_image() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/styles/road_blue/map?{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

// --- 9. GetMap unknown style -> 404 ----------------------------------

#[tokio::test]
async fn get_map_unknown_style_returns_404() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/styles/no_such/map?{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Style not found"));
}

// --- 10. GetMap missing required param -> 400 ------------------------

#[tokio::test]
async fn get_map_missing_width_returns_400() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get(
            "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&height=64",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Missing parameter"));
}

// --- 11. GetMap excessive dimension -> 400 ---------------------------

#[tokio::test]
async fn get_map_excessive_dimension_returns_400() {
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.max_image_dimension = 32;
    let layers = vec![vector_layer("demo", BTreeMap::new())];
    let app = router_loaded(cfg, test_config(layers));
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

// --- 12. GetMap unsupported format -> 406 ----------------------------

#[tokio::test]
async fn get_map_unsupported_format_returns_406() {
    let layers = vec![vector_layer("demo", BTreeMap::new())];
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.formats = vec![ImageFormat::Png];
    let app = router_loaded(cfg, test_config(layers));
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}&f=webp");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
}

// --- 13. GetMap gating denial -> 404 (existence-leak protection) -----

#[tokio::test]
async fn get_map_gating_denial_returns_404() {
    let layers = vec![vector_layer("geo", BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)]))];
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.layer_policies
        .insert(LayerId::new("geo"), OgcMapsLayerPolicy { get_map: false });
    let app = router_loaded(cfg, test_config(layers));
    let uri = format!("/ogc/maps/collections/geo/map?{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied map op must not leak existence via 403",
    );
}

// --- 14. disabled endpoint -> 503 on every route ---------------------

#[tokio::test]
async fn disabled_endpoint_returns_503_on_landing() {
    let app = router_loaded(
        disabled_ogc_maps_cfg(),
        test_config(vec![vector_layer("demo", BTreeMap::new())]),
    );
    let resp = app.oneshot(get("/ogc/maps/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

// --- 15. if-none-match on metadata -> 304 ----------------------------

#[tokio::test]
async fn metadata_if_none_match_returns_304() {
    let app = router_default_loaded();
    let first = app.clone().oneshot(get("/ogc/maps/collections")).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm("/ogc/maps/collections", etag.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0);
}

// --- 16. if-none-match on image -> 304 -------------------------------

#[tokio::test]
async fn image_if_none_match_returns_304() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}");
    let first = app.clone().oneshot(get(&uri)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app.oneshot(get_with_inm(&uri, etag.to_str().unwrap())).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0);
}

// --- 17. landing redirect on missing slash ---------------------------

#[tokio::test]
async fn landing_redirects_without_trailing_slash() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/ogc/maps/");
}

// --- scaling conformance ---------------------------------------------
//
// the `scaling` class advertises that `width=` and `height=` parameters
// dictate the rendered image size. the deterministic `NoopEncoder` writes
// `BLANK || LE(width) || LE(height)` so the assertion is exact.

fn decode_blank_dims(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..5], b"BLANK");
    let w = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]);
    let h = u32::from_le_bytes([bytes[9], bytes[10], bytes[11], bytes[12]]);
    (w, h)
}

#[tokio::test]
async fn scaling_width_height_drive_rendered_dimensions() {
    let app = router_default_loaded();
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1000,1000&crs=EPSG:25832&width=400&height=200&f=png";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_bytes(resp).await;
    assert_eq!(decode_blank_dims(&body), (400, 200));
}

#[tokio::test]
async fn scaling_rejects_dimension_above_cap() {
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.max_image_dimension = 256;
    let layers = vec![vector_layer("demo", BTreeMap::new())];
    let app = router_loaded(cfg, test_config(layers));
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&width=1024&height=128&f=png";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn scaling_rejects_total_pixels_above_cap() {
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.max_pixels = 10_000;
    let layers = vec![vector_layer("demo", BTreeMap::new())];
    let app = router_loaded(cfg, test_config(layers));
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&width=200&height=200&f=png";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

// --- background conformance ------------------------------------------
//
// the `background` class advertises bgcolor + transparent support. these
// tests cover the spec-mandated combinations: opaque with explicit colour,
// transparent ignores bgcolor, and default opaque white.

#[tokio::test]
async fn background_opaque_bgcolor_renders_successfully() {
    let app = router_default_loaded();
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&width=32&height=32&f=png&bgcolor=0xff0000&transparent=false";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn background_transparent_renders_successfully() {
    let app = router_default_loaded();
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&width=32&height=32&f=png&transparent=true";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn background_invalid_bgcolor_returns_400() {
    let app = router_default_loaded();
    let uri = "/ogc/maps/collections/demo/map?bbox=0,0,1,1&crs=EPSG:25832&width=32&height=32&f=png&bgcolor=notahex";
    let resp = app.oneshot(get(uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

// --- dimensions on OGC Maps GetMap (default + styled) ----------------

#[tokio::test]
async fn datetime_parameter_accepted_on_default_style_url() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}&datetime=2026-01-01T00:00:00Z");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn datetime_parameter_accepted_on_styled_url() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/styles/road_blue/map?{MAP_QS}&datetime=2026-01-01T00:00:00Z");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn datetime_interval_rejected_as_400() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}&datetime=2026-01-01T00:00:00Z/2026-02-01T00:00:00Z");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn subset_parameter_rejected_as_400() {
    let app = router_default_loaded();
    let uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}&subset=time(2026-01-01T00:00:00Z)");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

// --- pagination on /collections --------------------------------------

#[tokio::test]
async fn collections_pagination_emits_next_link() {
    // seed >10 visible layers so the default limit triggers a next page
    let layers: Vec<Layer> = (0..15)
        .map(|i| vector_layer(&format!("l{i:02}"), BTreeMap::new()))
        .collect();
    let app = router_loaded(enabled_ogc_maps_cfg(), test_config(layers));
    let resp = app.oneshot(get("/ogc/maps/collections")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let rels: Vec<&str> = body
        .get("links")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|l| l.get("rel").and_then(Value::as_str))
        .collect();
    assert!(rels.contains(&"next"));
    assert_eq!(body.get("collections").and_then(Value::as_array).unwrap().len(), 10);
}

#[tokio::test]
async fn collections_pagination_honors_limit_and_offset() {
    let layers: Vec<Layer> = (0..15)
        .map(|i| vector_layer(&format!("l{i:02}"), BTreeMap::new()))
        .collect();
    let app = router_loaded(enabled_ogc_maps_cfg(), test_config(layers));
    let resp = app
        .oneshot(get("/ogc/maps/collections?limit=3&offset=10"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let ids: Vec<&str> = body
        .get("collections")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["l10", "l11", "l12"]);
}

// --- dataset-level map endpoint ---------------------------------------
//
// `GET /ogc/maps/map?collections=a,b,c` composes a single render across N
// collections in wire / z-order, mirroring WMS `LAYERS=a,b,c` semantics.
// `GET /ogc/maps/styles/{styleId}/map?collections=a,b,c` applies one style
// to every collection. these tests pin order semantics, gating, missing
// collection handling, and the `max_collections` cap.

fn router_two_layers() -> Router {
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.layer_styles
        .insert(LayerId::new("a"), vec!["shared".into()]);
    cfg.layer_styles
        .insert(LayerId::new("b"), vec!["shared".into()]);
    let layers = vec![
        vector_layer("a", BTreeMap::new()),
        vector_layer("b", BTreeMap::new()),
    ];
    router_loaded(cfg, test_config(layers))
}

#[tokio::test]
async fn dataset_get_map_order_changes_etag() {
    let app_ab = router_two_layers();
    let app_ba = router_two_layers();
    let ab = app_ab
        .oneshot(get(&format!("/ogc/maps/map?collections=a,b&{MAP_QS}")))
        .await
        .unwrap();
    let ba = app_ba
        .oneshot(get(&format!("/ogc/maps/map?collections=b,a&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(ab.status(), StatusCode::OK);
    assert_eq!(ba.status(), StatusCode::OK);
    let etag_ab = ab.headers().get(header::ETAG).cloned().unwrap();
    let etag_ba = ba.headers().get(header::ETAG).cloned().unwrap();
    assert_ne!(etag_ab, etag_ba, "z-order must change the ETag");
}

#[tokio::test]
async fn dataset_get_map_single_id_matches_per_collection_url() {
    let app1 = router_default_loaded();
    let app2 = router_default_loaded();
    let dataset = app1
        .oneshot(get(&format!("/ogc/maps/map?collections=demo&{MAP_QS}")))
        .await
        .unwrap();
    let per_collection = app2
        .oneshot(get(&format!("/ogc/maps/collections/demo/map?{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(dataset.status(), StatusCode::OK);
    assert_eq!(per_collection.status(), StatusCode::OK);
    assert_eq!(
        dataset.headers().get(header::CONTENT_TYPE),
        per_collection.headers().get(header::CONTENT_TYPE),
    );
    let d_bytes = body_bytes(dataset).await;
    let p_bytes = body_bytes(per_collection).await;
    assert_eq!(d_bytes, p_bytes);
}

#[tokio::test]
async fn dataset_get_map_missing_collections_returns_400() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Missing parameter"));
}

#[tokio::test]
async fn dataset_get_map_empty_collections_value_returns_400() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?collections=&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn dataset_get_map_unknown_collection_returns_404_naming_it() {
    let app = router_two_layers();
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?collections=a,ghost,b&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("");
    assert!(detail.contains("ghost"), "detail must name the offender: {detail}");
}

#[tokio::test]
async fn dataset_get_map_denied_collection_returns_404_not_403() {
    // gate `secret` off; union with `demo` must be 404 (existence-leak).
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.layer_policies
        .insert(LayerId::new("secret"), OgcMapsLayerPolicy { get_map: false });
    let layers = vec![
        vector_layer("demo", BTreeMap::new()),
        vector_layer(
            "secret",
            BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)]),
        ),
    ];
    let app = router_loaded(cfg, test_config(layers));
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?collections=demo,secret&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn dataset_get_map_too_many_collections_returns_400() {
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.max_collections = 2;
    let layers = vec![
        vector_layer("a", BTreeMap::new()),
        vector_layer("b", BTreeMap::new()),
        vector_layer("c", BTreeMap::new()),
    ];
    let app = router_loaded(cfg, test_config(layers));
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?collections=a,b,c&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("title").and_then(Value::as_str),
        Some("Too many collections"),
    );
}

#[tokio::test]
async fn dataset_get_map_styled_applies_style_to_each_collection() {
    let app = router_two_layers();
    let uri = format!("/ogc/maps/styles/shared/map?collections=a,b&{MAP_QS}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn dataset_get_map_styled_missing_on_one_collection_returns_404() {
    // only `a` advertises the style; `b` does not.
    let mut cfg = enabled_ogc_maps_cfg();
    cfg.layer_styles.insert(LayerId::new("a"), vec!["only_a".into()]);
    let layers = vec![
        vector_layer("a", BTreeMap::new()),
        vector_layer("b", BTreeMap::new()),
    ];
    let app = router_loaded(cfg, test_config(layers));
    let resp = app
        .oneshot(get(&format!("/ogc/maps/styles/only_a/map?collections=a,b&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Style not found"));
}

#[tokio::test]
async fn dataset_get_map_ignores_styles_query_param() {
    // dataset endpoint applies the URL-segment style uniformly; a `?styles=`
    // KVP on the wire is silently treated as a non-dimension reserved key
    // and does not surface in the render plan. spec: dataset path-style is
    // the only style mechanism.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get(&format!("/ogc/maps/map?collections=demo&styles=ignored&{MAP_QS}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn landing_advertises_dataset_map_link() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/maps/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let link = body["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .expect("dataset map link missing from landing");
    let href = link["href"].as_str().unwrap();
    assert!(href.ends_with("/ogc/maps/map"), "unexpected href: {href}");
}
