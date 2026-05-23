#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::field_reassign_with_default
)]

use mars_config::{Config, WfsConfig};

use crate::parse::{GetFeatureParams, get_feature::ResultType};
use crate::prepare::resolve_get_feature;
use crate::{OutputFormat, WfsError};

fn config_with_vector_layer() -> Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "A", contact_email: "ops@x" }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces:
  wfs:
    enabled: true
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - { kind: postgis_table, from: poi, geometry_column: geom }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn make_params(type_names: Vec<String>) -> GetFeatureParams {
    GetFeatureParams {
        type_names,
        output_format: OutputFormat::GeoJson,
        count: Some(50),
        start_index: 0,
        srs_name: None,
        bbox: None,
        filter: None,
        filter_source: None,
        sort_by: Vec::new(),
        property_names: Vec::new(),
        result_type: ResultType::Results,
    }
}

#[test]
fn resolves_simple_get_feature() {
    let cfg = config_with_vector_layer();
    let wfs = WfsConfig::default();
    let req = make_params(vec!["poi".to_string()]);
    let resolved = resolve_get_feature(req, &cfg, &wfs).unwrap();
    assert_eq!(resolved.queries.len(), 1);
    assert_eq!(resolved.queries[0].layer.as_str(), "poi");
    assert_eq!(resolved.queries[0].query.limit, 50);
}

#[test]
fn unknown_type_rejects() {
    let cfg = config_with_vector_layer();
    let wfs = WfsConfig::default();
    let req = make_params(vec!["does-not-exist".to_string()]);
    let err = resolve_get_feature(req, &cfg, &wfs).unwrap_err();
    assert!(matches!(err, WfsError::UnknownTypeName { .. }));
}

#[test]
fn count_clamped_to_max_features() {
    let cfg = config_with_vector_layer();
    let mut wfs = WfsConfig::default();
    wfs.max_features = 100;
    let mut req = make_params(vec!["poi".to_string()]);
    req.count = Some(500);
    let resolved = resolve_get_feature(req, &cfg, &wfs).unwrap();
    assert_eq!(resolved.queries[0].query.limit, 100);
}

#[test]
fn missing_count_uses_default() {
    let cfg = config_with_vector_layer();
    let mut wfs = WfsConfig::default();
    wfs.count_default = 25;
    let mut req = make_params(vec!["poi".to_string()]);
    req.count = None;
    let resolved = resolve_get_feature(req, &cfg, &wfs).unwrap();
    assert_eq!(resolved.queries[0].query.limit, 25);
}
