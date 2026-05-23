#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::{ParsedGetStyle, resolve_get_style};
use crate::{OgcStylesConfig, OgcStylesError};

fn cfg_one_style_two_layers() -> mars_config::Config {
    let yaml = r##"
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
styles:
  road_red:
    type: polygon
    fill: "#ff0000"
layers:
  - name: alpha
    title: "Alpha"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    classes:
      - { name: c, style: { type: ref, name: road_red } }
  - name: bravo
    title: "Bravo"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
"##;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn ogc_cfg_open() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: true,
        exposed_styles: BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

#[test]
fn resolves_present_style_and_reverse_index() {
    let cfg = cfg_one_style_two_layers();
    let p = ParsedGetStyle {
        style_id: "road_red".into(),
        encoding: None,
    };
    let r = resolve_get_style(p, &cfg, &ogc_cfg_open()).unwrap();
    assert_eq!(r.style_id, "road_red");
    assert_eq!(r.encoding, NATIVE_STYLE_MIME);
    assert_eq!(r.used_by.len(), 1);
    assert_eq!(r.used_by[0].as_str(), "alpha");
}

#[test]
fn missing_style_returns_not_found() {
    let cfg = cfg_one_style_two_layers();
    let p = ParsedGetStyle {
        style_id: "ghost".into(),
        encoding: None,
    };
    let err = resolve_get_style(p, &cfg, &ogc_cfg_open()).unwrap_err();
    assert!(matches!(err, OgcStylesError::StyleNotFound(id) if id == "ghost"));
}

#[test]
fn denied_by_allowlist_returns_not_found() {
    // existence-leak protection: a configured-but-not-exposed style is 404,
    // not 403.
    let cfg = cfg_one_style_two_layers();
    let mut ogc = ogc_cfg_open();
    ogc.exposed_styles.insert("other".into());
    let p = ParsedGetStyle {
        style_id: "road_red".into(),
        encoding: None,
    };
    let err = resolve_get_style(p, &cfg, &ogc).unwrap_err();
    assert!(matches!(err, OgcStylesError::StyleNotFound(_)));
}

#[test]
fn unsupported_encoding_rejected() {
    let cfg = cfg_one_style_two_layers();
    let p = ParsedGetStyle {
        style_id: "road_red".into(),
        encoding: Some("application/sld+xml".into()),
    };
    let err = resolve_get_style(p, &cfg, &ogc_cfg_open()).unwrap_err();
    assert!(matches!(err, OgcStylesError::UnsupportedMediaType(_)));
}
