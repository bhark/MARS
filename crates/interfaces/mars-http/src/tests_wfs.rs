//! end-to-end-ish tests for the `/wfs` surface. uses a fake `FeatureSource`
//! so the suite does not depend on testcontainers; correctness against real
//! postgres lives in `mars-source-postgres` integration tests.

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
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_render_port::{Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer};
use mars_runtime::{Deps, Runtime, RuntimeState};
use mars_style::Stylesheet;
use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
use mars_types::{CrsCode, ImageFormat, Manifest};
use mars_wfs::WfsConfig;
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;
use tower::ServiceExt;

use crate::{
    CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WfsCapabilitiesCache,
    WmsCapabilitiesCache, router,
};

// --- shared fakes ------------------------------------------------------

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
struct FakeFeatureSource {
    /// rows the source returns for query_items, regardless of filter.
    rows: Vec<RowBytes>,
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

fn cfg_one_vector_layer() -> Config {
    let yaml = r##"
service: { name: t, title: "WFS Test", abstract: "test", contact_email: ops@x }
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

fn wfs_caps_cache() -> Arc<CapabilitiesCache> {
    fixed_cache(
        "<wfs:WFS_Capabilities xmlns:wfs=\"http://www.opengis.net/wfs/2.0\"><FeatureTypeList><FeatureType><Name>poi</Name></FeatureType></FeatureTypeList></wfs:WFS_Capabilities>",
    )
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

fn enabled_wfs_cfg() -> WfsConfig {
    WfsConfig {
        enabled: true,
        versions: vec!["2.0.0".to_owned()],
        formats: vec!["application/geo+json".to_owned()],
        default_format: Some("application/geo+json".to_owned()),
        max_features: 100,
        count_default: 10,
        declared_crs: Vec::new(),
    }
}

fn router_with_wfs(rows: Vec<RowBytes>, wfs_cfg: WfsConfig) -> Router {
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
            wfs: Some(WfsCapabilitiesCache { v200: wfs_caps_cache() }),
        },
        InterfacesConfig {
            wms: test_wms_cfg(),
            wmts: test_wmts_cfg(),
            ogc_tiles: test_ogc_tiles_cfg(),
            ogc_maps: test_ogc_maps_cfg(),
            ogc_styles: test_ogc_styles_cfg(),
            ogc_features: super::tests::test_ogc_features_cfg(),
            wfs: wfs_cfg,
            cors: None,
            gfi_templates: GfiTemplates::default(),
            feature_source: Some(feature_source),
            resolver: test_resolver(),
        },
        metrics,
    )
}

fn router_default() -> Router {
    router_with_wfs(make_rows(), enabled_wfs_cfg())
}

/// build a small set of rows. id 1 is a point (WKB little-endian point type=1).
fn make_rows() -> Vec<RowBytes> {
    let mut wkb = vec![1u8];
    wkb.extend_from_slice(&1u32.to_le_bytes());
    wkb.extend_from_slice(&10.0_f64.to_le_bytes());
    wkb.extend_from_slice(&55.0_f64.to_le_bytes());
    vec![RowBytes {
        feature_id: 1,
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

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

// --- tests ----------------------------------------------------------

#[tokio::test]
async fn get_capabilities_returns_200_xml() {
    let app = router_default();
    let resp = app
        .oneshot(get("/wfs?service=WFS&version=2.0.0&request=GetCapabilities"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("application/xml"));
    let body = body_str(resp).await;
    assert!(body.contains("FeatureTypeList"));
}

#[tokio::test]
async fn describe_feature_type_returns_xsd() {
    let app = router_default();
    let resp = app
        .oneshot(get(
            "/wfs?service=WFS&version=2.0.0&request=DescribeFeatureType&typeNames=poi",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("xs:schema") || body.contains("schema"));
}

#[tokio::test]
async fn get_feature_returns_geojson() {
    let app = router_default();
    let resp = app
        .oneshot(get(
            "/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames=poi&outputFormat=application/geo%2Bjson",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("FeatureCollection"));
    assert!(body.contains("\"name\":\"alpha\""));
}

#[tokio::test]
async fn get_feature_with_count_and_start_index() {
    let app = router_default();
    let resp = app
        .oneshot(get(
            "/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames=poi&count=1&startIndex=0&outputFormat=application/geo%2Bjson",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("\"numberReturned\":1"));
}

#[tokio::test]
async fn unknown_type_is_404() {
    let app = router_default();
    let resp = app
        .oneshot(get("/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames=ghost"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_str(resp).await;
    assert!(body.contains("ExceptionReport"));
}

#[tokio::test]
async fn endpoint_not_mounted_when_disabled() {
    // WFS disabled -> /wfs is not mounted at all -> 404 from axum (no handler).
    let mut cfg = enabled_wfs_cfg();
    cfg.enabled = false;
    let app = router_with_wfs(Vec::new(), cfg);
    let resp = app
        .oneshot(get("/wfs?service=WFS&version=2.0.0&request=GetCapabilities"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}
