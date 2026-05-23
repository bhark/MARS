#![allow(clippy::unwrap_used)]

use super::get_style::NATIVE_STYLE_MIME;
use super::parse_get_style_path;
use crate::OgcStylesError;

#[test]
fn happy_path_no_format() {
    let p = parse_get_style_path("roads", None).unwrap();
    assert_eq!(p.style_id, "roads");
    assert!(p.encoding.is_none());
}

#[test]
fn empty_format_param_treated_as_unset() {
    let p = parse_get_style_path("roads", Some("")).unwrap();
    assert!(p.encoding.is_none());
}

#[test]
fn format_native_mime() {
    let p = parse_get_style_path("roads", Some(NATIVE_STYLE_MIME)).unwrap();
    assert_eq!(p.encoding.as_deref(), Some(NATIVE_STYLE_MIME));
}

#[test]
fn format_shortcut_mars() {
    let p = parse_get_style_path("roads", Some("mars")).unwrap();
    assert_eq!(p.encoding.as_deref(), Some(NATIVE_STYLE_MIME));
}

#[test]
fn format_unknown_rejected() {
    let err = parse_get_style_path("roads", Some("sld")).unwrap_err();
    assert!(matches!(err, OgcStylesError::InvalidParam { name: "f", .. }));
}

#[test]
fn empty_style_id_rejected() {
    let err = parse_get_style_path("", None).unwrap_err();
    assert!(matches!(err, OgcStylesError::MissingParam("styleId")));
}
