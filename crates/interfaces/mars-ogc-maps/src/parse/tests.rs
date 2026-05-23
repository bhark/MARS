#![allow(clippy::unwrap_used)]

use mars_ows_common::parse_kvp;
use mars_style::Colour;
use mars_types::{DimensionName, DimensionValue, ImageFormat};

use super::{parse_collections_kvp, parse_get_map};
use crate::OgcMapsError;

// --- parse_collections_kvp ------------------------------------------

#[test]
fn collections_kvp_preserves_order() {
    let kvp = parse_kvp("collections=foo,bar,baz");
    let v = parse_collections_kvp(&kvp).unwrap();
    assert_eq!(v, vec!["foo".to_owned(), "bar".to_owned(), "baz".to_owned()]);
}

#[test]
fn collections_kvp_trims_whitespace() {
    let kvp = parse_kvp("collections= foo , bar ");
    let v = parse_collections_kvp(&kvp).unwrap();
    assert_eq!(v, vec!["foo".to_owned(), "bar".to_owned()]);
}

#[test]
fn collections_kvp_missing_errors() {
    let kvp = parse_kvp("");
    let err = parse_collections_kvp(&kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("collections")));
}

#[test]
fn collections_kvp_empty_value_errors() {
    let kvp = parse_kvp("collections=");
    let err = parse_collections_kvp(&kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("collections")));
}

#[test]
fn collections_kvp_empty_token_errors() {
    let kvp = parse_kvp("collections=foo,,bar");
    let err = parse_collections_kvp(&kvp).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "collections",
            ..
        }
    ));
}

#[test]
fn empty_collection_errors() {
    let kvp = parse_kvp("");
    let err = parse_get_map(&[""], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("collectionId")));
}

#[test]
fn no_collections_errors() {
    let kvp = parse_kvp("");
    let err = parse_get_map(&[], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("collections")));
}

#[test]
fn extracts_path_style_when_present() {
    let kvp = parse_kvp("");
    let p = parse_get_map(&["demo"], Some("road_blue"), &kvp).unwrap();
    assert_eq!(p.style.as_deref(), Some("road_blue"));
    assert_eq!(p.collections, vec!["demo".to_owned()]);
}

#[test]
fn multi_collection_preserves_order() {
    let kvp = parse_kvp("");
    let p = parse_get_map(&["a", "b", "c"], None, &kvp).unwrap();
    assert_eq!(p.collections, vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]);
}

#[test]
fn empty_style_is_none() {
    let kvp = parse_kvp("");
    let p = parse_get_map(&["demo"], Some(""), &kvp).unwrap();
    assert!(p.style.is_none());
}

#[test]
fn extracts_full_query() {
    let kvp = parse_kvp("bbox=0,0,1,1&crs=EPSG:25832&width=256&height=128&f=png&transparent=true&bgcolor=0xff00aa");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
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
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert_eq!(p.format, Some(ImageFormat::Jpeg));
}

#[test]
fn unknown_f_errors() {
    let kvp = parse_kvp("f=tiff");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "f", .. }));
}

#[test]
fn bbox_crs_extracted() {
    let kvp = parse_kvp("bbox=0,0,1,1&bbox-crs=EPSG:25832");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert_eq!(p.bbox_crs.as_deref(), Some("EPSG:25832"));
}

#[test]
fn width_non_numeric_errors() {
    let kvp = parse_kvp("width=abc");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "width", .. }));
}

#[test]
fn empty_values_collapse_to_none() {
    let kvp = parse_kvp("bbox=&crs=&width=&height=&f=");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.bbox.is_none());
    assert!(p.crs.is_none());
    assert!(p.width.is_none());
    assert!(p.height.is_none());
    assert!(p.format.is_none());
}

#[test]
fn transparent_default_is_false() {
    let kvp = parse_kvp("");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(!p.transparent);
}

#[test]
fn transparent_rejects_bogus() {
    let kvp = parse_kvp("transparent=banana");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "transparent",
            ..
        }
    ));
}

// --- dimensions ------------------------------------------------------

#[test]
fn datetime_parsed_as_instant_in_dimensions() {
    let kvp = parse_kvp("datetime=2026-05-23T14:00:00Z");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    let v = p.dimensions.get(&DimensionName::Time).unwrap();
    assert!(matches!(v, DimensionValue::Instant(_)));
}

#[test]
fn elevation_parsed_as_number_in_dimensions() {
    let kvp = parse_kvp("elevation=42.5");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    let v = p.dimensions.get(&DimensionName::Elevation).unwrap();
    assert_eq!(v, &DimensionValue::Number(42.5));
}

#[test]
fn custom_dimension_parsed_as_text() {
    let kvp = parse_kvp("band=ir");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    let v = p.dimensions.get(&DimensionName::Custom("band".into())).unwrap();
    assert_eq!(v, &DimensionValue::Text("ir".into()));
}

#[test]
fn reserved_keys_excluded_from_dimensions() {
    let kvp = parse_kvp("bbox=0,0,1,1&crs=EPSG:25832&width=64&height=64&f=png&transparent=true&bgcolor=0xffffff");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.dimensions.is_empty());
}

#[test]
fn subset_param_rejected() {
    let kvp = parse_kvp("subset=time(2026-05-23T00:00:00Z/2026-05-24T00:00:00Z)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn datetime_interval_rejected() {
    let kvp = parse_kvp("datetime=2026-05-23T00:00:00Z/2026-05-24T00:00:00Z");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "datetime", .. }));
}

#[test]
fn malformed_datetime_surfaces_as_invalid_param() {
    let kvp = parse_kvp("datetime=banana");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "datetime", .. }));
}

#[test]
fn nan_elevation_rejected() {
    let kvp = parse_kvp("elevation=NaN");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "elevation", .. }));
}

#[test]
fn custom_axis_collision_with_static_param_is_filtered() {
    // every reserved param is excluded - even if it has a value the resolver
    // would otherwise treat as a custom dimension.
    let kvp = parse_kvp("bbox-crs=EPSG:25832&width=64&height=64&band=ir");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert_eq!(p.dimensions.len(), 1);
    assert!(p.dimensions.contains_key(&DimensionName::Custom("band".into())));
}
