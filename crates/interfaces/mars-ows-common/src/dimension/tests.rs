#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use mars_types::{DimensionName, DimensionValue};

use super::{DimensionParseError, parse_dimension_scalar, parse_ogc_dimensions, parse_wms_dimensions};

fn kvp(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

#[test]
fn scalar_time_parses_iso8601_to_instant() {
    let v: DimensionValue =
        parse_dimension_scalar::<DimensionParseError>(&DimensionName::Time, "2026-05-23T14:00:00Z", "TIME").unwrap();
    assert_eq!(v, DimensionValue::Instant(1_779_544_800_000));
}

#[test]
fn scalar_time_invalid_carries_locator_and_value() {
    let err: DimensionParseError =
        parse_dimension_scalar::<DimensionParseError>(&DimensionName::Time, "foo", "TIME").unwrap_err();
    assert_eq!(err.name, "TIME");
    assert_eq!(err.value, "foo");
    assert!(!err.reason.is_empty());
}

#[test]
fn scalar_elevation_finite_parsed() {
    let v = parse_dimension_scalar::<DimensionParseError>(&DimensionName::Elevation, "100", "ELEVATION").unwrap();
    assert_eq!(v, DimensionValue::number(100.0).unwrap());
}

#[test]
fn scalar_elevation_nan_rejected() {
    let err = parse_dimension_scalar::<DimensionParseError>(&DimensionName::Elevation, "nan", "ELEVATION").unwrap_err();
    assert_eq!(err.name, "ELEVATION");
}

#[test]
fn scalar_custom_passes_through_as_text() {
    let v =
        parse_dimension_scalar::<DimensionParseError>(&DimensionName::Custom("band".into()), "red", "band").unwrap();
    assert_eq!(v, DimensionValue::Text("red".into()));
}

#[test]
fn wms_recognises_time_elevation_and_dim_prefix() {
    let k = kvp(&[
        ("time", "2026-05-23T14:00:00Z"),
        ("elevation", "10"),
        ("dim_band", "red"),
        ("bbox", "0,0,1,1"), // ignored
    ]);
    let out = parse_wms_dimensions::<DimensionParseError>(&k).unwrap();
    assert_eq!(out.len(), 3);
    assert!(out.contains_key(&DimensionName::Time));
    assert!(out.contains_key(&DimensionName::Elevation));
    assert!(out.contains_key(&DimensionName::Custom("band".into())));
}

#[test]
fn wms_empty_value_skipped() {
    let k = kvp(&[("time", "")]);
    let out = parse_wms_dimensions::<DimensionParseError>(&k).unwrap();
    assert!(out.is_empty());
}

#[test]
fn wms_empty_dim_suffix_rejected() {
    let k = kvp(&[("dim_", "x")]);
    let err = parse_wms_dimensions::<DimensionParseError>(&k).unwrap_err();
    assert_eq!(err.name, "DIM_");
}

#[test]
fn ogc_recognises_datetime_and_elevation() {
    let k = kvp(&[("datetime", "2026-05-23T14:00:00Z"), ("elevation", "5")]);
    let reserved = ["bbox", "crs", "f"];
    let out = parse_ogc_dimensions::<DimensionParseError>(&k, &reserved).unwrap();
    assert_eq!(out.len(), 2);
    assert!(out.contains_key(&DimensionName::Time));
    assert!(out.contains_key(&DimensionName::Elevation));
}

#[test]
fn ogc_arbitrary_key_lands_as_custom() {
    let k = kvp(&[("band", "red")]);
    let reserved: &[&str] = &["bbox", "f"];
    let out = parse_ogc_dimensions::<DimensionParseError>(&k, reserved).unwrap();
    assert_eq!(
        out.get(&DimensionName::Custom("band".into())),
        Some(&DimensionValue::Text("red".into()))
    );
}

#[test]
fn ogc_reserved_keys_skipped() {
    let k = kvp(&[("bbox", "0,0,1,1"), ("f", "json"), ("width", "256")]);
    let reserved = [
        "bbox",
        "crs",
        "width",
        "height",
        "f",
        "transparent",
        "bgcolor",
        "subset",
    ];
    let out = parse_ogc_dimensions::<DimensionParseError>(&k, &reserved).unwrap();
    assert!(out.is_empty());
}

#[test]
fn ogc_reserved_matching_is_case_insensitive() {
    let k = kvp(&[("BBOX", "0,0,1,1")]);
    let out = parse_ogc_dimensions::<DimensionParseError>(&k, &["bbox"]).unwrap();
    assert!(out.is_empty());
}

#[test]
fn ogc_empty_value_skipped() {
    let k = kvp(&[("datetime", "")]);
    let out = parse_ogc_dimensions::<DimensionParseError>(&k, &[]).unwrap();
    assert!(out.is_empty());
}
