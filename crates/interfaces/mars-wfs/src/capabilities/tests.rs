#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_config::Config;
use mars_types::Manifest;

use crate::capabilities::capabilities_xml;

fn cfg() -> Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "An abstract", contact_email: ops@x }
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
    declared_crs: [EPSG:4326]
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: poi
    title: "Points of Interest"
    type: point
    sources:
      - { kind: postgis_table, from: poi, geometry_column: geom }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn emits_root_and_required_blocks() {
    let cfg = cfg();
    let manifest = Manifest::empty(1, "t");
    let xml = capabilities_xml(&cfg, &manifest, "https://example.com").unwrap();
    assert!(xml.contains("WFS_Capabilities"));
    assert!(xml.contains("version=\"2.0.0\""));
    assert!(xml.contains("ServiceIdentification"));
    assert!(xml.contains("ServiceProvider"));
    assert!(xml.contains("OperationsMetadata"));
    assert!(xml.contains("FeatureTypeList"));
    assert!(xml.contains("Filter_Capabilities"));
    assert!(xml.contains("Points of Interest"));
    assert!(xml.contains("EPSG:25832"));
}

#[test]
fn default_config_emits_bare_feature_type_name() {
    let cfg = cfg();
    let manifest = Manifest::empty(1, "t");
    let xml = capabilities_xml(&cfg, &manifest, "https://example.com").unwrap();
    assert!(xml.contains("<wfs:Name>poi</wfs:Name>"));
    // no xmlns:ex on the root when default_namespace is unset.
    assert!(!xml.contains("xmlns:ex"));
}

#[test]
fn configured_namespace_qualifies_feature_type_name_and_root() {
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
    default_namespace:
      prefix: ex
      uri: "http://example.com/ex"
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - { kind: postgis_table, from: poi, geometry_column: geom }
"#;
    let cfg: Config = serde_yaml_ng::from_str(yaml).unwrap();
    let manifest = Manifest::empty(1, "t");
    let xml = capabilities_xml(&cfg, &manifest, "https://example.com").unwrap();
    assert!(xml.contains(r#"xmlns:ex="http://example.com/ex""#));
    assert!(xml.contains("<wfs:Name>ex:poi</wfs:Name>"));
}

#[test]
fn skips_raster_only_layers() {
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
  - name: orto
    title: "Ortho"
    type: raster
    raster:
      source:
        collection: orto_tiles
        locator: "https://t/{z}/{x}/{y}.png"
        source_crs: EPSG:3857
        max_level: 20
        tile_size: 256
"#;
    let cfg: Config = serde_yaml_ng::from_str(yaml).unwrap();
    let manifest = Manifest::empty(1, "t");
    let xml = capabilities_xml(&cfg, &manifest, "https://example.com").unwrap();
    assert!(!xml.contains("<wfs:Name>orto</wfs:Name>"));
}
