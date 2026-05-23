#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_ows_common::parse::{Kvp, parse_kvp};
use mars_types::{DimensionName, DimensionValue, ImageFormat};

use super::parse_get_tile_path;
use crate::OgcTilesError;

fn empty() -> Kvp {
    Kvp::new()
}

fn with_f(raw: &str) -> Kvp {
    let mut k = Kvp::new();
    k.insert("f".into(), raw.into());
    k
}

#[test]
fn happy_path_no_format() {
    let p = parse_get_tile_path("roads", "WebMercatorQuad", "0", "0", "0", &empty()).unwrap();
    assert_eq!(p.collection, "roads");
    assert_eq!(p.tilematrixset, "WebMercatorQuad");
    assert_eq!(p.tilematrix, "0");
    assert_eq!(p.tilecol, 0);
    assert_eq!(p.tilerow, 0);
    assert!(p.format.is_none());
    assert!(p.dimensions.is_empty());
}

#[test]
fn format_query_param_extension() {
    let p = parse_get_tile_path("roads", "X", "5", "1", "2", &with_f("png")).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Png));
}

#[test]
fn format_query_param_mime() {
    let p = parse_get_tile_path("roads", "X", "5", "1", "2", &with_f("image/jpeg")).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Jpeg));
}

#[test]
fn format_query_param_unknown_rejected() {
    let err = parse_get_tile_path("roads", "X", "5", "1", "2", &with_f("bmp")).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "f", .. }));
}

#[test]
fn empty_collection_rejected() {
    let err = parse_get_tile_path("", "X", "0", "0", "0", &empty()).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("collectionId")));
}

#[test]
fn empty_tms_rejected() {
    let err = parse_get_tile_path("roads", "", "0", "0", "0", &empty()).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("tileMatrixSetId")));
}

#[test]
fn bad_row_rejected() {
    let err = parse_get_tile_path("roads", "X", "0", "-1", "0", &empty()).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileRow", .. }));
}

#[test]
fn bad_col_rejected() {
    let err = parse_get_tile_path("roads", "X", "0", "0", "abc", &empty()).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileCol", .. }));
}

#[test]
fn empty_format_param_treated_as_unset() {
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", &with_f("")).unwrap();
    assert!(p.format.is_none());
}

#[test]
fn parses_datetime_dimension() {
    let kvp = parse_kvp("?datetime=2026-01-01T00:00:00Z");
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap();
    let v = p.dimensions.get(&DimensionName::Time).expect("time dim present");
    assert!(matches!(v, DimensionValue::Instant(_)));
}

#[test]
fn parses_elevation_dimension() {
    let kvp = parse_kvp("?elevation=100.5");
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap();
    let v = p.dimensions.get(&DimensionName::Elevation).expect("elevation present");
    match v {
        DimensionValue::Number(n) => assert!((n - 100.5).abs() < 1e-9),
        other => panic!("expected Number, got {other:?}"),
    }
}

#[test]
fn parses_custom_dimension() {
    let kvp = parse_kvp("?band=red");
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap();
    let v = p
        .dimensions
        .get(&DimensionName::Custom("band".into()))
        .expect("custom present");
    assert!(matches!(v, DimensionValue::Text(s) if s == "red"));
}

#[test]
fn rejects_datetime_interval() {
    let kvp = parse_kvp("?datetime=2026-01-01T00:00:00Z/2026-01-02T00:00:00Z");
    let err = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap_err();
    match err {
        OgcTilesError::InvalidParam { name, reason } => {
            assert_eq!(name, "datetime");
            assert!(reason.contains("interval"), "reason: {reason}");
        }
        other => panic!("expected InvalidParam datetime, got {other:?}"),
    }
}

#[test]
fn rejects_invalid_datetime() {
    let kvp = parse_kvp("?datetime=not-a-date");
    let err = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "datetime", .. }));
}

#[test]
fn f_param_not_collected_as_dimension() {
    let kvp = parse_kvp("?f=png");
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", &kvp).unwrap();
    assert!(p.dimensions.is_empty());
}
