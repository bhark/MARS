#![allow(clippy::unwrap_used, clippy::panic)]

use mars_types::{CrsCode, ImageFormat};

use super::super::parse_request;
use super::*;
use crate::ExceptionsFormat;

fn cfg() -> WmsConfig {
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:4326")],
        formats: vec![ImageFormat::Png],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: std::collections::BTreeMap::new(),
        layer_styles: std::collections::BTreeMap::new(),
        layer_kinds: std::collections::BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

#[test]
fn happy_path() {
    let q = "service=WMS&version=1.3.0&request=GetMap&layers=a,b&styles=&\
                 crs=EPSG:25832&bbox=100,200,300,400&width=256&height=128&format=image/png";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.layers.len(), 2);
    assert_eq!(plan.width, 256);
    assert_eq!(plan.height, 128);
    assert_eq!(plan.bbox.min_x, 100.0);
    assert_eq!(plan.bbox.max_y, 400.0);
    assert_eq!(plan.crs.as_str(), "EPSG:25832");
    assert_eq!(plan.format, ImageFormat::Png);
    assert!((plan.scale_pixel_size_m - 0.0254 / 96.0).abs() < 1e-12);
}

#[test]
fn dpi_override_per_request() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&dpi=72";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert!((plan.scale_pixel_size_m - 0.0254 / 72.0).abs() < 1e-12);
}

#[test]
fn map_resolution_alias_accepted() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&map_resolution=120";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert!((plan.scale_pixel_size_m - 0.0254 / 120.0).abs() < 1e-12);
}

#[test]
fn dpi_invalid_rejected() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&dpi=-5";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "dpi", .. }));
}

#[test]
fn missing_param() {
    let q = "request=GetMap&version=1.3.0";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::MissingParam("layers")));
}

#[test]
fn bad_bbox() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=oops&width=1&height=1&format=image/png";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "bbox", .. }));
}

// (version_str, crs_key) — drives all parametric bodies below so the
// 1.1.1 surface gets the same coverage the 1.3.0 surface already had.
const VERSION_AXIS: &[(&str, &str)] = &[("1.3.0", "crs"), ("1.1.1", "srs")];

fn parsed_exceptions(q: &str) -> ExceptionsFormat {
    let (_, req) = parse_request(q, &cfg()).unwrap();
    match req {
        crate::WmsRequest::GetMap(r) => r.exceptions,
        _ => panic!("expected GetMap"),
    }
}

#[test]
fn bbox_axis_geographic_4326_per_version() {
    // EPSG:4326 declares north/east. 1.3.0 honours the declaration and
    // swaps the wire bbox to (min_x=20, min_y=10); 1.1.1 ignores it and
    // keeps the wire shape east/north.
    for (version, crs_key) in VERSION_AXIS {
        let q = format!(
            "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:4326&\
                 bbox=10,20,11,22&width=1&height=1&format=image/png"
        );
        let plan = parse_get_map(&q, &cfg()).unwrap();
        let (min_x, min_y, max_x, max_y) = if *version == "1.3.0" {
            (20.0, 10.0, 22.0, 11.0)
        } else {
            (10.0, 20.0, 11.0, 22.0)
        };
        assert_eq!(plan.bbox.min_x, min_x, "min_x for {version}");
        assert_eq!(plan.bbox.min_y, min_y, "min_y for {version}");
        assert_eq!(plan.bbox.max_x, max_x, "max_x for {version}");
        assert_eq!(plan.bbox.max_y, max_y, "max_y for {version}");
    }
}

#[test]
fn exceptions_default_is_xml_for_both_versions() {
    for (version, crs_key) in VERSION_AXIS {
        let q = format!(
            "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png"
        );
        assert_eq!(parsed_exceptions(&q), ExceptionsFormat::Xml, "{version}");
    }
}

#[test]
fn exceptions_blank_accepted_for_both_versions() {
    for (version, crs_key) in VERSION_AXIS {
        for kw in ["BLANK", "blank", "application/vnd.ogc.se_blank"] {
            let q = format!(
                "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:25832&\
                     bbox=0,0,1,1&width=1&height=1&format=image/png&exceptions={kw}"
            );
            assert_eq!(parsed_exceptions(&q), ExceptionsFormat::Blank, "{version}/{kw}");
        }
    }
}

#[test]
fn exceptions_xml_keyword_accepted_for_both_versions() {
    for (version, crs_key) in VERSION_AXIS {
        for kw in ["XML", "xml", "application/vnd.ogc.se_xml"] {
            let q = format!(
                "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:25832&\
                     bbox=0,0,1,1&width=1&height=1&format=image/png&exceptions={kw}"
            );
            assert_eq!(parsed_exceptions(&q), ExceptionsFormat::Xml, "{version}/{kw}");
        }
    }
}

#[test]
fn exceptions_inimage_accepted_for_both_versions() {
    for (version, crs_key) in VERSION_AXIS {
        for kw in ["INIMAGE", "inimage", "application/vnd.ogc.se_inimage"] {
            let q = format!(
                "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:25832&\
                     bbox=0,0,1,1&width=1&height=1&format=image/png&exceptions={kw}"
            );
            assert_eq!(parsed_exceptions(&q), ExceptionsFormat::Inimage, "{version}/{kw}");
        }
    }
}

#[test]
fn exceptions_unknown_rejected_for_both_versions() {
    for (version, crs_key) in VERSION_AXIS {
        let q = format!(
            "request=GetMap&version={version}&layers=a&{crs_key}=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&exceptions=GARBAGE"
        );
        let err = parse_request(&q, &cfg()).unwrap_err();
        assert!(
            matches!(err, WmsError::InvalidParam { name: "exceptions", .. }),
            "{version}: {err:?}"
        );
    }
}

#[test]
fn crs_key_fallback_is_permissive_both_directions() {
    // parse_crs (line 63-69) intentionally falls back to the other key
    // so mildly malformed clients still resolve. lock that in: 1.3.0 with
    // only srs= and 1.1.1 with only crs= both succeed.
    for (version, only_key) in [("1.3.0", "srs"), ("1.1.1", "crs")] {
        let q = format!(
            "request=GetMap&version={version}&layers=a&{only_key}=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png"
        );
        let plan = parse_get_map(&q, &cfg()).unwrap();
        assert_eq!(plan.crs.as_str(), "EPSG:25832", "{version}/{only_key}");
    }
}

#[test]
fn width_too_large() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=9000&height=1&format=image/png";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmsError::InvalidParam {
            name: "width|height",
            ..
        }
    ));
}

#[test]
fn too_many_layers() {
    let q = format!(
        "request=GetMap&version=1.3.0&layers={}&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png",
        (0..101).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
    );
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "layers", .. }));
}

#[test]
fn empty_layer_name_filtered_out() {
    let q = "request=GetMap&version=1.3.0&layers=a,,b&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.layers.len(), 2);
}

#[test]
fn unsupported_format_rejected() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/tiff";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "format", .. }));
}

#[test]
fn width_at_u32_max_parseable() {
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
             bbox=0,0,1,1&width={}&height=1&format=image/png",
        u32::MAX
    );
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmsError::InvalidParam {
            name: "width|height",
            ..
        }
    ));
}

#[test]
fn crs_not_in_allowlist_rejected() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:3857&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "crs", .. }));
}

#[test]
fn webp_accepted_when_configured() {
    let mut c = cfg();
    c.formats = vec![ImageFormat::Png, ImageFormat::Webp];
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/webp";
    let plan = parse_get_map(q, &c).unwrap();
    assert_eq!(plan.format, ImageFormat::Webp);
}

#[test]
fn png8_accepted_when_configured_via_mode_param_and_legacy_alias() {
    let mut c = cfg();
    c.formats = vec![ImageFormat::Png, ImageFormat::Png8];
    // wire format may use either mime: canonical with param, or legacy short
    for raw in ["image/png;%20mode=8bit", "image/png8"] {
        let q = format!(
            "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format={raw}"
        );
        let plan = parse_get_map(&q, &c).unwrap();
        assert_eq!(plan.format, ImageFormat::Png8, "form {raw} should map to Png8");
    }
}

#[test]
fn wms_111_accepts_srs_parameter() {
    // 1.1.1 uses SRS= where 1.3.0 uses CRS=. Same axis order rule but the
    // key differs on the wire.
    let q = "request=GetMap&version=1.1.1&layers=a&srs=EPSG:25832&\
                 bbox=100,200,300,400&width=256&height=128&format=image/png";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.crs.as_str(), "EPSG:25832");
    assert_eq!(plan.bbox.min_x, 100.0);
    assert_eq!(plan.bbox.max_y, 400.0);
}

#[test]
fn wms_111_accepts_crs84_with_east_north_axis() {
    // CRS:84 is lon/lat; same wire shape under both 1.1.1 and 1.3.0.
    let q = "request=GetMap&version=1.1.1&layers=a&srs=CRS:84&\
                 bbox=10,20,11,22&width=1&height=1&format=image/png";
    let mut c = cfg();
    c.allowlist_crs.push(CrsCode::new("CRS:84"));
    let plan = parse_get_map(q, &c).unwrap();
    assert_eq!(plan.bbox.min_x, 10.0);
    assert_eq!(plan.bbox.min_y, 20.0);
}

fn base_query() -> String {
    "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
         bbox=0,0,1,1&width=1&height=1&format=image/png"
        .into()
}

#[test]
fn default_background_is_opaque_white() {
    let plan = parse_get_map(&base_query(), &cfg()).unwrap();
    let bg = plan.overrides.background.unwrap();
    assert_eq!((bg.r, bg.g, bg.b, bg.a), (0xff, 0xff, 0xff, 0xff));
}

#[test]
fn bgcolor_lowercase_and_uppercase_prefix_accepted() {
    for raw in ["0xCC8844", "0xCcF844", "0Xcc8844"] {
        let q = format!("{}&bgcolor={raw}", base_query());
        let plan = parse_get_map(&q, &cfg()).unwrap();
        let bg = plan.overrides.background.unwrap();
        assert_eq!(bg.a, 0xff, "{raw}");
    }
}

#[test]
fn bgcolor_exact_components_parsed() {
    let q = format!("{}&bgcolor=0xCC8844", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    let bg = plan.overrides.background.unwrap();
    assert_eq!((bg.r, bg.g, bg.b, bg.a), (0xcc, 0x88, 0x44, 0xff));
}

#[test]
fn bgcolor_invalid_hex_rejected() {
    for raw in ["abc", "#cc8844", "0xZZ8844", "0xCC88"] {
        let q = format!("{}&bgcolor={raw}", base_query());
        let err = parse_get_map(&q, &cfg()).unwrap_err();
        assert!(
            matches!(err, WmsError::InvalidParam { name: "bgcolor", .. }),
            "{raw} -> {err:?}"
        );
    }
}

#[test]
fn transparent_accepted_case_insensitive() {
    // true forms drop the default white when no bgcolor; false forms keep it.
    for (raw, expect_some) in [("TRUE", false), ("true", false), ("False", true), ("FALSE", true)] {
        let q = format!("{}&transparent={raw}", base_query());
        let plan = parse_get_map(&q, &cfg()).unwrap();
        assert_eq!(plan.overrides.background.is_some(), expect_some, "{raw}");
    }
}

#[test]
fn transparent_invalid_rejected() {
    let q = format!("{}&transparent=yes", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmsError::InvalidParam {
            name: "transparent",
            ..
        }
    ));
}

#[test]
fn bgcolor_wins_over_transparent() {
    let q = format!("{}&transparent=TRUE&bgcolor=0xff0000", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    let bg = plan.overrides.background.unwrap();
    assert_eq!((bg.r, bg.g, bg.b), (0xff, 0x00, 0x00));
}

#[test]
fn transparent_without_bgcolor_yields_none() {
    let q = format!("{}&transparent=TRUE", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert!(plan.overrides.background.is_none());
}

#[test]
fn filter_absent_yields_none() {
    let plan = parse_get_map(&base_query(), &cfg()).unwrap();
    assert!(plan.overrides.filter.is_none());
}

#[test]
fn filter_simple_eq_parses() {
    let q = format!("{}&filter=x%20%3D%205", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    let expr = plan.overrides.filter.unwrap();
    // round-trip via Display: lock the parsed shape without leaking ast.
    assert_eq!(format!("{expr}"), "x = 5");
}

#[test]
fn filter_logical_combination_parses() {
    // x = 5 AND name LIKE 'foo%'
    let q = format!("{}&filter=x%20%3D%205%20AND%20name%20LIKE%20%27foo%25%27", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    let expr = plan.overrides.filter.unwrap();
    assert_eq!(format!("{expr}"), "x = 5 AND name LIKE 'foo%'");
}

#[test]
fn cql_filter_alias_accepted() {
    let q = format!("{}&cql_filter=x%20%3D%201", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    let expr = plan.overrides.filter.unwrap();
    assert_eq!(format!("{expr}"), "x = 1");
}

#[test]
fn filter_wins_over_cql_filter_when_both_present() {
    // when both keys are supplied, the version-correct FILTER= wins so the
    // mapping is unambiguous for WMS-aware clients.
    let q = format!("{}&filter=x%20%3D%201&cql_filter=x%20%3D%202", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert_eq!(format!("{}", plan.overrides.filter.unwrap()), "x = 1");
}

#[test]
fn filter_invalid_syntax_rejected() {
    // unbalanced paren -> typed InvalidParam carrying the underlying reason.
    let q = format!("{}&filter=%28x%20%3D%205", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "filter", .. }));
}

#[test]
fn filter_empty_yields_none() {
    let q = format!("{}&filter=", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert!(plan.overrides.filter.is_none());
}

#[test]
fn buffer_default_zero() {
    let plan = parse_get_map(&base_query(), &cfg()).unwrap();
    assert_eq!(plan.overrides.buffer_px, 0);
    assert_eq!(plan.width, 1);
    assert_eq!(plan.height, 1);
}

#[test]
fn buffer_inflates_render_dims_and_bbox() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,256,256&width=256&height=256&format=image/png&buffer=64";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.overrides.buffer_px, 64);
    // inflated render canvas: requested + 2*buffer on each axis.
    assert_eq!(plan.width, 256 + 128);
    assert_eq!(plan.height, 256 + 128);
    // 1 crs-unit per output pixel; inflated bbox stretches 64 units per side.
    assert!((plan.bbox.min_x - -64.0).abs() < 1e-9);
    assert!((plan.bbox.max_x - 320.0).abs() < 1e-9);
    assert!((plan.bbox.min_y - -64.0).abs() < 1e-9);
    assert!((plan.bbox.max_y - 320.0).abs() < 1e-9);
}

#[test]
fn buffer_invalid_negative_rejected() {
    let q = format!("{}&buffer=-1", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "buffer", .. }));
}

#[test]
fn buffer_invalid_non_numeric_rejected() {
    let q = format!("{}&buffer=foo", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "buffer", .. }));
}

#[test]
fn buffer_inflated_exceeds_max_dimension_rejected() {
    // 8000 + 2*200 = 8400 > 8192 max_image_dimension.
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,8000,8000&width=8000&height=8000&format=image/png&buffer=200";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "buffer", .. }));
}

fn cfg_with_styles(layer: &str, classes: &[&str]) -> WmsConfig {
    let mut c = cfg();
    c.layer_styles.insert(
        mars_types::LayerId::new(layer),
        classes.iter().map(|s| (*s).to_owned()).collect(),
    );
    c
}

#[test]
fn styles_absent_yields_all_none() {
    let q = "request=GetMap&version=1.3.0&layers=a,b,c&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png";
    let mut c = cfg();
    c.allowlist_crs = vec![CrsCode::new("EPSG:25832")];
    let plan = parse_get_map(q, &c).unwrap();
    assert_eq!(plan.overrides.styles, vec![None, None, None]);
}

#[test]
fn styles_empty_value_yields_all_none() {
    // STYLES= (no value) is the all-defaults shorthand per spec.
    let q = "request=GetMap&version=1.3.0&layers=a,b,c&styles=&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.overrides.styles, vec![None, None, None]);
}

#[test]
fn styles_mixed_empties_split_per_layer() {
    let q = "request=GetMap&version=1.3.0&layers=a,b,c&styles=,b_style,&\
                 crs=EPSG:25832&bbox=0,0,1,1&width=1&height=1&format=image/png";
    let c = cfg_with_styles("b", &["b_style"]);
    let plan = parse_get_map(q, &c).unwrap();
    assert_eq!(plan.overrides.styles, vec![None, Some("b_style".to_owned()), None]);
}

#[test]
fn styles_unknown_name_rejected() {
    let q = "request=GetMap&version=1.3.0&layers=a&styles=ghost&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png";
    let c = cfg_with_styles("a", &["only_one"]);
    let err = parse_get_map(q, &c).unwrap_err();
    match err {
        WmsError::StyleNotDefined { layer, style } => {
            assert_eq!(layer.as_str(), "a");
            assert_eq!(style, "ghost");
        }
        other => panic!("expected StyleNotDefined, got {other:?}"),
    }
}

#[test]
fn styles_length_must_match_layers() {
    let q = "request=GetMap&version=1.3.0&layers=a,b&styles=foo&\
                 crs=EPSG:25832&bbox=0,0,1,1&width=1&height=1&format=image/png";
    let c = cfg_with_styles("a", &["foo"]);
    let err = parse_get_map(q, &c).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "styles", .. }));
}

#[test]
fn dimensions_absent_yields_empty_map() {
    let plan = parse_get_map(&base_query(), &cfg()).unwrap();
    assert!(plan.overrides.dimensions.is_empty());
}

#[test]
fn dimension_time_iso8601_parsed_to_instant() {
    let q = format!("{}&time=2026-05-23T14:00:00Z", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert_eq!(plan.overrides.dimensions.len(), 1);
    assert_eq!(
        plan.overrides.dimensions.get(&mars_types::DimensionName::Time),
        Some(&mars_types::DimensionValue::Instant(1_779_544_800_000))
    );
}

#[test]
fn dimension_time_invalid_rejected_as_typed_error() {
    let q = format!("{}&time=foo", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    match err {
        WmsError::InvalidDimensionValue { name, value, .. } => {
            assert_eq!(name, "TIME");
            assert_eq!(value, "foo");
        }
        other => panic!("expected InvalidDimensionValue, got {other:?}"),
    }
}

#[test]
fn dimension_elevation_number_parsed() {
    let q = format!("{}&elevation=100", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert_eq!(
        plan.overrides.dimensions.get(&mars_types::DimensionName::Elevation),
        Some(&mars_types::DimensionValue::number(100.0).unwrap())
    );
}

#[test]
fn dimension_elevation_nan_rejected() {
    let q = format!("{}&elevation=nan", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmsError::InvalidDimensionValue { ref name, .. } if name == "ELEVATION"
    ));
}

#[test]
fn dimension_elevation_non_numeric_rejected() {
    let q = format!("{}&elevation=high", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        WmsError::InvalidDimensionValue { ref name, .. } if name == "ELEVATION"
    ));
}

#[test]
fn dimension_custom_dim_underscore_text() {
    let q = format!("{}&dim_band=red", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert_eq!(
        plan.overrides
            .dimensions
            .get(&mars_types::DimensionName::Custom("band".into())),
        Some(&mars_types::DimensionValue::Text("red".into()))
    );
}

#[test]
fn dimension_mixed_case_keys_normalised() {
    // KVPs lowercase before reaching parse, so Time= and dim_BAND= both
    // resolve via the same lowercased key surface.
    let q = format!("{}&Time=2026-05-23T14:00:00Z&dim_BAND=blue", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert_eq!(plan.overrides.dimensions.len(), 2);
    assert!(plan.overrides.dimensions.contains_key(&mars_types::DimensionName::Time));
    assert!(
        plan.overrides
            .dimensions
            .contains_key(&mars_types::DimensionName::Custom("band".into()))
    );
}

#[test]
fn dimension_empty_value_skipped() {
    let q = format!("{}&time=", base_query());
    let plan = parse_get_map(&q, &cfg()).unwrap();
    assert!(plan.overrides.dimensions.is_empty());
}

#[test]
fn dimension_dim_with_empty_suffix_rejected() {
    let q = format!("{}&dim_=x", base_query());
    let err = parse_get_map(&q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidDimensionValue { .. }));
}

// the SLD wire surface accepts a tiny envelope: NamedLayer references with
// NamedStyle / UserStyle/Name only. inline UserStyle bodies are rejected
// because the runtime's class-membership sidecars are baked at compile time.

fn sld_body_named_style(layer: &str, style: &str) -> String {
    format!(
        "<StyledLayerDescriptor version='1.1.0'>\
            <NamedLayer><Name>{layer}</Name>\
                <NamedStyle><Name>{style}</Name></NamedStyle>\
            </NamedLayer>\
         </StyledLayerDescriptor>"
    )
}

#[test]
fn sld_body_named_style_resolves_to_styles_override() {
    let body = sld_body_named_style("a", "a_alt");
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body={}",
        urlencoded(&body),
    );
    let c = cfg_with_styles("a", &["a_alt"]);
    let plan = parse_get_map(&q, &c).unwrap();
    assert_eq!(plan.overrides.styles, vec![Some("a_alt".to_owned())]);
}

#[test]
fn sld_body_takes_precedence_over_styles_kvp() {
    // STYLES= names a different valid class; SLD wins per OGC SLD profile.
    let body = sld_body_named_style("a", "from_sld");
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&styles=from_kvp&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body={}",
        urlencoded(&body),
    );
    let c = cfg_with_styles("a", &["from_sld", "from_kvp"]);
    let plan = parse_get_map(&q, &c).unwrap();
    assert_eq!(plan.overrides.styles, vec![Some("from_sld".to_owned())]);
}

#[test]
fn sld_body_user_style_with_inline_body_rejected() {
    // UserStyle with a FeatureTypeStyle child = inline rules; cannot be
    // honoured without recompiling page-membership sidecars.
    let body = "<StyledLayerDescriptor version='1.1.0'>\
            <NamedLayer><Name>a</Name>\
                <UserStyle><Name>inline</Name>\
                    <FeatureTypeStyle><Rule><PolygonSymbolizer/></Rule></FeatureTypeStyle>\
                </UserStyle>\
            </NamedLayer>\
         </StyledLayerDescriptor>";
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body={}",
        urlencoded(body),
    );
    let c = cfg_with_styles("a", &["inline"]);
    let err = parse_get_map(&q, &c).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "sld_body", .. }));
}

#[test]
fn sld_body_unknown_style_yields_style_not_defined() {
    let body = sld_body_named_style("a", "ghost");
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body={}",
        urlencoded(&body),
    );
    let c = cfg_with_styles("a", &["only_one"]);
    let err = parse_get_map(&q, &c).unwrap_err();
    match err {
        WmsError::StyleNotDefined { layer, style } => {
            assert_eq!(layer.as_str(), "a");
            assert_eq!(style, "ghost");
        }
        other => panic!("expected StyleNotDefined, got {other:?}"),
    }
}

#[test]
fn sld_body_layer_not_in_layers_rejected() {
    let body = sld_body_named_style("ghost_layer", "x");
    let q = format!(
        "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
             bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body={}",
        urlencoded(&body),
    );
    let c = cfg_with_styles("a", &["x"]);
    let err = parse_get_map(&q, &c).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "sld_body", .. }));
}

#[test]
fn sld_body_malformed_xml_rejected() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body=not-xml<<<";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "sld_body", .. }));
}

#[test]
fn sld_body_empty_value_ignored() {
    // empty SLD_BODY collapses to None; STYLES= semantics apply.
    let q = "request=GetMap&version=1.3.0&layers=a&styles=&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&sld_body=";
    let plan = parse_get_map(q, &cfg()).unwrap();
    assert_eq!(plan.overrides.styles, vec![None]);
}

#[test]
fn sld_url_param_reports_not_implemented() {
    let q = "request=GetMap&version=1.3.0&layers=a&crs=EPSG:25832&\
                 bbox=0,0,1,1&width=1&height=1&format=image/png&sld=https://example.test/s.xml";
    let err = parse_get_map(q, &cfg()).unwrap_err();
    assert!(matches!(err, WmsError::NotImplemented { .. }));
}

// minimal percent-encoder for our test payloads; only the characters that
// would otherwise break the KVP split are encoded.
fn urlencoded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'&' => out.push_str("%26"),
            b'=' => out.push_str("%3D"),
            b'+' => out.push_str("%2B"),
            b'%' => out.push_str("%25"),
            b'#' => out.push_str("%23"),
            b' ' => out.push_str("%20"),
            _ => out.push(b as char),
        }
    }
    out
}
