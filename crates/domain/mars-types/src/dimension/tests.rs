#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn empty_tuple_is_identity() {
    let t = DimensionTuple::empty();
    assert!(t.is_empty());
    assert_eq!(t.len(), 0);
    assert!(t.dim_segment().is_none());
}

#[test]
fn tuple_canonicalises_on_construct() {
    let a = DimensionTuple::from_pairs([
        (DimensionName::Time, DimensionValue::Instant(10)),
        (DimensionName::Elevation, DimensionValue::number(5.0).unwrap()),
    ])
    .unwrap();
    let b = DimensionTuple::from_pairs([
        (DimensionName::Elevation, DimensionValue::number(5.0).unwrap()),
        (DimensionName::Time, DimensionValue::Instant(10)),
    ])
    .unwrap();
    assert_eq!(a, b);
    assert_eq!(a.dim_segment(), b.dim_segment());
}

#[test]
fn duplicate_names_rejected() {
    let err = DimensionTuple::from_pairs([
        (DimensionName::Time, DimensionValue::Instant(0)),
        (DimensionName::Time, DimensionValue::Instant(1)),
    ])
    .unwrap_err();
    assert!(matches!(err, DimensionTupleError::Duplicate { .. }));
}

#[test]
fn number_value_rejects_nan() {
    assert_eq!(DimensionValue::number(f64::NAN).unwrap_err(), DimensionValueError::NaN);
    assert!(DimensionValue::number(0.0).is_ok());
    assert!(DimensionValue::number(f64::INFINITY).is_ok());
}

#[test]
fn dim_segment_is_stable_across_orderings() {
    let a = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(1_700_000_000_000))]).unwrap();
    let b = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(1_700_000_000_000))]).unwrap();
    assert_eq!(a.dim_segment(), b.dim_segment());
    assert!(a.dim_segment().unwrap().starts_with('d'));
    assert_eq!(a.dim_segment().unwrap().len(), 17); // 'd' + 16 hex
}

#[test]
fn dim_segment_distinguishes_values() {
    let a = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(0))]).unwrap();
    let b = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(1))]).unwrap();
    assert_ne!(a.dim_segment(), b.dim_segment());
}

#[test]
fn dim_segment_distinguishes_names() {
    let a = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(0))]).unwrap();
    let b = DimensionTuple::from_pairs([(DimensionName::Custom("phase".into()), DimensionValue::Instant(0))]).unwrap();
    assert_ne!(a.dim_segment(), b.dim_segment());
}

#[test]
fn get_returns_value() {
    let t = DimensionTuple::from_pairs([
        (DimensionName::Time, DimensionValue::Instant(42)),
        (
            DimensionName::Custom("phase".into()),
            DimensionValue::Text("dawn".into()),
        ),
    ])
    .unwrap();
    assert_eq!(t.get(&DimensionName::Time), Some(&DimensionValue::Instant(42)));
    assert_eq!(
        t.get(&DimensionName::Custom("phase".into())),
        Some(&DimensionValue::Text("dawn".into()))
    );
    assert_eq!(t.get(&DimensionName::Elevation), None);
}

#[test]
fn dimension_name_wire_form() {
    assert_eq!(DimensionName::Time.wire_name(), "time");
    assert_eq!(DimensionName::Elevation.wire_name(), "elevation");
    assert_eq!(DimensionName::Custom("phase".into()).wire_name(), "phase");
}

#[test]
fn dimension_value_canonical_bytes_distinguish_variants() {
    let i = DimensionValue::Instant(0).canonical_bytes();
    let n = DimensionValue::number(0.0).unwrap().canonical_bytes();
    let t = DimensionValue::Text(String::new()).canonical_bytes();
    assert_ne!(i, n);
    assert_ne!(n, t);
    assert_ne!(i, t);
}

#[test]
fn numeric_step_rejects_nan_and_non_positive() {
    assert_eq!(NumericStep::new(f64::NAN).unwrap_err(), NumericStepError::NotFinite);
    assert_eq!(
        NumericStep::new(f64::INFINITY).unwrap_err(),
        NumericStepError::NotFinite
    );
    assert_eq!(NumericStep::new(0.0).unwrap_err(), NumericStepError::NonPositive);
    assert_eq!(NumericStep::new(-1.0).unwrap_err(), NumericStepError::NonPositive);
    assert_eq!(NumericStep::new(0.5).unwrap().get(), 0.5);
}

#[test]
fn numeric_step_eq_and_hash_by_bits() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let a = NumericStep::new(1.5).unwrap();
    let b = NumericStep::new(1.5).unwrap();
    assert_eq!(a, b);
    let mut ha = DefaultHasher::new();
    let mut hb = DefaultHasher::new();
    a.hash(&mut ha);
    b.hash(&mut hb);
    assert_eq!(ha.finish(), hb.finish());
}

#[test]
fn bucket_projection_variants_distinguish() {
    let a = BucketProjection::TimeBucketSecs(3600);
    let b = BucketProjection::TimeBucketSecs(86_400);
    let c = BucketProjection::NumericStep(NumericStep::new(100.0).unwrap());
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(BucketProjection::None, a);
}

#[test]
fn dimension_spec_eq() {
    let a = DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(3600),
    };
    let b = a.clone();
    assert_eq!(a, b);
}

#[test]
fn dimension_tuple_hash_stable_across_orderings() {
    let a = DimensionTuple::from_pairs([
        (DimensionName::Time, DimensionValue::Instant(10)),
        (DimensionName::Elevation, DimensionValue::number(5.0).unwrap()),
    ])
    .unwrap();
    let b = DimensionTuple::from_pairs([
        (DimensionName::Elevation, DimensionValue::number(5.0).unwrap()),
        (DimensionName::Time, DimensionValue::Instant(10)),
    ])
    .unwrap();
    assert_eq!(a.hash(), b.hash());
}

#[test]
fn dimension_tuple_hash_distinguishes_values() {
    let a = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(0))]).unwrap();
    let b = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(1))]).unwrap();
    assert_ne!(a.hash(), b.hash());
}

#[test]
fn dimension_tuple_empty_hash_is_fnv_offset() {
    let empty = DimensionTuple::empty();
    // FNV-1a-64 offset basis; the identity used by dim-free index lookups.
    assert_eq!(empty.hash().get(), 0xcbf2_9ce4_8422_2325);
}

#[test]
fn dimension_tuple_serde_roundtrip() {
    let t = DimensionTuple::from_pairs([
        (DimensionName::Time, DimensionValue::Instant(1_700_000_000_000)),
        (DimensionName::Elevation, DimensionValue::number(125.0).unwrap()),
    ])
    .unwrap();
    let s = serde_json::to_string(&t).unwrap();
    let back: DimensionTuple = serde_json::from_str(&s).unwrap();
    assert_eq!(t, back);
}
