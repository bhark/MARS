#![allow(clippy::unwrap_used)]

use crate::OgcFeaturesError;
use crate::parse::{
    FeaturesOutputFormat, ParsedDatetime, ParsedFilterLang, parse_item_path, parse_items_path, parse_items_query,
};

#[test]
fn items_path_rejects_empty_collection() {
    assert!(parse_items_path("").is_err());
    assert!(parse_items_path("roads").is_ok());
}

#[test]
fn item_path_requires_both_segments() {
    assert!(parse_item_path("", "1").is_err());
    assert!(parse_item_path("roads", "").is_err());
    let p = parse_item_path("roads", "42").unwrap();
    assert_eq!(p.collection, "roads");
    assert_eq!(p.feature_id, "42");
}

#[test]
fn bbox_4tuple_parses_in_2d() {
    let q = parse_items_query("bbox=10,20,30,40").unwrap();
    let bb = q.bbox.unwrap();
    assert!(!bb.is_3d);
    assert_eq!(&bb.coords[..4], &[10.0, 20.0, 30.0, 40.0]);
}

#[test]
fn bbox_6tuple_parses_in_3d() {
    let q = parse_items_query("bbox=10,20,1,30,40,2").unwrap();
    let bb = q.bbox.unwrap();
    assert!(bb.is_3d);
    assert_eq!(bb.coords, [10.0, 20.0, 1.0, 30.0, 40.0, 2.0]);
}

#[test]
fn bbox_5tuple_rejected() {
    assert!(parse_items_query("bbox=1,2,3,4,5").is_err());
}

#[test]
fn datetime_instant() {
    let q = parse_items_query("datetime=2026-05-23T00:00:00Z").unwrap();
    assert_eq!(q.datetime, Some(ParsedDatetime::Instant("2026-05-23T00:00:00Z".into())));
}

#[test]
fn datetime_interval_open_end() {
    let q = parse_items_query("datetime=2026-01-01T00:00:00Z/..").unwrap();
    assert_eq!(
        q.datetime,
        Some(ParsedDatetime::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: None,
        })
    );
}

#[test]
fn datetime_interval_open_start() {
    let q = parse_items_query("datetime=../2026-12-31T00:00:00Z").unwrap();
    assert_eq!(
        q.datetime,
        Some(ParsedDatetime::Interval {
            start: None,
            end: Some("2026-12-31T00:00:00Z".into()),
        })
    );
}

#[test]
fn datetime_double_open_rejected() {
    assert!(parse_items_query("datetime=../..").is_err());
}

#[test]
fn f_param_resolves_geojson_alias() {
    let q = parse_items_query("f=geojson").unwrap();
    assert_eq!(q.format, Some(FeaturesOutputFormat::GeoJson));
}

#[test]
fn f_param_resolves_gml_alias() {
    let q = parse_items_query("f=gml").unwrap();
    assert_eq!(q.format, Some(FeaturesOutputFormat::Gml32));
}

#[test]
fn f_param_resolves_html_alias() {
    let q = parse_items_query("f=html").unwrap();
    assert_eq!(q.format, Some(FeaturesOutputFormat::Html));
}

#[test]
fn f_unknown_rejected() {
    assert!(parse_items_query("f=zip").is_err());
}

#[test]
fn limit_and_offset_parse() {
    let q = parse_items_query("limit=50&offset=200").unwrap();
    assert_eq!(q.limit, Some(50));
    assert_eq!(q.offset, 200);
}

#[test]
fn sortby_handles_plus_minus_and_bare() {
    let q = parse_items_query("sortby=+name,-created,kind").unwrap();
    let names: Vec<(&str, bool)> = q.sortby.iter().map(|s| (s.property.as_str(), s.descending)).collect();
    assert_eq!(names, vec![("name", false), ("created", true), ("kind", false)]);
}

#[test]
fn sortby_bare_sign_is_rejected() {
    let err = parse_items_query("sortby=-").unwrap_err();
    assert!(matches!(err, OgcFeaturesError::InvalidParam { name: "sortby", .. }));
}

#[test]
fn sortby_skips_empty_segments() {
    let q = parse_items_query("sortby=name,,kind").unwrap();
    let names: Vec<&str> = q.sortby.iter().map(|s| s.property.as_str()).collect();
    assert_eq!(names, vec!["name", "kind"]);
}

#[test]
fn properties_csv_parses() {
    let q = parse_items_query("properties=name,kind, gid ").unwrap();
    assert_eq!(
        q.properties,
        vec!["name".to_string(), "kind".to_string(), "gid".to_string()]
    );
}

#[test]
fn unknown_kvp_becomes_eq_props() {
    let q = parse_items_query("name=Main&kind=trunk&limit=10").unwrap();
    let keys: Vec<&str> = q.eq_props.iter().map(|(k, _)| k.as_str()).collect();
    assert!(keys.contains(&"name"));
    assert!(keys.contains(&"kind"));
    // reserved names are excluded.
    assert!(!keys.contains(&"limit"));
}

#[test]
fn filter_cql2_text_parsed_to_expr() {
    let q = parse_items_query("filter=name='Main'").unwrap();
    assert!(q.filter.is_some());
    assert_eq!(q.filter_lang, ParsedFilterLang::Cql2Text);
}

#[test]
fn filter_lang_cql2_json_rejected_phase1() {
    let res = parse_items_query("filter={\"op\":\"=\",\"args\":[]}&filter-lang=cql2-json");
    assert!(res.is_err());
}

#[test]
fn filter_lang_unknown_rejected() {
    assert!(parse_items_query("filter-lang=ecql").is_err());
}

#[test]
fn crs_and_bbox_crs_pass_through() {
    let q = parse_items_query("crs=EPSG:3857&bbox-crs=EPSG:25832").unwrap();
    assert_eq!(q.crs.as_ref().unwrap().as_str(), "EPSG:3857");
    assert_eq!(q.bbox_crs.as_ref().unwrap().as_str(), "EPSG:25832");
}
