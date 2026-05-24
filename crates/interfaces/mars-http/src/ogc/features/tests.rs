//! end-to-end-ish tests for the `/ogc/features` surface. fake
//! `FeatureSource` keeps the suite docker-free.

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
use mars_ogc_features::OgcFeaturesConfig;
use serde_json::Value;
use tower::ServiceExt;

use crate::test_support::*;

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
        count_matched: false,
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
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.ogc_features = cfg;
    cfgs.feature_source = Some(feature_source);
    router_from(runtime, cfgs)
}

pub(crate) fn make_rows() -> Vec<RowBytes> {
    // single point feature in EPSG:4326 to keep no-op reprojection trivial
    let mut wkb = vec![1u8];
    wkb.extend_from_slice(&1u32.to_le_bytes());
    wkb.extend_from_slice(&10.0_f64.to_le_bytes());
    wkb.extend_from_slice(&55.0_f64.to_le_bytes());
    vec![RowBytes {
        feature_id: mars_source::FeatureId::I64(42),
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

// --- feature-id parse-by-kind suite --------------------------------------
//
// these tests cover commit 10: the /items/{id} handler decodes the path
// segment according to the binding's declared FeatureIdKind in the manifest,
// not via a hardcoded i64 parse.

fn cfg_layer_with_table(table: &str) -> Config {
    let yaml = format!(
        r##"
service: {{ name: t, title: "OGC Features Test", abstract: "test", contact_email: ops@x }}
sources:
  - {{ id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:4326 }}
artifacts:
  store: {{ type: fs, path: /tmp }}
  cache: {{ path: /tmp/c, max_size: 1GiB }}
scales:
  bands: [{{ name: hi, max_denom_exclusive: 25000 }}]
interfaces: {{}}
reprojection:
  allowlist: [EPSG:4326]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - source: default
        kind: postgis_table
        from: {table}
        geometry_column: geom
        id_column: id
        attributes: [name, kind]
"##
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

fn manifest_with_kind(table: &str, kind: mars_types::FeatureIdKind) -> mars_types::Manifest {
    use mars_types::{Bbox, BindingId, BindingMetadata, CrsCode};
    let mut m = mars_types::Manifest::empty(1, "test");
    m.bindings.push(BindingMetadata {
        binding_id: BindingId::try_new(table).unwrap(),
        source_table: table.to_owned(),
        native_crs: CrsCode::new("EPSG:4326"),
        feature_count_total: 0,
        combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        levels: vec![],
        page_membership_sidecar: None,
        cycles_since_reconcile: 0,
        last_reconcile_at: None,
        attribute_schemas: vec![],
        feature_id_kind: kind,
    });
    m
}

fn loaded_state_with(cfg: Config, manifest: mars_types::Manifest) -> mars_runtime::RuntimeState {
    mars_runtime::RuntimeState {
        manifest,
        stylesheet: mars_style::Stylesheet::default(),
        config: Some(Arc::new(cfg)),
        index: mars_runtime::PageIndex::default(),
    }
}

fn router_with_kind(rows: Vec<RowBytes>, kind: mars_types::FeatureIdKind) -> Router {
    let table = "poi";
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state_with(
        cfg_layer_with_table(table),
        manifest_with_kind(table, kind),
    )));
    let feature_source: Arc<dyn FeatureSource> = Arc::new(FakeFeatureSource { rows });
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.ogc_features = enabled_ogc_features_cfg();
    cfgs.feature_source = Some(feature_source);
    router_from(runtime, cfgs)
}

fn rows_for(feature_id: mars_source::FeatureId) -> Vec<RowBytes> {
    let mut wkb = vec![1u8];
    wkb.extend_from_slice(&1u32.to_le_bytes());
    wkb.extend_from_slice(&10.0_f64.to_le_bytes());
    wkb.extend_from_slice(&55.0_f64.to_le_bytes());
    vec![RowBytes {
        feature_id,
        geometry: bytes::Bytes::from(wkb),
        attributes: vec![("name".to_owned(), AttrValue::String("alpha".to_owned()))],
        row_key: mars_source::SourceRowKey::ZERO,
        dim_tuple: mars_types::DimensionTuple::empty(),
    }]
}

#[tokio::test]
async fn item_i64_binding_numeric_id_returns_200() {
    let app = router_with_kind(
        rows_for(mars_source::FeatureId::I64(42)),
        mars_types::FeatureIdKind::I64,
    );
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/42"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    // i64 ids serialise as json numbers via FeatureId's Serialize impl
    assert!(body.contains("\"id\":42"), "body: {body}");
}

#[tokio::test]
async fn item_i64_binding_non_numeric_id_returns_400() {
    let app = router_with_kind(
        rows_for(mars_source::FeatureId::I64(42)),
        mars_types::FeatureIdKind::I64,
    );
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/abc"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let json = body_json(resp).await;
    assert_eq!(
        json.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-features/invalid-feature-id"),
    );
}

#[tokio::test]
async fn item_uuid_binding_valid_uuid_returns_200() {
    let u = uuid::Uuid::parse_str("0191e9c0-1234-7000-8000-000000000001").unwrap();
    let app = router_with_kind(
        rows_for(mars_source::FeatureId::Uuid(u)),
        mars_types::FeatureIdKind::Uuid,
    );
    let uri = format!("/ogc/features/collections/poi/items/{u}");
    let resp = app.oneshot(get(&uri)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    // uuid ids serialise as json strings via FeatureId's Serialize impl
    assert!(body.contains(&format!("\"id\":\"{u}\"")), "body: {body}");
}

#[tokio::test]
async fn item_uuid_binding_invalid_uuid_returns_400() {
    let u = uuid::Uuid::parse_str("0191e9c0-1234-7000-8000-000000000001").unwrap();
    let app = router_with_kind(
        rows_for(mars_source::FeatureId::Uuid(u)),
        mars_types::FeatureIdKind::Uuid,
    );
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/not-a-uuid"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn item_string_binding_arbitrary_id_returns_200() {
    let app = router_with_kind(
        rows_for(mars_source::FeatureId::String("alpha-7".to_owned())),
        mars_types::FeatureIdKind::String,
    );
    let resp = app
        .oneshot(get("/ogc/features/collections/poi/items/alpha-7"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("\"id\":\"alpha-7\""), "body: {body}");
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
async fn items_omits_number_matched_when_count_matched_disabled() {
    let app = router_with_features(make_rows());
    let resp = app.oneshot(get("/ogc/features/collections/poi/items")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    assert!(json.get("numberMatched").is_none(), "json: {json}");
}

#[tokio::test]
async fn items_includes_number_matched_when_count_matched_enabled() {
    let rows = make_rows();
    let expected = rows.len() as u64;
    let mut cfg = enabled_ogc_features_cfg();
    cfg.count_matched = true;
    let app = router_with_features_cfg(rows, cfg);
    let resp = app.oneshot(get("/ogc/features/collections/poi/items")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = body_json(resp).await;
    assert_eq!(
        json.get("numberMatched").and_then(Value::as_u64),
        Some(expected),
        "json: {json}",
    );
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
        .oneshot(get_with_inm(
            "/ogc/features/collections/poi/items?limit=1&offset=0",
            etag.to_str().unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
}
