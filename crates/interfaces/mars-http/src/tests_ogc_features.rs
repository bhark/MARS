//! end-to-end-ish tests for the `/ogc/features` surface. fake
//! `FeatureSource` keeps the suite docker-free.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use mars_config::Config;
use mars_features::{
    AttrValue, FeatureError, FeatureFilter, FeaturePage, FeatureQuery, FeatureSource, RowBytes, SourceBinding,
};
use mars_observability::Metrics;
use mars_ogc_features::OgcFeaturesConfig;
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

#[derive(Debug, Default)]
pub(crate) struct FakeFeatureSource {
    pub(crate) rows: Vec<RowBytes>,
}

#[async_trait]
impl FeatureSource for FakeFeatureSource {
    async fn query_items<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        query: &'a FeatureQuery,
    ) -> Result<FeaturePage, FeatureError> {
        let offset = query.offset as usize;
        let limit = query.limit as usize;
        let rows: Vec<RowBytes> = self.rows.iter().skip(offset).take(limit).cloned().collect();
        Ok(FeaturePage::new(rows, None, query.limit, query.offset))
    }

    async fn get_item<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        feature_id: i64,
    ) -> Result<Option<RowBytes>, FeatureError> {
        let want = u64::try_from(feature_id).ok();
        Ok(want.and_then(|id| self.rows.iter().find(|r| r.feature_id == id).cloned()))
    }

    async fn count_matched<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _filter: &'a FeatureFilter,
    ) -> Result<Option<u64>, FeatureError> {
        Ok(Some(self.rows.len() as u64))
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

pub(crate) fn cfg_one_vector_layer() -> Config {
    let yaml = r##"
service: { name: t, title: "OGC Features Test", abstract: "test", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:4326 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
reprojection:
  allowlist: [EPSG:4326]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - source: default
        kind: postgis_table
        from: poi
        geometry_column: geom
        id_column: id
        attributes: [name, kind]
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
    WmtsConfig {
        tile_matrix_sets: std::collections::BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: std::collections::BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_ogc_tiles_cfg() -> OgcTilesConfig {
    OgcTilesConfig {
        enabled: false,
        tile_matrix_sets: std::collections::BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: std::collections::BTreeMap::new(),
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
        layer_policies: std::collections::BTreeMap::new(),
        layer_styles: std::collections::BTreeMap::new(),
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn test_ogc_styles_cfg() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: false,
        exposed_styles: std::collections::BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

pub(crate) fn enabled_ogc_features_cfg() -> OgcFeaturesConfig {
    OgcFeaturesConfig {
        enabled: true,
        formats: vec![
            "application/geo+json".to_owned(),
            "application/gml+xml;version=3.2".to_owned(),
            "text/html".to_owned(),
        ],
        default_format: None,
        max_features: 100,
        count_default: 10,
        declared_crs: Vec::new(),
        metadata_cache_max_age_seconds: 300,
        items_cache_max_age_seconds: 60,
        html: true,
    }
}

pub(crate) fn router_with_features(rows: Vec<RowBytes>) -> Router {
    router_with_features_cfg(rows, enabled_ogc_features_cfg())
}

pub(crate) fn router_with_features_cfg(rows: Vec<RowBytes>, cfg: OgcFeaturesConfig) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg_one_vector_layer())));
    let feature_source: Arc<dyn FeatureSource> = Arc::new(FakeFeatureSource { rows });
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
            ogc_styles: test_ogc_styles_cfg(),
            ogc_features: cfg,
            wfs: super::tests::test_wfs_cfg(),
            cors: None,
            gfi_templates: GfiTemplates::default(),
            feature_source: Some(feature_source),
            resolver: test_resolver(),
        },
        metrics,
    )
}

pub(crate) fn make_rows() -> Vec<RowBytes> {
    // single point feature in EPSG:4326 to keep no-op reprojection trivial
    let mut wkb = vec![1u8];
    wkb.extend_from_slice(&1u32.to_le_bytes());
    wkb.extend_from_slice(&10.0_f64.to_le_bytes());
    wkb.extend_from_slice(&55.0_f64.to_le_bytes());
    vec![RowBytes {
        feature_id: 42,
        geometry: bytes::Bytes::from(wkb),
        attributes: vec![
            ("name".to_owned(), AttrValue::String("alpha".to_owned())),
            ("kind".to_owned(), AttrValue::String("a".to_owned())),
        ],
        row_key: mars_source::SourceRowKey::ZERO,
        dim_tuple: mars_types::DimensionTuple::empty(),
    }]
}

async fn body_str(resp: Response) -> String {
    let bytes = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn body_json(resp: Response) -> Value {
    let bytes = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

// --- tests ----------------------------------------------------------

#[tokio::test]
async fn landing_returns_200_with_conformance_link() {
    let app = router_with_features(Vec::new());
    let resp = app.oneshot(get("/ogc/features/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    let links = json.get("links").and_then(Value::as_array).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.get("rel").and_then(Value::as_str) == Some("http://www.opengis.net/def/rel/ogc/1.0/conformance"))
    );
}

#[tokio::test]
async fn conformance_lists_classes() {
    let app = router_with_features(Vec::new());
    let resp = app.oneshot(get("/ogc/features/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    let conf = json.get("conformsTo").and_then(Value::as_array).unwrap();
    assert!(!conf.is_empty());
}

#[tokio::test]
async fn collections_lists_vector_layer() {
    let app = router_with_features(Vec::new());
    let resp = app.oneshot(get("/ogc/features/collections")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    let coll = json.get("collections").and_then(Value::as_array).unwrap();
    assert!(coll.iter().any(|c| c.get("id").and_then(Value::as_str) == Some("poi")));
}

#[tokio::test]
async fn collection_by_id_has_items_link() {
    let app = router_with_features(Vec::new());
    let resp = app.oneshot(get("/ogc/features/collections/poi")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    let links = json.get("links").and_then(Value::as_array).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.get("rel").and_then(Value::as_str) == Some("items"))
    );
}

#[tokio::test]
async fn queryables_returns_json_schema() {
    let app = router_with_features(Vec::new());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/queryables"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    assert_eq!(json.get("type").and_then(Value::as_str), Some("object"));
    assert!(json.get("properties").is_some());
}

#[tokio::test]
async fn schema_returns_json_schema() {
    let app = router_with_features(Vec::new());
    let resp = app.oneshot(get("/ogc/features/collections/poi/schema")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    assert_eq!(json.get("type").and_then(Value::as_str), Some("object"));
}

#[tokio::test]
async fn items_returns_geojson() {
    let app = router_with_features(make_rows());
    let resp = app.oneshot(get("/ogc/features/collections/poi/items")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("\"type\":\"FeatureCollection\""));
    assert!(body.contains("\"name\":\"alpha\""));
}

#[tokio::test]
async fn items_f_gml_returns_gml() {
    let app = router_with_features(make_rows());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items?f=gml"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("application/gml+xml"));
    let body = body_str(resp).await;
    assert!(body.contains("FeatureCollection"));
}

#[tokio::test]
async fn items_f_html_returns_html() {
    let app = router_with_features(make_rows());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items?f=html"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "text/html");
    let body = body_str(resp).await;
    assert!(body.contains("<table"));
}

#[tokio::test]
async fn items_pagination_emits_next_prev_links() {
    let app = router_with_features(make_rows());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items?limit=5&offset=10"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("\"rel\":\"prev\""));
    assert!(body.contains("\"rel\":\"next\""));
}

#[tokio::test]
async fn item_by_id_returns_200() {
    let app = router_with_features(make_rows());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/42"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("\"id\":42"));
}

#[tokio::test]
async fn item_unknown_id_is_404() {
    let app = router_with_features(make_rows());
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/999"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
}

#[tokio::test]
async fn unknown_collection_is_404() {
    let app = router_with_features(make_rows());
    let resp = app.oneshot(get("/ogc/features/collections/ghost")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn items_etag_roundtrip_to_304() {
    let app = router_with_features(make_rows());
    let first = app
        .clone()
        .oneshot(get("/ogc/features/collections/poi/items?limit=1&offset=0"))
        .await
        .unwrap();
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/ogc/features/collections/poi/items?limit=1&offset=0")
                .header(header::IF_NONE_MATCH, etag.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn endpoint_not_mounted_when_disabled() {
    let mut cfg = enabled_ogc_features_cfg();
    cfg.enabled = false;
    let app = router_with_features_cfg(Vec::new(), cfg);
    let resp = app.oneshot(get("/ogc/features/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}
