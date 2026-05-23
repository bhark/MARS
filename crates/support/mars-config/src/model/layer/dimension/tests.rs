#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn parse_iso8601_utc_seconds() {
    // 2026-05-23T14:00:00Z = 20596 days from 1970-01-01 (55+1 years, 14
    // leap days, +142 days into 2026) * 86400 + 14*3600 = 1_779_544_800.
    let ms = parse_iso8601_to_ms("2026-05-23T14:00:00Z").unwrap();
    assert_eq!(ms, 1_779_544_800_000);
}

#[test]
fn parse_iso8601_utc_milliseconds() {
    let ms = parse_iso8601_to_ms("2026-05-23T14:00:00.500Z").unwrap();
    assert_eq!(ms, 1_779_544_800_500);
    let ms2 = parse_iso8601_to_ms("2026-05-23T14:00:00.5Z").unwrap();
    assert_eq!(ms2, 1_779_544_800_500);
}

#[test]
fn parse_iso8601_rejects_missing_z() {
    assert!(parse_iso8601_to_ms("2026-05-23T14:00:00").is_err());
}

#[test]
fn parse_iso8601_rejects_bad_shape() {
    assert!(parse_iso8601_to_ms("not-a-date").is_err());
    assert!(parse_iso8601_to_ms("2026-05-23 14:00:00Z").is_err());
    assert!(parse_iso8601_to_ms("2026-13-01T00:00:00Z").is_err());
}

#[test]
fn parse_iso8601_unix_epoch_zero() {
    let ms = parse_iso8601_to_ms("1970-01-01T00:00:00Z").unwrap();
    assert_eq!(ms, 0);
}

#[test]
fn format_ms_as_iso8601_round_trips_parse() {
    for s in [
        "1970-01-01T00:00:00Z",
        "2026-05-23T14:00:00Z",
        "2026-05-23T14:00:00.500Z",
        "1969-12-31T23:59:59Z",
        "0001-01-01T00:00:00Z",
    ] {
        let ms = parse_iso8601_to_ms(s).unwrap();
        let back = format_ms_as_iso8601(ms);
        assert_eq!(parse_iso8601_to_ms(&back).unwrap(), ms, "{s} -> {back}");
    }
}

#[test]
fn format_ms_as_iso8601_omits_fractional_zero() {
    assert_eq!(format_ms_as_iso8601(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_ms_as_iso8601(1_779_544_800_000), "2026-05-23T14:00:00Z");
    assert_eq!(format_ms_as_iso8601(1_779_544_800_500), "2026-05-23T14:00:00.500Z");
}

#[test]
fn bucket_iso8601_validates() {
    BucketSpec::Iso8601 {
        duration: "PT1H".into(),
    }
    .validate()
    .unwrap();
    BucketSpec::Iso8601 {
        duration: "PT15M".into(),
    }
    .validate()
    .unwrap();
    BucketSpec::Iso8601 { duration: "P1D".into() }.validate().unwrap();
    BucketSpec::Iso8601 { duration: "P1W".into() }.validate().unwrap();
    BucketSpec::Iso8601 { duration: "1h".into() }.validate().unwrap_err();
    BucketSpec::Iso8601 { duration: "PT".into() }.validate().unwrap_err();
    BucketSpec::Iso8601 { duration: "P".into() }.validate().unwrap_err();
    BucketSpec::Iso8601 {
        duration: "PT0H".into(),
    }
    .validate()
    .unwrap_err();
}

#[test]
fn bucket_step_rejects_nan_and_zero() {
    BucketSpec::Step { step: 100.0 }.validate().unwrap();
    BucketSpec::Step { step: 0.0 }.validate().unwrap_err();
    BucketSpec::Step { step: -1.0 }.validate().unwrap_err();
    BucketSpec::Step { step: f64::NAN }.validate().unwrap_err();
}

#[test]
fn bucket_time_secs() {
    assert_eq!(
        BucketSpec::Iso8601 {
            duration: "PT1H".into()
        }
        .time_bucket_secs(),
        Some(3600)
    );
    assert_eq!(BucketSpec::None.time_bucket_secs(), None);
    assert_eq!(BucketSpec::Step { step: 100.0 }.time_bucket_secs(), None);
}

#[test]
fn layer_dimension_value_to_runtime_instant() {
    let v = LayerDimensionValue::Instant("2026-05-23T14:00:00Z".into())
        .to_runtime()
        .unwrap();
    assert_eq!(v, DimensionValue::Instant(1_779_544_800_000));
}

#[test]
fn layer_dimension_value_to_runtime_number_rejects_nan() {
    LayerDimensionValue::Number(f64::NAN).to_runtime().unwrap_err();
    let v = LayerDimensionValue::Number(125.5).to_runtime().unwrap();
    assert_eq!(v, DimensionValue::number(125.5).unwrap());
}

#[test]
fn layer_dimension_name_to_runtime_lowercases_custom() {
    assert_eq!(LayerDimensionName::Time.to_runtime(), DimensionName::Time);
    assert_eq!(LayerDimensionName::Elevation.to_runtime(), DimensionName::Elevation);
    assert_eq!(
        LayerDimensionName::Custom("Phase".into()).to_runtime(),
        DimensionName::Custom("phase".into())
    );
}

#[test]
fn resolve_mode_default_is_floor() {
    assert_eq!(ResolveMode::default(), ResolveMode::Floor);
}

#[test]
fn layer_dimension_serde_roundtrip() {
    let d = LayerDimension {
        name: LayerDimensionName::Time,
        field: "valid_at".into(),
        unit: None,
        default: LayerDimensionValue::Instant("2026-05-23T14:00:00Z".into()),
        bucket: BucketSpec::Iso8601 {
            duration: "PT1H".into(),
        },
        resolve: ResolveMode::Floor,
    };
    let s = serde_json::to_string(&d).unwrap();
    let back: LayerDimension = serde_json::from_str(&s).unwrap();
    // round-trip via the typed conversions:
    assert_eq!(back.name.to_runtime(), DimensionName::Time);
    assert_eq!(
        back.default.to_runtime().unwrap(),
        DimensionValue::Instant(1_779_544_800_000)
    );
    assert_eq!(back.bucket.time_bucket_secs(), Some(3600));
}
