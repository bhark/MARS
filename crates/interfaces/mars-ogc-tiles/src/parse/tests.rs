#![allow(clippy::unwrap_used)]

use mars_types::ImageFormat;

use super::parse_get_tile_path;
use crate::OgcTilesError;

#[test]
fn happy_path_no_format() {
    let p = parse_get_tile_path("roads", "WebMercatorQuad", "0", "0", "0", None).unwrap();
    assert_eq!(p.collection, "roads");
    assert_eq!(p.tilematrixset, "WebMercatorQuad");
    assert_eq!(p.tilematrix, "0");
    assert_eq!(p.tilecol, 0);
    assert_eq!(p.tilerow, 0);
    assert!(p.format.is_none());
}

#[test]
fn format_query_param_extension() {
    let p = parse_get_tile_path("roads", "X", "5", "1", "2", Some("png")).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Png));
}

#[test]
fn format_query_param_mime() {
    let p = parse_get_tile_path("roads", "X", "5", "1", "2", Some("image/jpeg")).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Jpeg));
}

#[test]
fn format_query_param_unknown_rejected() {
    let err = parse_get_tile_path("roads", "X", "5", "1", "2", Some("bmp")).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "f", .. }));
}

#[test]
fn empty_collection_rejected() {
    let err = parse_get_tile_path("", "X", "0", "0", "0", None).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("collectionId")));
}

#[test]
fn empty_tms_rejected() {
    let err = parse_get_tile_path("roads", "", "0", "0", "0", None).unwrap_err();
    assert!(matches!(err, OgcTilesError::MissingParam("tileMatrixSetId")));
}

#[test]
fn bad_row_rejected() {
    let err = parse_get_tile_path("roads", "X", "0", "-1", "0", None).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileRow", .. }));
}

#[test]
fn bad_col_rejected() {
    let err = parse_get_tile_path("roads", "X", "0", "0", "abc", None).unwrap_err();
    assert!(matches!(err, OgcTilesError::InvalidParam { name: "tileCol", .. }));
}

#[test]
fn empty_format_param_treated_as_unset() {
    let p = parse_get_tile_path("roads", "X", "0", "0", "0", Some("")).unwrap();
    assert!(p.format.is_none());
}
