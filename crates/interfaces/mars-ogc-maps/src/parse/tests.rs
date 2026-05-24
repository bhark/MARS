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
fn f_png8_routes_to_png8_via_extension_and_mime() {
    for raw in ["f=png8", "f=image/png8", "f=image/png; mode=8bit"] {
        let kvp = parse_kvp(raw);
        let p = parse_get_map(&["demo"], None, &kvp).unwrap();
        assert_eq!(p.format, Some(ImageFormat::Png8), "raw=`{raw}`");
    }
}

#[test]
fn f_webp_routes_to_webp_via_extension_and_mime() {
    for raw in ["f=webp", "f=image/webp"] {
        let kvp = parse_kvp(raw);
        let p = parse_get_map(&["demo"], None, &kvp).unwrap();
        assert_eq!(p.format, Some(ImageFormat::Webp), "raw=`{raw}`");
    }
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
fn subset_two_axes_parses() {
    let kvp = parse_kvp("subset=Lat(55:56),Lon(10:11)");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    let s = p.subset.unwrap();
    assert_eq!(s.axes[0], ("Lat".into(), 55.0, 56.0));
    assert_eq!(s.axes[1], ("Lon".into(), 10.0, 11.0));
}

#[test]
fn subset_tolerates_whitespace() {
    let kvp = parse_kvp("subset= Lat( 55 : 56 ) ,  Lon (10:11)");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    let s = p.subset.unwrap();
    assert_eq!(s.axes[0].0, "Lat");
    assert_eq!(s.axes[1].0, "Lon");
}

#[test]
fn subset_crs_captured_as_raw_string() {
    let kvp = parse_kvp("subset=Lat(55:56),Lon(10:11)&subset-crs=http://example/crs/EPSG/0/4326");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert_eq!(p.subset_crs.as_deref(), Some("http://example/crs/EPSG/0/4326"));
}

#[test]
fn subset_single_axis_rejected() {
    let kvp = parse_kvp("subset=Lat(55:56)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_three_axes_rejected() {
    let kvp = parse_kvp("subset=Lat(0:1),Lon(0:1),Elev(0:1)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_malformed_parens_rejected() {
    let kvp = parse_kvp("subset=Lat55:56,Lon(10:11)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_non_numeric_bound_rejected() {
    let kvp = parse_kvp("subset=Lat(low:56),Lon(10:11)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_missing_colon_rejected() {
    let kvp = parse_kvp("subset=Lat(55-56),Lon(10:11)");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

// --- filter / filter-lang / filter-crs -----------------------------------

#[test]
fn filter_parses_simple_cql2_text() {
    let kvp = parse_kvp("filter=category%20%3D%20'road'");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.filter.is_some());
}

#[test]
fn filter_lang_cql2_json_parses() {
    // {"op":"=","args":[{"property":"category"},"road"]}
    let kvp = parse_kvp(
        "filter=%7B%22op%22%3A%22%3D%22%2C%22args%22%3A%5B%7B%22property%22%3A%22category%22%7D%2C%22road%22%5D%7D&filter-lang=cql2-json",
    );
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.filter.is_some());
}

#[test]
fn filter_invalid_syntax_returns_400() {
    let kvp = parse_kvp("filter=category%20%3D%3D%20'road'"); // `==` not valid in CQL2
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "filter", .. }));
}

#[test]
fn filter_lang_unsupported_returns_400() {
    let kvp = parse_kvp("filter=foo&filter-lang=ecql");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "filter-lang",
            ..
        }
    ));
}

#[test]
fn filter_crs_differing_from_crs_returns_400() {
    let kvp = parse_kvp("filter=category%20%3D%20'road'&crs=EPSG:25832&filter-crs=EPSG:3857");
    let err = parse_get_map(&["demo"], None, &kvp).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "filter-crs", .. }));
}

#[test]
fn filter_crs_equal_to_crs_accepted() {
    let kvp = parse_kvp("filter=category%20%3D%20'road'&crs=EPSG:25832&filter-crs=EPSG:25832");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.filter.is_some());
}

#[test]
fn empty_filter_value_yields_none() {
    let kvp = parse_kvp("filter=");
    let p = parse_get_map(&["demo"], None, &kvp).unwrap();
    assert!(p.filter.is_none());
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
