#![allow(clippy::unwrap_used, clippy::panic)]

use mars_config::ServiceOp;
use mars_types::{ImageFormat, LayerId};

use super::{ParsedGetTile, resolve_get_tile};
use crate::{OgcTilesConfig, OgcTilesError};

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
      - { id: 1, scale_denominator: 279541132.0143589, matrix_width: 2, matrix_height: 2 }
reprojection:
  allowlist: [EPSG:3857]
layers:
  - name: roads
    title: "Roads"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
  - name: denied
    title: "Denied"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    ows:
      request_gating: { ogc_tiles_get_tile: false }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn parsed(collection: &str, tms: &str, z: u32, col: u32, row: u32, fmt: Option<ImageFormat>) -> ParsedGetTile {
    ParsedGetTile {
        collection: collection.into(),
        tilematrixset: tms.into(),
        tilematrix: z.to_string(),
        tilecol: col,
        tilerow: row,
        format: fmt,
        dimensions: std::collections::BTreeMap::new(),
    }
}

#[test]
fn happy_path_z0_bbox_matches_tile_math() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("roads", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    let r = resolve_get_tile(p, &cfg).unwrap();
    let plan = r.plan;
    // symmetry assertion: same TMS + (z=0, col=0, row=0) -> identical Bbox
    // we'd produce by calling tile_math directly. anchors the protocol to
    // the shared math module.
    let tms = cfg.tile_matrix_sets.get("WebMercatorQuad").unwrap();
    let level = tms.levels.iter().find(|l| l.id == 0).unwrap();
    let expected =
        mars_ows_common::tile_math::tile_bbox(tms, level.scale_denominator, 0, 0, cfg.max_bbox_coord).unwrap();
    assert_eq!(plan.bbox, expected);
    assert_eq!(plan.width, 256);
    assert_eq!(plan.height, 256);
    assert_eq!(plan.format, ImageFormat::Png);
    assert_eq!(plan.layers, vec![LayerId::new("roads")]);
    // ogc api - tiles inherits the wmts spec-fixed pixel size.
    assert_eq!(plan.scale_pixel_size_m, mars_render_plan::OGC_STANDARDIZED_PIXEL_SIZE_M);
}

#[test]
fn missing_format_with_no_default_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("roads", "WebMercatorQuad", 0, 0, 0, None);
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("f")));
}

#[test]
fn missing_format_uses_default_when_configured() {
    let mut cfg = OgcTilesConfig::from_config(&cfg_yaml());
    cfg.default_format = Some(ImageFormat::Png);
    let p = parsed("roads", "WebMercatorQuad", 0, 0, 0, None);
    let r = resolve_get_tile(p, &cfg).unwrap();
    assert_eq!(r.plan.format, ImageFormat::Png);
}

#[test]
fn unknown_tms_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("roads", "ghost", 0, 0, 0, Some(ImageFormat::Png));
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::TileMatrixSetNotFound(s) if s == "ghost"));
}

#[test]
fn unknown_level_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("roads", "WebMercatorQuad", 99, 0, 0, Some(ImageFormat::Png));
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileMatrix", .. }));
}

#[test]
fn non_integer_level_rejected() {
    let mut p = parsed("roads", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    p.tilematrix = "z".into();
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileMatrix", .. }));
}

#[test]
fn denied_layer_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("denied", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    match err {
        OgcTilesError::OperationNotPermitted { layer, op } => {
            assert_eq!(layer, LayerId::new("denied"));
            assert_eq!(op, ServiceOp::OgcTilesGetTile);
        }
        _ => panic!("expected OperationNotPermitted"),
    }
}

#[test]
fn unsupported_format_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("roads", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Webp));
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::UnsupportedMediaType(_)));
}

#[test]
fn empty_collection_rejected() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let mut p = parsed("roads", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    p.collection.clear();
    let err = resolve_get_tile(p, &cfg).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("collectionId")));
}

#[test]
fn unknown_layer_default_allows() {
    // unknown layers default-allow at the gating layer; downstream
    // existence checks own the "not found" error path.
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let p = parsed("ghost", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    let r = resolve_get_tile(p, &cfg).unwrap();
    assert_eq!(r.plan.layers, vec![LayerId::new("ghost")]);
}

#[test]
fn config_permits_reflects_gating() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    assert!(cfg.permits(&LayerId::new("roads"), ServiceOp::OgcTilesGetTile));
    assert!(!cfg.permits(&LayerId::new("denied"), ServiceOp::OgcTilesGetTile));
    // unknown layers return true
    assert!(cfg.permits(&LayerId::new("ghost"), ServiceOp::OgcTilesGetTile));
}

#[test]
fn config_from_config_inherits_tms_allowlist() {
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    assert_eq!(cfg.tile_matrix_sets.len(), 1);
    assert!(cfg.tile_matrix_sets.contains_key("WebMercatorQuad"));
}

#[test]
fn config_defaults_for_missing_block() {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: "" }
sources: [{ id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:3857 }]
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
reprojection:
  allowlist: [EPSG:3857]
layers: []
"#;
    let raw: mars_config::Config = serde_yaml_ng::from_str(yaml).unwrap();
    let cfg = OgcTilesConfig::from_config(&raw);
    assert!(!cfg.enabled);
    assert_eq!(cfg.tile_cache_max_age_seconds, 3600);
    assert_eq!(cfg.metadata_cache_max_age_seconds, 300);
    assert!(cfg.formats.contains(&ImageFormat::Png));
}

#[test]
fn dimensions_flow_into_render_plan() {
    use mars_types::{DimensionName, DimensionValue};
    let cfg = OgcTilesConfig::from_config(&cfg_yaml());
    let mut p = parsed("roads", "WebMercatorQuad", 0, 0, 0, Some(ImageFormat::Png));
    p.dimensions
        .insert(DimensionName::Time, DimensionValue::Instant(1_735_689_600_000));
    p.dimensions
        .insert(DimensionName::Elevation, DimensionValue::number(100.0).unwrap());
    let r = resolve_get_tile(p, &cfg).unwrap();
    assert_eq!(r.plan.overrides.dimensions.len(), 2);
    assert!(matches!(
        r.plan.overrides.dimensions.get(&DimensionName::Time),
        Some(DimensionValue::Instant(_))
    ));
    assert!(matches!(
        r.plan.overrides.dimensions.get(&DimensionName::Elevation),
        Some(DimensionValue::Number(_))
    ));
}
