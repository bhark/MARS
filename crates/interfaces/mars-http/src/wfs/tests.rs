//! end-to-end-ish tests for the `/wfs` surface. uses a fake `FeatureSource`
//! so the suite does not depend on testcontainers; correctness against real
//! postgres lives in `mars-source-postgres` integration tests.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::http::{StatusCode, header};
use mars_config::Config;
use mars_features::{
    AttrValue, FeatureError, FeatureFilter, FeaturePage, FeatureQuery, FeatureSource, RowBytes, SourceBinding,
};
use mars_observability::Metrics;
use mars_wfs::WfsConfig;
use tower::ServiceExt;

use crate::WfsCapabilitiesCache;
use crate::test_support::*;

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
        feature_id: &'a mars_source::FeatureId,
    ) -> Result<Option<RowBytes>, FeatureError> {
        Ok(self.rows.iter().find(|r| r.feature_id == *feature_id).cloned())
    }

    async fn count_matched<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _filter: &'a FeatureFilter,
    ) -> Result<Option<u64>, FeatureError> {
        Ok(Some(self.rows.len() as u64))
    }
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

fn wfs_caps_cache() -> Arc<crate::CapabilitiesCache> {
    fixed_cache(
        "<wfs:WFS_Capabilities xmlns:wfs=\"http://www.opengis.net/wfs/2.0\"><FeatureTypeList><FeatureType><Name>poi</Name></FeatureType></FeatureTypeList></wfs:WFS_Capabilities>",
    )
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
        default_namespace: None,
    }
}

fn router_with_wfs(rows: Vec<RowBytes>, wfs_cfg: WfsConfig) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg_one_vector_layer())));
    let feature_source: Arc<dyn FeatureSource> = Arc::new(FakeFeatureSource { rows });
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wfs = wfs_cfg;
    cfgs.feature_source = Some(feature_source);
    router_from_with_caps(runtime, cfgs, Some(WfsCapabilitiesCache { v200: wfs_caps_cache() }))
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
        feature_id: mars_source::FeatureId::I64(1),
        geometry: bytes::Bytes::from(wkb),
        attributes: vec![
            ("name".to_owned(), AttrValue::String("alpha".to_owned())),
            ("kind".to_owned(), AttrValue::String("a".to_owned())),
        ],
        row_key: mars_source::SourceRowKey::ZERO,
        dim_tuple: mars_types::DimensionTuple::empty(),
    }]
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
