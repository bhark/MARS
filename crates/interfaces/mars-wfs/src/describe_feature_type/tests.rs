#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_config::Config;
use mars_types::Manifest;

use super::describe_feature_type_xsd;

fn cfg() -> Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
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
      - { kind: postgis_table, from: poi, geometry_column: geom, attributes: [name, kind] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn emits_schema_for_named_layer() {
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &["poi".to_string()]).unwrap();
    assert!(xsd.contains("xs:schema"));
    assert!(xsd.contains("name=\"poi\""));
    assert!(xsd.contains("name=\"poiType\""));
    assert!(xsd.contains("name=\"geometry\""));
    assert!(xsd.contains("name=\"name\""));
    assert!(xsd.contains("name=\"kind\""));
}

#[test]
fn empty_list_describes_all_vector_layers() {
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &[]).unwrap();
    assert!(xsd.contains("name=\"poi\""));
}

#[test]
fn unknown_type_rejects() {
    let manifest = Manifest::empty(1, "t");
    let err = describe_feature_type_xsd(&cfg(), &manifest, &["nope".to_string()]).unwrap_err();
    assert!(matches!(err, crate::WfsError::UnknownTypeName { .. }));
}
