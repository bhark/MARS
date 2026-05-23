//! integration tests for the /ogc/tiles surface. mirrors the WMTS oneshot
//! pattern in `tests.rs`; helpers here are deliberately separate so the
//! WMS / WMTS suite stays unchanged while this module owns its own router
//! fixtures.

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
use mars_ogc_tiles::{OgcTilesConfig, OgcTilesLayerPolicy};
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
    fn encode(&self, pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
        // deterministic marker shared with the WMS / WMTS suite: callers can
        // recover the canvas dimensions and the parity test asserts byte
        // equality across the two protocols.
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

// --- tile-matrix-set + config helpers -----------------------------------

/// single-level TMS scaled so the level-0 tile spans 16 native units. shared
/// with the WMTS helper so the parity test reuses the same routing.
fn dk_25832_tms() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:25832"),
        top_left: [0.0, 1024.0],
        tile_size: [16, 16],
        // sd chosen so pixel_size_units = 1.0; level-0 tile spans 16 units.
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
        layer_policies: std::collections::BTreeMap::new(),
        layer_styles: std::collections::BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_wmts_cfg() -> WmtsConfig {
    let mut sets = BTreeMap::new();
    sets.insert("dk_25832".to_owned(), dk_25832_tms());
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: std::collections::BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

/// permissive OGC API - Tiles config: endpoint enabled, one TMS, PNG+JPEG
/// formats, no layer denials. callers add denials via [`with_denied_layer`].
fn test_ogc_tiles_cfg_enabled() -> OgcTilesConfig {
    let mut sets = BTreeMap::new();
    sets.insert("dk_25832".to_owned(), dk_25832_tms());
    OgcTilesConfig {
        enabled: true,
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png, ImageFormat::Jpeg],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        tile_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

/// extend an OGC config with a layer-policy denial. mirrors how the
/// per-layer `request_gating` map lowers into `layer_policies` at startup.
fn with_layer_policy(mut cfg: OgcTilesConfig, layer: &str, policy: OgcTilesLayerPolicy) -> OgcTilesConfig {
    cfg.layer_policies.insert(LayerId::new(layer), policy);
    cfg
}

/// shared minimal `Config` used by every loaded-runtime test. carries one
/// "default" postgis source plus the layers the caller supplies. `bbox=None`
/// on each layer so collections extents stay unset; tests focus on the wire
/// surface rather than extent bookkeeping.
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
            m.insert("dk_25832".to_owned(), dk_25832_tms());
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

/// vector layer with a single PostgisTable binding pointing at a binding id
/// that the manifest will not carry; the renderer's level picker returns
/// None for it so the layer contributes no draw ops and the encoder emits
/// the deterministic BLANK marker. perfectly fine for wire-shape assertions.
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

/// `RuntimeState` carrying a config but an empty manifest. bypasses the
/// `from_config_and_manifest` validator (which insists every layer's
/// binding is present in the manifest) so we can exercise the http edge
/// without standing up the full compile pipeline. renders short-circuit on
/// "no binding in manifest" and return an encoded blank tile -- exactly
/// what the wire-level tests need.
fn loaded_state(cfg: Config) -> RuntimeState {
    RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(cfg)),
        index: mars_runtime::PageIndex::default(),
    }
}

fn router_loaded(ogc_cfg: OgcTilesConfig, cfg: Config) -> Router {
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
            ogc_tiles: ogc_cfg,
            ogc_maps: mars_ogc_maps::OgcMapsConfig {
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
            },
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

/// default-loaded router: one permitted "demo" layer + one denied "secret"
/// layer (denied at OgcTilesGetCollection). the parity / 304 / gating
/// suites all pivot off this fixture; specific tests rebuild it when they
/// need a different config / gating.
fn router_default_loaded() -> Router {
    let cfg = test_config(vec![
        vector_layer("demo", BTreeMap::new()),
        vector_layer("secret", BTreeMap::from([(ServiceOp::OgcTilesGetCollection, false)])),
    ]);
    router_loaded(test_ogc_tiles_cfg_enabled(), cfg)
}

async fn body_bytes(resp: Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec()
}

async fn body_str(resp: Response) -> String {
    String::from_utf8_lossy(&body_bytes(resp).await).into_owned()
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
    let resp = app.oneshot(get("/ogc/tiles/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    let links = body.get("links").and_then(Value::as_array).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.get("rel").and_then(Value::as_str) == Some("self")),
        "missing self link: {body}",
    );
}

// --- 2. conformance -----------------------------------------------------

#[tokio::test]
async fn conformance_advertises_common_core_uri() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let uris: Vec<&str> = body
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        uris.contains(&"http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core"),
        "missing common/core: {uris:?}",
    );
}

// --- 3. collections list filters denied layers --------------------------

#[tokio::test]
async fn collections_lists_permitted_layers_once_and_omits_denied() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let ids: Vec<&str> = body
        .get("collections")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["demo"], "unexpected collection ids: {ids:?}");
}

// --- 4. unknown collection 404 -----------------------------------------

#[tokio::test]
async fn unknown_collection_returns_problem_json_404() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections/nope")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(404));
}

// --- 5. denied collection 404 (existence-leak protection) ---------------

#[tokio::test]
async fn denied_collection_returns_404_not_403() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections/secret")).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied collection must not leak existence via 403",
    );
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 6. unknown TMS on visible collection -> distinct title -------------

#[tokio::test]
async fn unknown_tms_on_visible_collection_distinguishes_from_collection_not_found() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/nope"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("title").and_then(Value::as_str),
        Some("Tile matrix set not found"),
        "title must distinguish missing TMS from missing collection",
    );
}

// --- 7. tile fetch -> 200 + image + etag + cache-control ----------------

#[tokio::test]
async fn tile_fetch_returns_image_with_etag_and_cache_control() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(
        ct.to_str().unwrap().starts_with("image/"),
        "expected image content-type, got: {ct:?}",
    );
    assert!(resp.headers().get(header::ETAG).is_some(), "expected ETag header");
    let cc = resp
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(cc, "public, max-age=3600");
}

// --- 8. if-none-match exact -> 304 + same etag + cc + empty body --------

#[tokio::test]
async fn tile_if_none_match_exact_returns_304_with_empty_body() {
    let app = router_default_loaded();
    let first = app
        .clone()
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm(
            "/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0",
            etag.to_str().unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
    assert_eq!(cc, "public, max-age=3600");
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0, "304 body must be empty");
}

// --- 9. if-none-match `*` -> 304 ---------------------------------------

#[tokio::test]
async fn tile_if_none_match_wildcard_returns_304() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get_with_inm(
            "/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0",
            "*",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
}

// --- 10. tile fetch f=jpeg -> image/jpeg --------------------------------

#[tokio::test]
async fn tile_fetch_with_f_jpeg_returns_jpeg() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=jpeg"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "image/jpeg");
}

// --- 11. tile fetch f=tiff -> 400 (parse-stage failure) -----------------

#[tokio::test]
async fn tile_fetch_with_unknown_format_returns_400_problem_json() {
    // `tiff` parses through neither mime nor extension table, so the path
    // parser rejects it before the resolver sees the request. matches the
    // wire contract Team C committed: 400 InvalidParam, not 406.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=tiff"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(400));
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Invalid parameter"));
}

// --- 11b. tile fetch f=webp when webp not in formats -> 406 ------------

#[tokio::test]
async fn tile_fetch_with_disabled_format_returns_406_problem_json() {
    // `webp` parses cleanly but is absent from cfg.formats, so resolve
    // rejects it as UnsupportedMediaType -> 406 + problem+json.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=webp"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(406));
}

// --- 12. tile gating denial (collection visible but tile denied) -------

#[tokio::test]
async fn tile_gating_denial_returns_404_problem_json() {
    // layer "geo" permits OgcTilesGetCollection but denies OgcTilesGetTile;
    // collection metadata is reachable, but tile fetches must collapse to a
    // neutral 404 so denied-vs-absent cannot be distinguished on the wire.
    let ogc_cfg = with_layer_policy(
        test_ogc_tiles_cfg_enabled(),
        "geo",
        OgcTilesLayerPolicy {
            get_tile: false,
            get_collection: true,
        },
    );
    let cfg = test_config(vec![vector_layer(
        "geo",
        BTreeMap::from([(ServiceOp::OgcTilesGetTile, false)]),
    )]);
    let app = router_loaded(ogc_cfg, cfg);
    let resp = app
        .oneshot(get("/ogc/tiles/collections/geo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied tile op must not leak existence via 403",
    );
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(404));
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 13. metadata ETag round-trip on /collections -----------------------

#[tokio::test]
async fn metadata_etag_round_trip_returns_304() {
    let app = router_default_loaded();
    let first = app.clone().oneshot(get("/ogc/tiles/collections")).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm("/ogc/tiles/collections", etag.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0);
}

// --- 14. openapi doc ----------------------------------------------------

#[tokio::test]
async fn openapi_doc_is_parseable_and_lists_collections_path() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/api")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    let json: Value = serde_json::from_str(&body).unwrap();
    assert!(json.get("openapi").is_some(), "openapi field missing");
    let paths = json.get("paths").and_then(Value::as_object).unwrap();
    assert!(
        paths.contains_key("/ogc/tiles/collections"),
        "/ogc/tiles/collections path missing from openapi doc",
    );
}
