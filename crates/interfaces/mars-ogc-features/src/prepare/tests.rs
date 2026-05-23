#![allow(clippy::unwrap_used)]

use mars_config::OgcFeaturesConfig;
use mars_features::AttrProjection;

use crate::parse::{FeaturesOutputFormat, parse_items_path, parse_items_query};
use crate::prepare::{resolve_item, resolve_items};
use crate::{OgcFeaturesError, parse::parse_item_path};

fn cfg_vector() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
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

fn cfg_with_denied_items() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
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
  - name: secret
    type: line
    sources:
      - { kind: postgis_table, from: secret, geometry_column: g, attributes: [code] }
    ows:
      request_gating: { ogc_features_get_items: false }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn cfg_raster_only() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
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
  - name: ortho
    type: raster
    raster:
      source:
        collection: ortho_tiles
        locator: "https://x/{z}/{x}/{y}.png"
        source_crs: EPSG:3857
        max_level: 20
        tile_size: 256
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn resolve_items_happy_path() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("roads").unwrap();
    let query = parse_items_query("limit=20&offset=0").unwrap();
    let r = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap();
    assert_eq!(r.layer.as_str(), "roads");
    assert_eq!(r.query.limit, 20);
    assert!(matches!(r.format, FeaturesOutputFormat::GeoJson));
    let rels: Vec<&str> = r.links.iter().map(|l| l.rel.as_str()).collect();
    assert!(rels.contains(&"self"));
    assert!(rels.contains(&"collection"));
    assert!(rels.contains(&"next"));
}

#[test]
fn resolve_items_caps_limit_against_max() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig {
        max_features: 100,
        ..Default::default()
    };
    let path = parse_items_path("roads").unwrap();
    let query = parse_items_query("limit=999999").unwrap();
    let r = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap();
    assert_eq!(r.query.limit, 100);
}

#[test]
fn resolve_items_rejects_raster_only_layer() {
    let cfg = cfg_raster_only();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("ortho").unwrap();
    let query = parse_items_query("").unwrap();
    let err = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap_err();
    assert!(matches!(err, OgcFeaturesError::RasterOnlyCollection { .. }));
}

#[test]
fn resolve_items_rejects_unknown_collection() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("nope").unwrap();
    let query = parse_items_query("").unwrap();
    let err = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap_err();
    assert!(matches!(err, OgcFeaturesError::CollectionNotFound(_)));
}

#[test]
fn resolve_items_rejects_when_gated() {
    let cfg = cfg_with_denied_items();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("secret").unwrap();
    let query = parse_items_query("").unwrap();
    let err = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap_err();
    assert!(matches!(err, OgcFeaturesError::OperationNotPermitted { .. }));
}

#[test]
fn resolve_items_propagates_property_subset() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("roads").unwrap();
    let query = parse_items_query("properties=name").unwrap();
    let r = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap();
    assert!(matches!(r.query.attributes, AttrProjection::Subset(ref v) if v == &vec!["name".to_string()]));
}

#[test]
fn resolve_items_paging_links_include_prev_when_offset_nonzero() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_items_path("roads").unwrap();
    let query = parse_items_query("limit=10&offset=20").unwrap();
    let r = resolve_items(&path, query, &cfg, &ogc, "https://x/ogc/features").unwrap();
    let rels: Vec<&str> = r.links.iter().map(|l| l.rel.as_str()).collect();
    assert!(rels.contains(&"prev"));
}

#[test]
fn resolve_item_happy_path() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig::default();
    let path = parse_item_path("roads", "42").unwrap();
    let r = resolve_item(&path, None, &cfg, &ogc).unwrap();
    assert_eq!(r.feature_id, "42");
    assert_eq!(r.layer.as_str(), "roads");
}

#[test]
fn resolve_item_rejects_html_when_html_disabled() {
    let cfg = cfg_vector();
    let ogc = OgcFeaturesConfig {
        html: false,
        ..Default::default()
    };
    let path = parse_item_path("roads", "1").unwrap();
    let err = resolve_item(&path, Some(FeaturesOutputFormat::Html), &cfg, &ogc).unwrap_err();
    assert!(matches!(err, OgcFeaturesError::UnsupportedMediaType(_)));
}
