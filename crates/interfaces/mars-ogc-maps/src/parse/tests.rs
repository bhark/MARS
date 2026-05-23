#![allow(clippy::unwrap_used)]

use mars_ows_common::parse_kvp;
use mars_style::Colour;
use mars_types::ImageFormat;

use super::parse_get_map;
use crate::OgcMapsError;

#[test]
fn empty_collection_errors() {
    let kvp = parse_kvp("");
    let err = parse_get_map("", None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("collectionId")));
}

#[test]
fn extracts_path_style_when_present() {
    let kvp = parse_kvp("");
    let p = parse_get_map("demo", Some("road_blue"), &kvp).unwrap();
    assert_eq!(p.style.as_deref(), Some("road_blue"));
    assert_eq!(p.collection, "demo");
}

#[test]
fn empty_style_is_none() {
    let kvp = parse_kvp("");
    let p = parse_get_map("demo", Some(""), &kvp).unwrap();
    assert!(p.style.is_none());
}

#[test]
fn extracts_full_query() {
    let kvp = parse_kvp("bbox=0,0,1,1&crs=EPSG:25832&width=256&height=128&f=png&transparent=true&bgcolor=0xff00aa");
    let p = parse_get_map("demo", None, &kvp).unwrap();
    assert_eq!(p.bbox.as_deref(), Some("0,0,1,1"));
    assert_eq!(p.crs.as_deref(), Some("EPSG:25832"));
    assert_eq!(p.width, Some(256));
    assert_eq!(p.height, Some(128));
    assert_eq!(p.format, Some(ImageFormat::Png));
    assert!(p.transparent);
    assert_eq!(p.bgcolor, Some(Colour::rgb(0xff, 0x00, 0xaa)));
}

#[test]
fn f_as_mime_wins_over_extension() {
    let kvp = parse_kvp("f=image/jpeg");
    let p = parse_get_map("demo", None, &kvp).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Jpeg));
}

#[test]
fn unknown_f_errors() {
    let kvp = parse_kvp("f=tiff");
    let err = parse_get_map("demo", None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "f", .. }));
}

#[test]
fn bbox_crs_extracted() {
    let kvp = parse_kvp("bbox=0,0,1,1&bbox-crs=EPSG:25832");
    let p = parse_get_map("demo", None, &kvp).unwrap();
    assert_eq!(p.bbox_crs.as_deref(), Some("EPSG:25832"));
}

#[test]
fn width_non_numeric_errors() {
    let kvp = parse_kvp("width=abc");
    let err = parse_get_map("demo", None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "width", .. }));
}

#[test]
fn empty_values_collapse_to_none() {
    let kvp = parse_kvp("bbox=&crs=&width=&height=&f=");
    let p = parse_get_map("demo", None, &kvp).unwrap();
    assert!(p.bbox.is_none());
    assert!(p.crs.is_none());
    assert!(p.width.is_none());
    assert!(p.height.is_none());
    assert!(p.format.is_none());
}

#[test]
fn transparent_default_is_false() {
    let kvp = parse_kvp("");
    let p = parse_get_map("demo", None, &kvp).unwrap();
    assert!(!p.transparent);
}

#[test]
fn transparent_rejects_bogus() {
    let kvp = parse_kvp("transparent=banana");
    let err = parse_get_map("demo", None, &kvp).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "transparent",
            ..
        }
    ));
}
