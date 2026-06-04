#![allow(clippy::unwrap_used, clippy::panic)]

use mars_types::{CrsCode, ImageFormat, LayerId};

use super::super::{ParsedGetMap, viewport::ParsedViewport};
use super::*;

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

fn happy_viewport() -> ParsedViewport {
    ParsedViewport {
        layers: Some(vec![LayerId::new("a")]),
        crs: Some("EPSG:25832".into()),
        bbox: Some("0,0,1,1".into()),
        width: Some(1),
        height: Some(1),
        format: Some("image/png".into()),
        ..Default::default()
    }
}

fn cfg_with_styles(styles: &[(&str, &[&str])]) -> WmsConfig {
    let mut c = cfg();
    for (layer, classes) in styles {
        c.layer_styles
            .insert(LayerId::new(*layer), classes.iter().map(|s| (*s).to_owned()).collect());
    }
    c
}

fn viewport_layers(layers: &[&str]) -> ParsedViewport {
    ParsedViewport {
        layers: Some(layers.iter().map(|l| LayerId::new(*l)).collect()),
        crs: Some("EPSG:25832".into()),
        bbox: Some("0,0,1,1".into()),
        width: Some(1),
        height: Some(1),
        format: Some("image/png".into()),
        ..Default::default()
    }
}

#[test]
fn styles_applied_positionally_to_layers() {
    let mut vp = viewport_layers(&["a", "b"]);
    vp.styles = Some(vec![Some("foo".into()), Some("bar".into())]);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let cfg = cfg_with_styles(&[("a", &["foo"]), ("b", &["bar"])]);
    let r = resolve_get_map(parsed, &cfg, WmsVersion::V130).unwrap();
    assert_eq!(r.plan.overrides.styles, vec![Some("foo".into()), Some("bar".into())]);
}

#[test]
fn empty_style_token_means_layer_default() {
    let mut vp = viewport_layers(&["a", "b"]);
    vp.styles = Some(vec![None, Some("bar".into())]);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let cfg = cfg_with_styles(&[("a", &["foo"]), ("b", &["bar"])]);
    let r = resolve_get_map(parsed, &cfg, WmsVersion::V130).unwrap();
    assert_eq!(r.plan.overrides.styles, vec![None, Some("bar".into())]);
}

#[test]
fn styles_length_mismatch_rejected() {
    let mut vp = viewport_layers(&["a", "b"]);
    vp.styles = Some(vec![Some("foo".into())]);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let cfg = cfg_with_styles(&[("a", &["foo"]), ("b", &["bar"])]);
    let err = resolve_get_map(parsed, &cfg, WmsVersion::V130).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "styles", .. }));
}

#[test]
fn unknown_style_yields_style_not_defined() {
    let mut vp = viewport_layers(&["a"]);
    vp.styles = Some(vec![Some("ghost".into())]);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let cfg = cfg_with_styles(&[("a", &["only_one"])]);
    let err = resolve_get_map(parsed, &cfg, WmsVersion::V130).unwrap_err();
    match err {
        WmsError::StyleNotDefined { layer, style } => {
            assert_eq!(layer.as_str(), "a");
            assert_eq!(style, "ghost");
        }
        other => panic!("expected StyleNotDefined, got {other:?}"),
    }
}

#[test]
fn sld_body_ref_composes_positionally_over_styles() {
    use crate::parse::sld::SldStyleRef;
    let mut vp = viewport_layers(&["a", "b"]);
    // sld wins over STYLES per ogc sld profile; positional by layer name.
    vp.styles = Some(vec![Some("foo".into()), Some("bar".into())]);
    vp.sld = Some(vec![SldStyleRef {
        layer: Some("b".into()),
        style: Some("bar_alt".into()),
        has_inline_body: false,
    }]);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let cfg = cfg_with_styles(&[("a", &["foo"]), ("b", &["bar", "bar_alt"])]);
    let r = resolve_get_map(parsed, &cfg, WmsVersion::V130).unwrap();
    assert_eq!(r.plan.overrides.styles, vec![None, Some("bar_alt".into())]);
}

#[test]
fn exceptions_absent_defaults_to_xml() {
    let parsed = ParsedGetMap {
        viewport: happy_viewport(),
        exceptions: None,
    };
    let r = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap();
    assert_eq!(r.exceptions, ExceptionsFormat::Xml);
}

#[test]
fn exceptions_blank_keyword_accepted() {
    for kw in ["BLANK", "blank", "application/vnd.ogc.se_blank"] {
        let parsed = ParsedGetMap {
            viewport: happy_viewport(),
            exceptions: Some(kw.into()),
        };
        let r = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap();
        assert_eq!(r.exceptions, ExceptionsFormat::Blank, "kw={kw}");
    }
}

#[test]
fn exceptions_inimage_accepted() {
    for kw in ["INIMAGE", "inimage", "application/vnd.ogc.se_inimage"] {
        let parsed = ParsedGetMap {
            viewport: happy_viewport(),
            exceptions: Some(kw.into()),
        };
        let r = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap();
        assert_eq!(r.exceptions, ExceptionsFormat::Inimage, "kw={kw}");
    }
}

#[test]
fn exceptions_unknown_rejected() {
    let parsed = ParsedGetMap {
        viewport: happy_viewport(),
        exceptions: Some("GARBAGE".into()),
    };
    let err = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "exceptions", .. }));
}

#[test]
fn dpi_override_applied() {
    let mut vp = happy_viewport();
    vp.dpi = Some(72.0);
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let r = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap();
    assert!((r.plan.scale_pixel_size_m - 0.0254 / 72.0).abs() < 1e-12);
}

#[test]
fn missing_layers_reports_missing() {
    let mut vp = happy_viewport();
    vp.layers = None;
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let err = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap_err();
    assert!(matches!(err, WmsError::MissingParam("layers")));
}

#[test]
fn crs_not_in_allowlist_rejected() {
    let mut vp = happy_viewport();
    vp.crs = Some("EPSG:3857".into());
    let parsed = ParsedGetMap {
        viewport: vp,
        exceptions: None,
    };
    let err = resolve_get_map(parsed, &cfg(), WmsVersion::V130).unwrap_err();
    assert!(matches!(err, WmsError::InvalidParam { name: "crs", .. }));
}
