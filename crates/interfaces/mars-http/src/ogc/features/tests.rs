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

// --- Part 4 write suite --------------------------------------------------
//
// exercises POST/PUT/PATCH/DELETE over HTTP against a recording fake write
// source. proves: routes are mounted (no 405), gating defaults to deny,
// status codes match the spec, and a missing write adapter is a typed error
// rather than a panic.

use std::sync::Mutex as StdMutex;

use mars_features::{FeatureWrite, FeatureWriteSource};

#[derive(Debug, Default)]
struct FakeWriteSource {
    // last decoded write op, for assertion. records the method that was hit.
    calls: StdMutex<Vec<String>>,
    // when true, replace/update/delete report "row missing" -> 404.
    missing: bool,
}

#[async_trait]
impl FeatureWriteSource for FakeWriteSource {
    async fn create_feature<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _write: &'a FeatureWrite,
    ) -> Result<mars_source::FeatureId, FeatureError> {
        self.calls.lock().unwrap().push("create".into());
        Ok(mars_source::FeatureId::I64(101))
    }

    async fn replace_feature<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _feature_id: &'a mars_source::FeatureId,
        _write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError> {
        self.calls.lock().unwrap().push("replace".into());
        Ok(!self.missing)
    }

    async fn update_feature<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _feature_id: &'a mars_source::FeatureId,
        _write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError> {
        self.calls.lock().unwrap().push("update".into());
        Ok(!self.missing)
    }

    async fn delete_feature<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _feature_id: &'a mars_source::FeatureId,
    ) -> Result<bool, FeatureError> {
        self.calls.lock().unwrap().push("delete".into());
        Ok(!self.missing)
    }
}

fn cfg_writable_layer() -> Config {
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
    ows:
      request_gating:
        ogc_features_create_item: true
        ogc_features_replace_item: true
        ogc_features_update_item: true
        ogc_features_delete_item: true
"##;
    serde_yaml_ng::from_str(yaml).unwrap()
}

// build a router whose layer permits writes and (optionally) carries a write
// adapter. `missing` drives the fake's row-presence behaviour.
fn router_writable(with_adapter: bool, missing: bool) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg_writable_layer())));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.ogc_features = enabled_ogc_features_cfg();
    cfgs.feature_source = Some(Arc::new(FakeFeatureSource::default()));
    if with_adapter {
        cfgs.feature_write_source = Some(Arc::new(FakeWriteSource {
            missing,
            ..Default::default()
        }));
    }
    router_from(runtime, cfgs)
}

// read-only router: layer does NOT permit writes (default deny) but a write
// adapter is wired, so we prove the per-layer gate is what rejects.
fn router_read_only_with_adapter() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg_one_vector_layer())));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.ogc_features = enabled_ogc_features_cfg();
    cfgs.feature_source = Some(Arc::new(FakeFeatureSource::default()));
    cfgs.feature_write_source = Some(Arc::new(FakeWriteSource::default()));
    router_from(runtime, cfgs)
}

fn req(method: &str, uri: &str, body: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/geo+json")
        .body(axum::body::Body::from(body.to_owned()))
        .unwrap()
}

const POINT_FEATURE: &str =
    r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[10,55]},"properties":{"name":"a"}}"#;

#[tokio::test]
async fn post_create_returns_201_with_location() {
    let app = router_writable(true, false);
    let resp = app
        .oneshot(req("POST", "/ogc/features/collections/poi/items", POINT_FEATURE))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let loc = resp.headers().get(header::LOCATION).cloned().unwrap();
    assert_eq!(
        loc.to_str().unwrap(),
        "http://localhost/ogc/features/collections/poi/items/101"
    );
}

#[tokio::test]
async fn put_replace_returns_204() {
    let app = router_writable(true, false);
    let resp = app
        .oneshot(req("PUT", "/ogc/features/collections/poi/items/5", POINT_FEATURE))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn patch_update_returns_204() {
    let app = router_writable(true, false);
    let body = r#"{"type":"Feature","properties":{"name":"b"}}"#;
    let resp = app
        .oneshot(req("PATCH", "/ogc/features/collections/poi/items/5", body))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_returns_204() {
    let app = router_writable(true, false);
    let resp = app
        .oneshot(req("DELETE", "/ogc/features/collections/poi/items/5", ""))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_missing_feature_returns_404() {
    let app = router_writable(true, true);
    let resp = app
        .oneshot(req("DELETE", "/ogc/features/collections/poi/items/5", ""))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn put_missing_feature_returns_404() {
    let app = router_writable(true, true);
    let resp = app
        .oneshot(req("PUT", "/ogc/features/collections/poi/items/5", POINT_FEATURE))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn post_create_without_geometry_is_400() {
    let app = router_writable(true, false);
    let body = r#"{"type":"Feature","geometry":null,"properties":{"name":"a"}}"#;
    let resp = app
        .oneshot(req("POST", "/ogc/features/collections/poi/items", body))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_unknown_property_is_400() {
    let app = router_writable(true, false);
    let body = r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},"properties":{"ghost":1}}"#;
    let resp = app
        .oneshot(req("POST", "/ogc/features/collections/poi/items", body))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_on_read_only_layer_is_404() {
    // default-deny gating collapses to the existence-leak-safe 404.
    let app = router_read_only_with_adapter();
    let resp = app
        .oneshot(req("POST", "/ogc/features/collections/poi/items", POINT_FEATURE))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn post_without_write_adapter_is_501() {
    // layer permits the op but no write adapter is wired -> typed not-implemented.
    let app = router_writable(false, false);
    let resp = app
        .oneshot(req("POST", "/ogc/features/collections/poi/items", POINT_FEATURE))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn conformance_advertises_part4_when_writable() {
    let app = router_writable(true, false);
    let resp = app.oneshot(get("/ogc/features/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(
        body.contains("ogcapi-features-4/1.0/conf/create-replace-delete"),
        "body: {body}"
    );
    assert!(body.contains("ogcapi-features-4/1.0/conf/update"), "body: {body}");
}
