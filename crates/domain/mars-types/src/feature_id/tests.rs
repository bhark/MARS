#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn i64_serde_roundtrips_as_json_number() {
    let id = FeatureId::I64(42);
    let s = serde_json::to_string(&id).unwrap();
    assert_eq!(s, "42");
    let back: FeatureId = serde_json::from_str(&s).unwrap();
    assert_eq!(back, id);
}

#[test]
fn uuid_serde_roundtrips_as_rfc4122_string() {
    let u = uuid::Uuid::parse_str("550e8400-e29b-41d4-a716-446655440000").unwrap();
    let id = FeatureId::Uuid(u);
    let s = serde_json::to_string(&id).unwrap();
    assert_eq!(s, "\"550e8400-e29b-41d4-a716-446655440000\"");
    let back: FeatureId = serde_json::from_str(&s).unwrap();
    assert_eq!(back, id);
}

#[test]
fn string_serde_roundtrips_as_string() {
    let id = FeatureId::String("abc".to_owned());
    let s = serde_json::to_string(&id).unwrap();
    assert_eq!(s, "\"abc\"");
    let back: FeatureId = serde_json::from_str(&s).unwrap();
    assert_eq!(back, id);
}

#[test]
fn string_that_looks_like_uuid_lands_as_uuid() {
    // 36-char uuid-shaped input deserialises to Uuid, not String.
    let raw = "\"550e8400-e29b-41d4-a716-446655440000\"";
    let id: FeatureId = serde_json::from_str(raw).unwrap();
    assert!(matches!(id, FeatureId::Uuid(_)));
}

#[test]
fn non_uuid_string_lands_as_string() {
    let id: FeatureId = serde_json::from_str("\"not-a-uuid\"").unwrap();
    assert_eq!(id, FeatureId::String("not-a-uuid".to_owned()));
}

#[test]
fn json_number_deserialises_to_i64() {
    let id: FeatureId = serde_json::from_str("-7").unwrap();
    assert_eq!(id, FeatureId::I64(-7));
}

#[test]
fn kind_matches_variant() {
    assert_eq!(FeatureId::I64(0).kind(), FeatureIdKind::I64);
    assert_eq!(FeatureId::Uuid(uuid::Uuid::nil()).kind(), FeatureIdKind::Uuid);
    assert_eq!(FeatureId::String(String::new()).kind(), FeatureIdKind::String);
}

#[test]
fn display_passes_through() {
    assert_eq!(FeatureId::I64(7).to_string(), "7");
    let u = uuid::Uuid::nil();
    assert_eq!(FeatureId::Uuid(u).to_string(), u.to_string());
    assert_eq!(FeatureId::String("x".into()).to_string(), "x");
}
