#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_features::AttrValue;
use mars_types::FeatureId;

use super::{WriteOp, any_collection_writable, decode_feature_write, resolve_write};
use crate::OgcFeaturesError;

fn cfg_read_only() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "A", contact_email: ops@x }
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
layers:
  - name: roads
    title: "Roads"
    type: line
    sources:
      - { kind: postgis_table, from: roads, geometry_column: g, attributes: [name, kind] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn cfg_writable() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "A", contact_email: ops@x }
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
layers:
  - name: roads
    title: "Roads"
    type: line
    sources:
      - { kind: postgis_table, from: roads, geometry_column: g, attributes: [name, kind] }
    ows:
      request_gating: { ogc_features_create_item: true }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn write_default_deny_on_read_only_layer() {
    let cfg = cfg_read_only();
    let err = resolve_write("roads", WriteOp::Create, &cfg).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::OperationNotPermitted { .. }));
}

#[test]
fn write_allowed_when_op_gated_on() {
    let cfg = cfg_writable();
    let r = resolve_write("roads", WriteOp::Create, &cfg).unwrap();
    assert_eq!(r.layer.as_str(), "roads");
}

#[test]
fn write_op_not_in_gating_still_denied() {
    // only create is enabled; delete remains default-deny.
    let cfg = cfg_writable();
    let err = resolve_write("roads", WriteOp::Delete, &cfg).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::OperationNotPermitted { .. }));
}

#[test]
fn write_unknown_collection_is_not_found() {
    let cfg = cfg_writable();
    let err = resolve_write("ghost", WriteOp::Create, &cfg).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::CollectionNotFound(_)));
}

#[test]
fn any_collection_writable_tracks_gating() {
    assert!(!any_collection_writable(&cfg_read_only()));
    assert!(any_collection_writable(&cfg_writable()));
}

#[test]
fn decode_feature_with_geometry_and_props() {
    let body = br#"{"type":"Feature","geometry":{"type":"Point","coordinates":[1,2]},
        "properties":{"name":"a","kind":3}}"#;
    let allowed = vec!["name".to_owned(), "kind".to_owned()];
    let (write, id) = decode_feature_write(body, &allowed, true).unwrap();
    assert!(write.geometry.is_some());
    assert_eq!(write.properties.len(), 2);
    assert!(
        write
            .properties
            .iter()
            .any(|(k, v)| k == "name" && *v == AttrValue::String("a".into()))
    );
    assert!(
        write
            .properties
            .iter()
            .any(|(k, v)| k == "kind" && *v == AttrValue::Int(3))
    );
    assert!(id.is_none());
}

#[test]
fn decode_rejects_unknown_property() {
    let body = br#"{"type":"Feature","geometry":{"type":"Point","coordinates":[1,2]},
        "properties":{"ghost":1}}"#;
    let allowed = vec!["name".to_owned()];
    let err = decode_feature_write(body, &allowed, true).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::InvalidParam { name: "properties", .. }));
}

#[test]
fn decode_create_requires_geometry() {
    let body = br#"{"type":"Feature","geometry":null,"properties":{"name":"a"}}"#;
    let allowed = vec!["name".to_owned()];
    let err = decode_feature_write(body, &allowed, true).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::InvalidParam { name: "geometry", .. }));
}

#[test]
fn decode_patch_allows_missing_geometry() {
    let body = br#"{"type":"Feature","properties":{"name":"z"}}"#;
    let allowed = vec!["name".to_owned()];
    let (write, _id) = decode_feature_write(body, &allowed, false).unwrap();
    assert!(write.geometry.is_none());
    assert_eq!(write.properties.len(), 1);
}

#[test]
fn decode_rejects_non_feature() {
    let body = br#"{"type":"FeatureCollection","features":[]}"#;
    let allowed: Vec<String> = Vec::new();
    let err = decode_feature_write(body, &allowed, false).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::InvalidParam { name: "body", .. }));
}

#[test]
fn decode_captures_body_id() {
    let body = br#"{"type":"Feature","id":7,"geometry":{"type":"Point","coordinates":[0,0]},"properties":{}}"#;
    let allowed: Vec<String> = Vec::new();
    let (_write, id) = decode_feature_write(body, &allowed, true).unwrap();
    assert_eq!(id, Some(FeatureId::I64(7)));
}

#[test]
fn decode_rejects_invalid_json() {
    let body = b"not json";
    let allowed: Vec<String> = Vec::new();
    let err = decode_feature_write(body, &allowed, false).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::InvalidParam { name: "body", .. }));
}
