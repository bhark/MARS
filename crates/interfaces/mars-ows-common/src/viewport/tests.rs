#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;
use crate::parse::OwsParseError;

#[derive(Debug, PartialEq, Eq)]
enum TestError {
    Missing(&'static str),
    Invalid { name: &'static str, reason: String },
}

impl OwsParseError for TestError {
    fn missing(name: &'static str) -> Self {
        Self::Missing(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::Invalid { name, reason }
    }
}

// bbox

#[test]
fn bbox_happy_path_preserves_order() {
    let b = parse_bbox_4tuple::<TestError>("1,2,3,4", "bbox").unwrap();
    assert_eq!(b, [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn bbox_accepts_whitespace_around_components() {
    let b = parse_bbox_4tuple::<TestError>(" 1 , 2.5 , 3 , 4 ", "bbox").unwrap();
    assert_eq!(b, [1.0, 2.5, 3.0, 4.0]);
}

#[test]
fn bbox_wrong_count_rejected() {
    for raw in ["1,2,3", "1,2,3,4,5", "", ","] {
        let e = parse_bbox_4tuple::<TestError>(raw, "bbox").unwrap_err();
        assert!(matches!(e, TestError::Invalid { name: "bbox", .. }), "{raw}");
    }
}

#[test]
fn bbox_non_numeric_rejected() {
    let e = parse_bbox_4tuple::<TestError>("a,b,c,d", "bbox").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "bbox", .. }));
}

#[test]
fn bbox_non_finite_rejected() {
    let e = parse_bbox_4tuple::<TestError>("inf,0,1,1", "bbox").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "bbox", .. }));
    let e = parse_bbox_4tuple::<TestError>("0,NaN,1,1", "bbox").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "bbox", .. }));
}

// dimension

#[test]
fn dimension_happy_path() {
    assert_eq!(parse_dimension::<TestError>("256", "width").unwrap(), 256);
}

#[test]
fn dimension_zero_rejected() {
    let e = parse_dimension::<TestError>("0", "width").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "width", .. }));
}

#[test]
fn dimension_non_numeric_rejected() {
    let e = parse_dimension::<TestError>("abc", "width").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "width", .. }));
}

#[test]
fn dimension_negative_rejected() {
    let e = parse_dimension::<TestError>("-1", "width").unwrap_err();
    assert!(matches!(e, TestError::Invalid { name: "width", .. }));
}

// bgcolor

#[test]
fn bgcolor_lowercase_and_uppercase_prefix_accepted() {
    for raw in ["0xCC8844", "0xCcF844", "0Xcc8844"] {
        let c = parse_bgcolor_hex::<TestError>(raw, "bgcolor").unwrap();
        assert_eq!(c.a, 0xff, "{raw}");
    }
}

#[test]
fn bgcolor_exact_components_parsed() {
    let c = parse_bgcolor_hex::<TestError>("0xCC8844", "bgcolor").unwrap();
    assert_eq!((c.r, c.g, c.b, c.a), (0xcc, 0x88, 0x44, 0xff));
}

#[test]
fn bgcolor_invalid_forms_rejected() {
    for raw in ["abc", "#cc8844", "0xZZ8844", "0xCC88", "cc8844", ""] {
        let e = parse_bgcolor_hex::<TestError>(raw, "bgcolor").unwrap_err();
        assert!(
            matches!(e, TestError::Invalid { name: "bgcolor", .. }),
            "{raw} -> {e:?}"
        );
    }
}

// transparent

#[test]
fn transparent_accepts_true_false_case_insensitive() {
    for raw in ["true", "TRUE", "True", "tRuE"] {
        assert!(
            parse_transparent_bool::<TestError>(raw, "transparent").unwrap(),
            "{raw}"
        );
    }
    for raw in ["false", "FALSE", "False", "fAlSe"] {
        assert!(
            !parse_transparent_bool::<TestError>(raw, "transparent").unwrap(),
            "{raw}"
        );
    }
}

#[test]
fn transparent_accepts_one_and_zero() {
    assert!(parse_transparent_bool::<TestError>("1", "transparent").unwrap());
    assert!(!parse_transparent_bool::<TestError>("0", "transparent").unwrap());
}

#[test]
fn transparent_invalid_rejected() {
    for raw in ["yes", "no", "2", "", "tru"] {
        let e = parse_transparent_bool::<TestError>(raw, "transparent").unwrap_err();
        assert!(
            matches!(
                e,
                TestError::Invalid {
                    name: "transparent",
                    ..
                }
            ),
            "{raw} -> {e:?}"
        );
    }
}
