#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use mars_config::ServiceOp;
use mars_types::{ImageFormat, LayerId};

use crate::prepare::{ParsedGetFeatureInfo, ParsedGetTile, resolve_get_feature_info};
use crate::{InfoFormat, MAX_FEATURE_COUNT, OgcTilesConfig, OgcTilesError};

fn cfg_yaml() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: "" }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:3857 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces:
  ogc_tiles:
    enabled: true
    tile_matrix_sets: [WebMercatorQuad]
    formats: ["image/png", "image/jpeg"]
tile_matrix_sets:
  WebMercatorQuad:
    crs: EPSG:3857
    top_left: [-20037508.342789244, 20037508.342789244]
    tile_size: [256, 256]
    levels:
      - { id: 0, scale_denominator: 559082264.0287178, matrix_width: 1, matrix_height: 1 }
reprojection:
  allowlist: [EPSG:3857]
layers:
  - name: roads
    title: "Roads"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
  - name: tile_only
    title: "Tile Only"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    ows:
      request_gating: { ogc_tiles_get_feature_info: false }
  - name: tile_denied
    title: "Tile Denied"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    ows:
      request_gating: { ogc_tiles_get_tile: false, ogc_tiles_get_feature_info: false }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn parsed(layer: &str, i: Option<u32>, j: Option<u32>, info_format: Option<&str>) -> ParsedGetFeatureInfo {
    ParsedGetFeatureInfo {
        tile: ParsedGetTile {
            collection: layer.into(),
            tilematrixset: "WebMercatorQuad".into(),
            tilematrix: "0".into(),
            tilecol: 0,
            tilerow: 0,
            format: Some(ImageFormat::Png),
            dimensions: BTreeMap::new(),
        },
        i,
        j,
        info_format: info_format.map(str::to_owned),
        feature_count: None,
    }
}

#[test]
fn happy_path_resolves_point_and_plan() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let r = resolve_get_feature_info(parsed("roads", Some(10), Some(20), Some("text/plain")), &cfg).unwrap();
    assert_eq!(r.i, 10);
    assert_eq!(r.j, 20);
    assert_eq!(r.info_format, InfoFormat::TextPlain);
    assert_eq!(r.feature_count, 1);
    assert_eq!(r.plan.layers, vec![LayerId::new("roads")]);
    assert_eq!(r.plan.width, 256);
    assert_eq!(r.plan.height, 256);
}

#[test]
fn info_format_defaults_to_json_when_absent() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let r = resolve_get_feature_info(parsed("roads", Some(0), Some(0), None), &cfg).unwrap();
    assert_eq!(r.info_format, InfoFormat::ApplicationJson);
}

#[test]
fn html_and_json_info_formats_negotiate() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let html = resolve_get_feature_info(parsed("roads", Some(0), Some(0), Some("text/html")), &cfg).unwrap();
    assert_eq!(html.info_format, InfoFormat::TextHtml);
    let json = resolve_get_feature_info(parsed("roads", Some(0), Some(0), Some("application/json")), &cfg).unwrap();
    assert_eq!(json.info_format, InfoFormat::ApplicationJson);
}

#[test]
fn unsupported_info_format_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("roads", Some(0), Some(0), Some("application/xml")), &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::UnsupportedMediaType(_)));
}

#[test]
fn missing_i_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("roads", None, Some(0), Some("text/plain")), &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("i")));
}

#[test]
fn missing_j_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("roads", Some(0), None, Some("text/plain")), &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("j")));
}

#[test]
fn point_out_of_tile_bounds_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("roads", Some(256), Some(0), Some("text/plain")), &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "i|j", .. }));
}

#[test]
fn feature_count_defaults_and_clamps() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let mut p = parsed("roads", Some(0), Some(0), Some("text/plain"));
    p.feature_count = Some(999_999);
    let r = resolve_get_feature_info(p, &cfg).unwrap();
    assert_eq!(r.feature_count, MAX_FEATURE_COUNT);
}

#[test]
fn feature_count_zero_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let mut p = parsed("roads", Some(0), Some(0), Some("text/plain"));
    p.feature_count = Some(0);
    let err = resolve_get_feature_info(p, &cfg).unwrap_err();
    assert!(matches!(
        err,
        OgcTilesError::InvalidParam {
            name: "featureCount",
            ..
        }
    ));
}

#[test]
fn denied_feature_info_returns_operation_not_permitted() {
    // tile serving allowed, feature-info denied: tile-side resolve succeeds,
    // then the info gate fires and pins OgcTilesGetFeatureInfo.
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("tile_only", Some(0), Some(0), Some("text/plain")), &cfg).unwrap_err();
    match err {
        OgcTilesError::OperationNotPermitted { layer, op } => {
            assert_eq!(layer, LayerId::new("tile_only"));
            assert_eq!(op, ServiceOp::OgcTilesGetFeatureInfo);
        }
        other => panic!("expected OperationNotPermitted, got {other:?}"),
    }
}

#[test]
fn denied_tile_fires_before_feature_info_gate() {
    // both denied: tile-side gate fires first because resolution runs tile-first.
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_feature_info(parsed("tile_denied", Some(0), Some(0), Some("text/plain")), &cfg).unwrap_err();
    match err {
        OgcTilesError::OperationNotPermitted { op, .. } => assert_eq!(op, ServiceOp::OgcTilesGetTile),
        other => panic!("expected OperationNotPermitted, got {other:?}"),
    }
}
