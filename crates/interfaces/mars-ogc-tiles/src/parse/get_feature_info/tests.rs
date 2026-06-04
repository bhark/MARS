#![allow(clippy::unwrap_used)]

use mars_ows_common::parse::Kvp;

use super::parse_get_feature_info_path;
use crate::OgcTilesError;

fn kvp(pairs: &[(&str, &str)]) -> Kvp {
    let mut k = Kvp::new();
    for (key, val) in pairs {
        k.insert((*key).into(), (*val).into());
    }
    k
}

#[test]
fn happy_path_point_and_format() {
    let p = parse_get_feature_info_path(
        "roads",
        "WebMercatorQuad",
        "0",
        "0",
        "0",
        &kvp(&[("i", "10"), ("j", "20"), ("f", "json")]),
    )
    .unwrap();
    assert_eq!(p.tile.collection, "roads");
    assert_eq!(p.i, Some(10));
    assert_eq!(p.j, Some(20));
    assert_eq!(p.info_format.as_deref(), Some("application/json"));
    assert!(p.feature_count.is_none());
}

#[test]
fn f_extension_shorthands_normalise_to_mime() {
    let html =
        parse_get_feature_info_path("a", "X", "0", "0", "0", &kvp(&[("i", "0"), ("j", "0"), ("f", "html")])).unwrap();
    assert_eq!(html.info_format.as_deref(), Some("text/html"));
    let text =
        parse_get_feature_info_path("a", "X", "0", "0", "0", &kvp(&[("i", "0"), ("j", "0"), ("f", "text")])).unwrap();
    assert_eq!(text.info_format.as_deref(), Some("text/plain"));
}

#[test]
fn f_full_mime_passed_through() {
    let p = parse_get_feature_info_path(
        "a",
        "X",
        "0",
        "0",
        "0",
        &kvp(&[("i", "0"), ("j", "0"), ("f", "application/geo+json")]),
    )
    .unwrap();
    assert_eq!(p.info_format.as_deref(), Some("application/geo+json"));
}

#[test]
fn absent_f_leaves_info_format_none() {
    let p = parse_get_feature_info_path("a", "X", "0", "0", "0", &kvp(&[("i", "0"), ("j", "0")])).unwrap();
    assert!(p.info_format.is_none());
}

#[test]
fn feature_count_parsed() {
    let p = parse_get_feature_info_path(
        "a",
        "X",
        "0",
        "0",
        "0",
        &kvp(&[("i", "0"), ("j", "0"), ("featureCount", "5")]),
    )
    .unwrap();
    assert_eq!(p.feature_count, Some(5));
}

#[test]
fn non_integer_i_rejected() {
    let err = parse_get_feature_info_path("a", "X", "0", "0", "0", &kvp(&[("i", "x"), ("j", "0")])).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "i", .. }));
}

#[test]
fn bad_tile_segment_propagates() {
    let err = parse_get_feature_info_path("a", "X", "0", "row", "0", &kvp(&[("i", "0"), ("j", "0")])).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileRow", .. }));
}
