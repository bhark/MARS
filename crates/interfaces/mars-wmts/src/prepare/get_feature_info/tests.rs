#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mars_config::{TileMatrixLevel, TileMatrixSet};
use mars_types::{CrsCode, ImageFormat};

use crate::parse::{parse_get_feature_info, parse_rest_get_feature_info};
use crate::{InfoFormat, MAX_FEATURE_COUNT, WmtsConfig, WmtsError, WmtsLayerPolicy};

const TEST_PIXEL_SIZE_M: f64 = 0.000_28;

fn cfg() -> WmtsConfig {
    let mut sets = BTreeMap::new();
    sets.insert(
        "dk_25832".to_owned(),
        TileMatrixSet {
            crs: CrsCode::new("EPSG:25832"),
            top_left: [120_000.0, 6_500_000.0],
            tile_size: [256, 256],
            levels: vec![TileMatrixLevel {
                id: 0,
                scale_denominator: 1638.4 / TEST_PIXEL_SIZE_M,
                matrix_width: 1,
                matrix_height: 1,
            }],
        },
    );
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn base_query() -> String {
    "service=WMTS&version=1.0.0&request=GetFeatureInfo&layer=a&format=image/png&\
     tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0&i=10&j=20&\
     infoformat=text/plain"
        .to_owned()
}

#[test]
fn happy_path() {
    let q = base_query();
    let gfi = parse_get_feature_info(&q, &cfg()).unwrap();
    assert_eq!(gfi.i, 10);
    assert_eq!(gfi.j, 20);
    assert_eq!(gfi.info_format, InfoFormat::TextPlain);
    assert_eq!(gfi.feature_count, 1);
    assert_eq!(gfi.plan.layers.len(), 1);
    assert_eq!(gfi.plan.layers[0].as_str(), "a");
    assert_eq!(gfi.plan.width, 256);
    assert_eq!(gfi.plan.height, 256);
}

#[test]
fn html_info_format() {
    let q = base_query().replace("infoformat=text/plain", "infoformat=text/html");
    let gfi = parse_get_feature_info(&q, &cfg()).unwrap();
    assert_eq!(gfi.info_format, InfoFormat::TextHtml);
}

#[test]
fn json_info_format() {
    let q = base_query().replace("infoformat=text/plain", "infoformat=application/json");
    let gfi = parse_get_feature_info(&q, &cfg()).unwrap();
    assert_eq!(gfi.info_format, InfoFormat::ApplicationJson);
}

#[test]
fn geo_json_alias_accepted() {
    let q = base_query().replace("infoformat=text/plain", "infoformat=application/geo%2Bjson");
    let gfi = parse_get_feature_info(&q, &cfg()).unwrap();
    assert_eq!(gfi.info_format, InfoFormat::ApplicationJson);
}

#[test]
fn missing_info_format() {
    let q = base_query().replace("&infoformat=text/plain", "");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::MissingParam("infoformat")));
}

#[test]
fn unsupported_info_format() {
    let q = base_query().replace("infoformat=text/plain", "infoformat=application/xml");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::InvalidParam { name: "infoformat", .. }));
}

#[test]
fn missing_i() {
    let q = base_query().replace("&i=10", "");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::MissingParam("i")));
}

#[test]
fn missing_j() {
    let q = base_query().replace("&j=20", "");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::MissingParam("j")));
}

#[test]
fn i_out_of_range() {
    let q = base_query().replace("&i=10", "&i=256");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::InvalidParam { name: "i|j", .. }));
}

#[test]
fn j_out_of_range() {
    let q = base_query().replace("&j=20", "&j=999");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::InvalidParam { name: "i|j", .. }));
}

#[test]
fn feature_count_defaults_to_one() {
    let gfi = parse_get_feature_info(&base_query(), &cfg()).unwrap();
    assert_eq!(gfi.feature_count, 1);
}

#[test]
fn feature_count_clamps_to_max() {
    let q = format!("{}&featurecount=999999", base_query());
    let gfi = parse_get_feature_info(&q, &cfg()).unwrap();
    assert_eq!(gfi.feature_count, MAX_FEATURE_COUNT);
}

#[test]
fn feature_count_zero_rejected() {
    let q = format!("{}&featurecount=0", base_query());
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmtsError::InvalidParam {
            name: "featurecount",
            ..
        }
    ));
}

#[test]
fn missing_layer() {
    let q = base_query().replace("&layer=a", "");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::MissingParam("layer")));
}

#[test]
fn unknown_tilematrixset() {
    let q = base_query().replace("tilematrixset=dk_25832", "tilematrixset=nope");
    let err = parse_get_feature_info(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmtsError::InvalidParam {
            name: "tilematrixset",
            ..
        }
    ));
}

#[test]
fn denied_layer_returns_operation_not_permitted() {
    use mars_config::ServiceOp;
    use mars_types::LayerId;

    let mut c = cfg();
    // gfi denied but get_tile allowed: tile-side resolution succeeds, then
    // the gfi gate fires and pins OperationNotPermitted to WmtsGetFeatureInfo.
    c.layer_policies.insert(
        LayerId::new("a"),
        WmtsLayerPolicy {
            get_tile: true,
            get_capabilities: true,
            get_feature_info: false,
        },
    );
    let err = parse_get_feature_info(&base_query(), &c).unwrap_err();
    assert!(matches!(
        err,
        WmtsError::OperationNotPermitted {
            op: ServiceOp::WmtsGetFeatureInfo,
            ..
        }
    ));
}

#[test]
fn rest_matches_kvp_params() {
    // load-bearing: REST and KVP GFI must resolve to identical hit-test
    // inputs so the advertised resource URL and the KVP path never diverge.
    let kvp = parse_get_feature_info(&base_query(), &cfg()).unwrap();
    let rest =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "20", "10", "txt", &cfg()).unwrap();
    assert_eq!(kvp.i, rest.i);
    assert_eq!(kvp.j, rest.j);
    assert_eq!(kvp.info_format, rest.info_format);
    assert_eq!(kvp.feature_count, rest.feature_count);
    assert_eq!(kvp.plan.layers, rest.plan.layers);
    assert_eq!(kvp.plan.width, rest.plan.width);
    assert_eq!(kvp.plan.height, rest.plan.height);
    assert!((kvp.plan.bbox.min_x - rest.plan.bbox.min_x).abs() < 1e-9);
    assert!((kvp.plan.bbox.max_y - rest.plan.bbox.max_y).abs() < 1e-9);
}

#[test]
fn rest_ext_selects_info_format() {
    let html =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "1", "1", "html", &cfg()).unwrap();
    assert_eq!(html.info_format, InfoFormat::TextHtml);
    let json =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "1", "1", "json", &cfg()).unwrap();
    assert_eq!(json.info_format, InfoFormat::ApplicationJson);
}

#[test]
fn rest_unknown_ext_rejected() {
    let err =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "1", "1", "xml", &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::InvalidParam { name: "infoformat", .. }));
}

#[test]
fn rest_pixel_out_of_range_rejected() {
    let err =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "10", "256", "txt", &cfg()).unwrap_err();
    assert!(matches!(err, WmtsError::InvalidParam { name: "i|j", .. }));
}

#[test]
fn rest_denied_layer_returns_operation_not_permitted() {
    use mars_config::ServiceOp;
    use mars_types::LayerId;

    let mut c = cfg();
    c.layer_policies.insert(
        LayerId::new("a"),
        WmtsLayerPolicy {
            get_tile: true,
            get_capabilities: true,
            get_feature_info: false,
        },
    );
    let err =
        parse_rest_get_feature_info("a", "default", "dk_25832", "0", "0", "0", "10", "10", "txt", &c).unwrap_err();
    assert!(matches!(
        err,
        WmtsError::OperationNotPermitted {
            op: ServiceOp::WmtsGetFeatureInfo,
            ..
        }
    ));
}

#[test]
fn denied_tile_returns_operation_not_permitted_first() {
    use mars_config::ServiceOp;
    use mars_types::LayerId;

    // both denied: tile-side gate fires first because resolution runs
    // tile-first.
    let mut c = cfg();
    c.layer_policies.insert(
        LayerId::new("a"),
        WmtsLayerPolicy {
            get_tile: false,
            get_capabilities: true,
            get_feature_info: false,
        },
    );
    let err = parse_get_feature_info(&base_query(), &c).unwrap_err();
    assert!(matches!(
        err,
        WmtsError::OperationNotPermitted {
            op: ServiceOp::WmtsGetTile,
            ..
        }
    ));
}
