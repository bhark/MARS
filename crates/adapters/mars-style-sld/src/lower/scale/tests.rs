#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn integer_literal() {
    assert_eq!(parse_scale_denom("100000", "MinScaleDenominator").unwrap(), 100_000);
}

#[test]
fn whitespace_trimmed() {
    assert_eq!(parse_scale_denom("  250000\n", "Min").unwrap(), 250_000);
}

#[test]
fn scientific_notation() {
    assert_eq!(parse_scale_denom("1.0E5", "Max").unwrap(), 100_000);
    assert_eq!(parse_scale_denom("2.5e6", "Max").unwrap(), 2_500_000);
}

#[test]
fn zero_accepted() {
    assert_eq!(parse_scale_denom("0", "Min").unwrap(), 0);
}

#[test]
fn negative_rejected() {
    let err = parse_scale_denom("-1", "Min").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn non_numeric_rejected() {
    let err = parse_scale_denom("not-a-number", "Min").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn empty_rejected() {
    let err = parse_scale_denom("   ", "Min").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn nan_rejected() {
    let err = parse_scale_denom("NaN", "Min").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn infinity_rejected() {
    let err = parse_scale_denom("inf", "Min").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn overflow_rejected() {
    let err = parse_scale_denom("1.0E20", "Max").unwrap_err();
    assert!(matches!(err, SldError::Malformed(_)));
}

#[test]
fn fractional_truncates() {
    // 1.5 → 1; matches f64-as-u64 cast semantics; only used for round-trip
    // through scientific notation in practice.
    assert_eq!(parse_scale_denom("1.5", "Min").unwrap(), 1);
}
