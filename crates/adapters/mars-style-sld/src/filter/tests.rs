#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

use crate::ast::{
    BinaryArith, FunctionCall, GmlBox, GmlEnvelope, GmlLineString, GmlLinearRing, GmlPoint, GmlPolygon, GmlRingHolder,
    Opaque, SpatialOp,
};

fn lower(xml_filter: &Filter) -> Result<(String, Vec<SldWarning>), SldError> {
    let mut warnings = Vec::new();
    let out = lower_filter(xml_filter, "test/Filter", &mut warnings)?;
    Ok((out, warnings))
}

fn cmp(op_variant: fn(BinaryCmp) -> FilterExpr, lhs: FilterOperand, rhs: FilterOperand) -> Filter {
    Filter {
        expr: op_variant(BinaryCmp {
            match_case: None,
            operands: vec![lhs, rhs],
        }),
    }
}

fn prop(name: &str) -> FilterOperand {
    FilterOperand::PropertyName(name.into())
}

fn lit(s: &str) -> FilterOperand {
    FilterOperand::Literal(s.into())
}

fn assert_round_trips(source: &str) {
    let parsed = mars_expr::parse(source).expect("lowered source must reparse");
    let redisplayed = parsed.to_string();
    let reparsed = mars_expr::parse(&redisplayed).expect("redisplay must reparse");
    assert_eq!(
        parsed, reparsed,
        "round-trip lost structure: `{source}` -> `{redisplayed}`"
    );
}

#[test]
fn equal_to_int_literal() {
    let (out, w) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("kommune"), lit("101"))).unwrap();
    assert_eq!(out, "kommune = 101");
    assert!(w.is_empty());
    assert_round_trips(&out);
}

#[test]
fn not_equal_to_string_literal() {
    let (out, w) = lower(&cmp(FilterExpr::PropertyIsNotEqualTo, prop("name"), lit("foo"))).unwrap();
    assert_eq!(out, "name != 'foo'");
    assert!(w.is_empty());
    assert_round_trips(&out);
}

#[test]
fn less_than_float_literal() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsLessThan, prop("area"), lit("3.5"))).unwrap();
    assert_eq!(out, "area < 3.5");
    assert_round_trips(&out);
}

#[test]
fn comparison_op_variants() {
    for (ctor, sym) in [
        (FilterExpr::PropertyIsLessThanOrEqualTo as fn(_) -> _, "<="),
        (FilterExpr::PropertyIsGreaterThan as fn(_) -> _, ">"),
        (FilterExpr::PropertyIsGreaterThanOrEqualTo as fn(_) -> _, ">="),
    ] {
        let (out, _) = lower(&cmp(ctor, prop("n"), lit("1"))).unwrap();
        assert_eq!(out, format!("n {sym} 1"));
        assert_round_trips(&out);
    }
}

#[test]
fn literal_inference_int_float_string() {
    let cases = [
        ("42", "x = 42"),
        ("-7", "x = -7"),
        ("3.14", "x = 3.14"),
        ("1e3", "x = 1000.0"),
        ("hello", "x = 'hello'"),
        ("  42  ", "x = 42"),
    ];
    for (in_lit, expected) in cases {
        let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("x"), lit(in_lit))).unwrap();
        assert_eq!(out, expected, "input literal: `{in_lit}`");
        assert_round_trips(&out);
    }
}

#[test]
fn property_name_on_both_sides() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("a"), prop("b"))).unwrap();
    assert_eq!(out, "a = b");
    assert_round_trips(&out);
}

#[test]
fn match_case_false_emits_warning_but_succeeds() {
    let mut warnings = Vec::new();
    let f = Filter {
        expr: FilterExpr::PropertyIsEqualTo(BinaryCmp {
            match_case: Some("false".into()),
            operands: vec![prop("name"), lit("foo")],
        }),
    };
    let out = lower_filter(&f, "rule[0]/Filter", &mut warnings).unwrap();
    assert_eq!(out, "name = 'foo'");
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, "match-case-dropped");
    assert_eq!(warnings[0].element_path, "rule[0]/Filter");
}

#[test]
fn match_case_true_emits_no_warning() {
    let mut warnings = Vec::new();
    let f = Filter {
        expr: FilterExpr::PropertyIsEqualTo(BinaryCmp {
            match_case: Some("true".into()),
            operands: vec![prop("name"), lit("foo")],
        }),
    };
    lower_filter(&f, "p", &mut warnings).unwrap();
    assert!(warnings.is_empty());
}

#[test]
fn between_expands_to_and_of_two_comparisons() {
    let f = Filter {
        expr: FilterExpr::PropertyIsBetween(BetweenOp {
            property_name: Some("scale".into()),
            lower: Some(Boundary {
                literal: Some("100".into()),
                property_name: None,
            }),
            upper: Some(Boundary {
                literal: Some("500".into()),
                property_name: None,
            }),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "scale >= 100 AND scale <= 500");
    assert_round_trips(&out);
}

#[test]
fn between_with_property_boundaries() {
    let f = Filter {
        expr: FilterExpr::PropertyIsBetween(BetweenOp {
            property_name: Some("x".into()),
            lower: Some(Boundary {
                literal: None,
                property_name: Some("lo".into()),
            }),
            upper: Some(Boundary {
                literal: None,
                property_name: Some("hi".into()),
            }),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "x >= lo AND x <= hi");
    assert_round_trips(&out);
}

#[test]
fn like_default_wildcards() {
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("%".into()),
            single_char: Some("_".into()),
            escape_char: Some("\\".into()),
            match_case: None,
            property_name: Some("name".into()),
            literal: Some("foo%".into()),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "name LIKE 'foo%'");
    assert_round_trips(&out);
}

#[test]
fn like_custom_wildcards_rewritten() {
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("*".into()),
            single_char: Some("?".into()),
            escape_char: Some("!".into()),
            match_case: None,
            property_name: Some("name".into()),
            literal: Some("a*b?c".into()),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "name LIKE 'a%b_c'");
    assert_round_trips(&out);
}

#[test]
fn like_escaped_wildcard_becomes_literal() {
    // SLD pattern "100!%" with escape `!` means "ends with literal %".
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("*".into()),
            single_char: Some("?".into()),
            escape_char: Some("!".into()),
            match_case: None,
            property_name: Some("p".into()),
            literal: Some("100!%".into()),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, r"p LIKE '100\%'");
    assert_round_trips(&out);
}

#[test]
fn like_literal_percent_in_source_is_escaped() {
    // SLD author wrote a bare `%` and did not declare it as their wildcard.
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("*".into()),
            single_char: Some("?".into()),
            escape_char: Some("\\".into()),
            match_case: None,
            property_name: Some("p".into()),
            literal: Some("50%off".into()),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, r"p LIKE '50\%off'");
    assert_round_trips(&out);
}

#[test]
fn like_match_case_false_warns() {
    let mut warnings = Vec::new();
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: None,
            single_char: None,
            escape_char: None,
            match_case: Some("false".into()),
            property_name: Some("p".into()),
            literal: Some("x".into()),
        }),
    };
    let out = lower_filter(&f, "rule/Filter/PropertyIsLike", &mut warnings).unwrap();
    assert_eq!(out, "p LIKE 'x'");
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, "match-case-dropped");
}

#[test]
fn like_collision_between_wild_and_single_is_malformed() {
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("*".into()),
            single_char: Some("*".into()),
            escape_char: None,
            match_case: None,
            property_name: Some("p".into()),
            literal: Some("x".into()),
        }),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn like_multichar_wildcard_attr_is_malformed() {
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("**".into()),
            single_char: None,
            escape_char: None,
            match_case: None,
            property_name: Some("p".into()),
            literal: Some("x".into()),
        }),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn like_dangling_escape_is_malformed() {
    let f = Filter {
        expr: FilterExpr::PropertyIsLike(LikeOp {
            wild_card: Some("%".into()),
            single_char: Some("_".into()),
            escape_char: Some("!".into()),
            match_case: None,
            property_name: Some("p".into()),
            literal: Some("foo!".into()),
        }),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn property_is_null_lowers_to_is_null() {
    let f = Filter {
        expr: FilterExpr::PropertyIsNull(NullOp {
            property_name: Some("name".into()),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "name IS NULL");
    assert_round_trips(&out);
}

#[test]
fn not_property_is_null_lowers_to_is_not_null() {
    let f = Filter {
        expr: FilterExpr::Not(NotOp {
            child: Box::new(FilterExpr::PropertyIsNull(NullOp {
                property_name: Some("name".into()),
            })),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "name IS NOT NULL");
    assert_round_trips(&out);
}

#[test]
fn not_general_expr_lowers_to_not() {
    let f = Filter {
        expr: FilterExpr::Not(NotOp {
            child: Box::new(FilterExpr::PropertyIsEqualTo(BinaryCmp {
                match_case: None,
                operands: vec![prop("x"), lit("1")],
            })),
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "NOT x = 1");
    assert_round_trips(&out);
}

#[test]
fn and_flattens_pair() {
    let f = Filter {
        expr: FilterExpr::And(AstLogicOp {
            children: vec![
                FilterExpr::PropertyIsEqualTo(BinaryCmp {
                    match_case: None,
                    operands: vec![prop("a"), lit("1")],
                }),
                FilterExpr::PropertyIsEqualTo(BinaryCmp {
                    match_case: None,
                    operands: vec![prop("b"), lit("2")],
                }),
            ],
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "a = 1 AND b = 2");
    assert_round_trips(&out);
}

#[test]
fn or_with_nested_and_renders_with_parens_via_display() {
    let f = Filter {
        expr: FilterExpr::Or(AstLogicOp {
            children: vec![
                FilterExpr::And(AstLogicOp {
                    children: vec![
                        FilterExpr::PropertyIsEqualTo(BinaryCmp {
                            match_case: None,
                            operands: vec![prop("a"), lit("1")],
                        }),
                        FilterExpr::PropertyIsEqualTo(BinaryCmp {
                            match_case: None,
                            operands: vec![prop("b"), lit("2")],
                        }),
                    ],
                }),
                FilterExpr::PropertyIsEqualTo(BinaryCmp {
                    match_case: None,
                    operands: vec![prop("c"), lit("3")],
                }),
            ],
        }),
    };
    let (out, _) = lower(&f).unwrap();
    // AND inside OR needs no parens: AND binds tighter than OR.
    assert_eq!(out, "a = 1 AND b = 2 OR c = 3");
    assert_round_trips(&out);
}

#[test]
fn and_over_or_paren_preserves_grouping() {
    let f = Filter {
        expr: FilterExpr::And(AstLogicOp {
            children: vec![
                FilterExpr::Or(AstLogicOp {
                    children: vec![
                        FilterExpr::PropertyIsEqualTo(BinaryCmp {
                            match_case: None,
                            operands: vec![prop("a"), lit("1")],
                        }),
                        FilterExpr::PropertyIsEqualTo(BinaryCmp {
                            match_case: None,
                            operands: vec![prop("b"), lit("2")],
                        }),
                    ],
                }),
                FilterExpr::PropertyIsEqualTo(BinaryCmp {
                    match_case: None,
                    operands: vec![prop("c"), lit("3")],
                }),
            ],
        }),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "(a = 1 OR b = 2) AND c = 3");
    assert_round_trips(&out);
}

#[test]
fn bare_property_name_round_trips() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("foo"), lit("1"))).unwrap();
    assert_eq!(out, "foo = 1");
    assert_round_trips(&out);
}

#[test]
fn namespaced_property_name_strips_prefix() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("ns:foo"), lit("1"))).unwrap();
    assert_eq!(out, "foo = 1");
    assert_round_trips(&out);
}

#[test]
fn multiple_namespace_prefixes_resolve_to_bare_name() {
    let (a, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("ns1:foo"), lit("1"))).unwrap();
    let (b, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("ns2:foo"), lit("1"))).unwrap();
    assert_eq!(a, b);
    assert_eq!(a, "foo = 1");
}

#[test]
fn dotted_property_name_collapses_to_leaf() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("parent.child"), lit("1"))).unwrap();
    assert_eq!(out, "child = 1");
    assert_round_trips(&out);
}

#[test]
fn namespaced_and_dotted_property_name_collapses_to_leaf() {
    let (out, _) = lower(&cmp(FilterExpr::PropertyIsEqualTo, prop("ns:parent.child"), lit("1"))).unwrap();
    assert_eq!(out, "child = 1");
    assert_round_trips(&out);
}

#[test]
fn empty_property_name_is_rejected() {
    let f = cmp(FilterExpr::PropertyIsEqualTo, prop(""), lit("1"));
    assert!(matches!(lower(&f), Err(SldError::InvalidIdent(_))));
}

#[test]
fn ident_starting_with_digit_rejected() {
    let f = cmp(FilterExpr::PropertyIsEqualTo, prop("2foo"), lit("1"));
    assert!(matches!(lower(&f), Err(SldError::InvalidIdent(_))));
}

#[test]
fn function_call_unknown_name_is_unsupported_function() {
    let f = Filter {
        expr: FilterExpr::Function(FunctionCall {
            name: "totallyNotAFunction".into(),
            args: vec![],
        }),
    };
    let err = lower(&f).unwrap_err();
    let SldError::UnsupportedFunction { name } = err else {
        panic!("expected UnsupportedFunction, got {err:?}");
    };
    assert_eq!(name, "totallyNotAFunction");
}

#[test]
fn function_call_in_operand_unknown_name_is_unsupported_function() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        prop("x"),
        FilterOperand::Function(FunctionCall {
            name: "geomFromWkt".into(),
            args: vec![],
        }),
    );
    let SldError::UnsupportedFunction { name } = lower(&f).unwrap_err() else {
        panic!("expected UnsupportedFunction");
    };
    assert_eq!(name, "geomFromWkt");
}

#[test]
fn function_call_supported_math_abs_lowers() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "abs".into(),
            args: vec![prop("x")],
        }),
        lit("5"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "abs(x) = 5");
    assert_round_trips(&out);
}

#[test]
fn function_call_supported_string_strconcat_lowers() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strConcat".into(),
            args: vec![prop("a"), prop("b")],
        }),
        lit("foo"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "concat(a, b) = 'foo'");
    assert_round_trips(&out);
}

#[test]
fn function_call_supported_strlength_strtoupper_strtolower_strsubstring() {
    // strLength → length
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strLength".into(),
            args: vec![prop("name")],
        }),
        lit("5"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "length(name) = 5");
    assert_round_trips(&out);

    // strToUpper → upper
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strToUpper".into(),
            args: vec![prop("name")],
        }),
        lit("FOO"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "upper(name) = 'FOO'");
    assert_round_trips(&out);

    // strToLower → lower
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strToLower".into(),
            args: vec![prop("name")],
        }),
        lit("foo"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "lower(name) = 'foo'");
    assert_round_trips(&out);

    // strSubstring → substring (3-arg form)
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strSubstring".into(),
            args: vec![prop("name"), lit("1"), lit("3")],
        }),
        lit("foo"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "substring(name, 1, 3) = 'foo'");
    assert_round_trips(&out);
}

#[test]
fn function_call_supported_round() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "round".into(),
            args: vec![prop("x")],
        }),
        lit("5"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "round(x) = 5");
    assert_round_trips(&out);
}

#[test]
fn function_call_name_match_is_case_insensitive() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "STRTOUPPER".into(),
            args: vec![prop("name")],
        }),
        lit("FOO"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "upper(name) = 'FOO'");
}

#[test]
fn function_call_supported_strreplace_lowers() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "strReplace".into(),
            args: vec![prop("name"), lit("a"), lit("b")],
        }),
        lit("foo"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "strreplace(name, 'a', 'b') = 'foo'");
    assert_round_trips(&out);
}

#[test]
fn function_call_supported_interpolatecolor_lowers() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Function(FunctionCall {
            name: "interpolateColor".into(),
            args: vec![prop("t"), lit("#ff0000"), lit("#00ff00")],
        }),
        lit("#808000"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "interpolatecolor(t, '#ff0000', '#00ff00') = '#808000'");
    assert_round_trips(&out);
}

#[test]
fn function_call_supported_math_extras_lower() {
    // min / max are variadic; pow / log / sqrt / ceil / floor are unary or binary.
    for (sld_name, mars_name, args, rhs) in [
        ("min", "min", vec![prop("a"), prop("b")], "1"),
        ("max", "max", vec![prop("a"), prop("b"), prop("c")], "9"),
        ("ceil", "ceil", vec![prop("x")], "3"),
        ("floor", "floor", vec![prop("x")], "2"),
        ("sqrt", "sqrt", vec![prop("x")], "2"),
        ("pow", "pow", vec![prop("x"), lit("2")], "16"),
        ("log", "log", vec![prop("x")], "1"),
        ("log", "log", vec![prop("x"), lit("10")], "2"),
    ] {
        let f = cmp(
            FilterExpr::PropertyIsEqualTo,
            FilterOperand::Function(FunctionCall {
                name: sld_name.into(),
                args,
            }),
            lit(rhs),
        );
        let (out, _) = lower(&f).unwrap();
        assert!(
            out.starts_with(&format!("{mars_name}(")),
            "expected `{mars_name}(...)` for SLD `{sld_name}`, got `{out}`"
        );
        assert_round_trips(&out);
    }
}

fn arith(ctor: fn(BinaryArith) -> FilterOperand, lhs: FilterOperand, rhs: FilterOperand) -> FilterOperand {
    ctor(BinaryArith {
        operands: vec![lhs, rhs],
    })
}

#[test]
fn arithmetic_add_lowers_to_arith_add() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        arith(FilterOperand::Add, prop("a"), lit("1")),
        lit("5"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "a + 1 = 5");
    assert_round_trips(&out);
}

#[test]
fn arithmetic_sub_mul_div_lower() {
    type ArithCtor = fn(BinaryArith) -> FilterOperand;
    let cases: [(ArithCtor, &str); 3] = [
        (FilterOperand::Sub, "a - 1 = 5"),
        (FilterOperand::Mul, "a * 1 = 5"),
        (FilterOperand::Div, "a / 1 = 5"),
    ];
    for (ctor, expected) in cases {
        let f = cmp(
            FilterExpr::PropertyIsEqualTo,
            arith(ctor, prop("a"), lit("1")),
            lit("5"),
        );
        let (out, _) = lower(&f).unwrap();
        assert_eq!(out, expected);
        assert_round_trips(&out);
    }
}

#[test]
fn arithmetic_nested_mul_in_add_preserves_precedence() {
    // (a * 2) + 1 = 10 — inner * binds tighter than outer +, no parens needed.
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        arith(
            FilterOperand::Add,
            arith(FilterOperand::Mul, prop("a"), lit("2")),
            lit("1"),
        ),
        lit("10"),
    );
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "a * 2 + 1 = 10");
    assert_round_trips(&out);
}

#[test]
fn arithmetic_wrong_arity_is_malformed() {
    let f = cmp(
        FilterExpr::PropertyIsEqualTo,
        FilterOperand::Add(BinaryArith {
            operands: vec![prop("a")],
        }),
        lit("5"),
    );
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

fn bbox_payload() -> SpatialOp {
    SpatialOp {
        property_name: Some("geom".into()),
        gml_box: Some(GmlBox {
            srs_name: Some("EPSG:4326".into()),
            coordinates: Some("1,2 3,4".into()),
        }),
        ..Default::default()
    }
}

fn polygon_payload() -> SpatialOp {
    SpatialOp {
        property_name: Some("geom".into()),
        polygon: Some(GmlPolygon {
            srs_name: None,
            outer_boundary_is: None,
            exterior: Some(GmlRingHolder {
                linear_ring: Some(GmlLinearRing {
                    coordinates: Some("0,0 1,0 1,1 0,1 0,0".into()),
                    pos_list: None,
                }),
            }),
        }),
        ..Default::default()
    }
}

#[test]
fn bbox_lowers_to_s_bbox_overlaps_with_envelope_literal() {
    let f = Filter {
        expr: FilterExpr::Bbox(bbox_payload()),
    };
    let (out, w) = lower(&f).unwrap();
    assert_eq!(out, "S_BBOX_OVERLAPS(geom, BBOX(1,2,3,4,'EPSG:4326'))");
    // mars-expr's native parser accepts spatial calls directly now, so no
    // routing warning is emitted.
    assert!(w.is_empty(), "expected no warnings, got {w:?}");
}

#[test]
fn intersects_with_polygon_lowers_to_s_intersects_wkt() {
    let f = Filter {
        expr: FilterExpr::Intersects(polygon_payload()),
    };
    let (out, w) = lower(&f).unwrap();
    assert_eq!(out, "S_INTERSECTS(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))");
    assert!(w.is_empty(), "expected no warnings, got {w:?}");
}

#[test]
fn lowered_spatial_predicate_round_trips_through_mars_expr_parse() {
    // the whole point of removing the spatial-cql2-required warning: the
    // lowered when: string parses cleanly via `mars_expr::parse`, no special
    // routing required.
    let f = Filter {
        expr: FilterExpr::Intersects(polygon_payload()),
    };
    let (out, _) = lower(&f).unwrap();
    mars_expr::parse(&out).expect("mars-expr native parser must accept lowered spatial predicate");
}

#[test]
fn within_with_point_lowers_to_s_within_point() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        point: Some(GmlPoint {
            srs_name: None,
            coordinates: Some("10.5,55.2".into()),
            pos: None,
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Within(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_WITHIN(geom, POINT(10.5 55.2))");
}

#[test]
fn contains_with_linestring_pos_list_lowers_to_s_contains() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        line_string: Some(GmlLineString {
            srs_name: None,
            coordinates: None,
            pos_list: Some("0 0 1 1 2 0".into()),
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Contains(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_CONTAINS(geom, LINESTRING(0 0, 1 1, 2 0))");
}

#[test]
fn envelope_lower_upper_corner_lowers_to_bbox() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        envelope: Some(GmlEnvelope {
            srs_name: Some("urn:ogc:def:crs:EPSG::4326".into()),
            lower_corner: Some("10 55".into()),
            upper_corner: Some("11 56".into()),
            coordinates: None,
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Bbox(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_BBOX_OVERLAPS(geom, BBOX(10,55,11,56,'EPSG:4326'))");
}

#[test]
fn polygon_outer_boundary_is_2x_form_lowers_same_as_exterior() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        polygon: Some(GmlPolygon {
            srs_name: None,
            outer_boundary_is: Some(GmlRingHolder {
                linear_ring: Some(GmlLinearRing {
                    coordinates: Some("0,0 1,0 1,1 0,1 0,0".into()),
                    pos_list: None,
                }),
            }),
            exterior: None,
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Intersects(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_INTERSECTS(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))");
}

#[test]
fn unclosed_polygon_ring_is_malformed() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        polygon: Some(GmlPolygon {
            srs_name: None,
            outer_boundary_is: None,
            exterior: Some(GmlRingHolder {
                linear_ring: Some(GmlLinearRing {
                    coordinates: Some("0,0 1,0 1,1 0,1".into()),
                    pos_list: None,
                }),
            }),
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Intersects(payload),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn spatial_op_with_no_geometry_is_malformed() {
    let f = Filter {
        expr: FilterExpr::Intersects(SpatialOp::default()),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn property_name_not_geom_emits_retarget_warning() {
    let payload = SpatialOp {
        property_name: Some("the_geom".into()),
        gml_box: Some(GmlBox {
            srs_name: None,
            coordinates: Some("0,0 1,1".into()),
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Bbox(payload),
    };
    let (_, w) = lower(&f).unwrap();
    assert!(w.iter().any(|x| x.kind == "spatial-property-name-retargeted"));
}

#[test]
fn dwithin_lowers_to_s_dwithin_with_distance() {
    use crate::ast::DistanceValue;
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        point: Some(GmlPoint {
            srs_name: None,
            coordinates: Some("10,55".into()),
            pos: None,
        }),
        distance: Some(DistanceValue {
            units: Some("meters".into()),
            value: Some("100".into()),
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::DWithin(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_DWITHIN(geom, POINT(10 55), 100.0, 'meters')");
    mars_expr::parse(&out).expect("lowered S_DWITHIN must round-trip");
}

#[test]
fn beyond_lowers_to_s_beyond_with_distance() {
    use crate::ast::DistanceValue;
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        point: Some(GmlPoint {
            srs_name: None,
            coordinates: Some("10,55".into()),
            pos: None,
        }),
        distance: Some(DistanceValue {
            units: None,
            value: Some("250.5".into()),
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::Beyond(payload),
    };
    let (out, _) = lower(&f).unwrap();
    assert_eq!(out, "S_BEYOND(geom, POINT(10 55), 250.5)");
}

#[test]
fn dwithin_without_distance_is_malformed() {
    let payload = SpatialOp {
        property_name: Some("geom".into()),
        point: Some(GmlPoint {
            srs_name: None,
            coordinates: Some("10,55".into()),
            pos: None,
        }),
        ..Default::default()
    };
    let f = Filter {
        expr: FilterExpr::DWithin(payload),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn id_ops_are_unsupported() {
    let cases: [(FilterExpr, &str); 3] = [
        (FilterExpr::FeatureId(Opaque::default()), "ogc:FeatureId"),
        (FilterExpr::GmlObjectId(Opaque::default()), "ogc:GmlObjectId"),
        (FilterExpr::ResourceId(Opaque::default()), "fes:ResourceId"),
    ];
    for (variant, tag) in cases {
        let f = Filter { expr: variant };
        let SldError::Unsupported { what } = lower(&f).unwrap_err() else {
            panic!("expected Unsupported for {tag}");
        };
        assert_eq!(what, tag);
    }
}

#[test]
fn empty_logic_group_is_malformed() {
    let f = Filter {
        expr: FilterExpr::And(AstLogicOp { children: vec![] }),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}

#[test]
fn binary_cmp_wrong_arity_is_malformed() {
    let f = Filter {
        expr: FilterExpr::PropertyIsEqualTo(BinaryCmp {
            match_case: None,
            operands: vec![prop("x")],
        }),
    };
    assert!(matches!(lower(&f), Err(SldError::Malformed(_))));
}
