#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::collections::HashMap;

struct Map(HashMap<String, Literal>);
impl AttributeAccess for Map {
    fn get(&self, name: &str) -> Option<Literal> {
        self.0.get(name).cloned()
    }
}
fn attrs(pairs: &[(&str, Literal)]) -> Map {
    Map(pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect())
}

#[test]
fn parse_empty_errors() {
    assert!(matches!(parse(""), Err(ExprError::Parse(_))));
    assert!(matches!(parse("   "), Err(ExprError::Parse(_))));
}

#[test]
fn parse_basic_cmp_and_and() {
    let e = parse("ttype = 'forest' AND area >= 1000").unwrap();
    // expect a flattened AND of two cmps
    match e {
        Expr::Logic { op: LogicOp::And, args } => {
            assert_eq!(args.len(), 2);
            assert!(matches!(args[0], Expr::Cmp { op: CmpOp::Eq, .. }));
            assert!(matches!(args[1], Expr::Cmp { op: CmpOp::Ge, .. }));
        }
        _ => panic!("expected AND"),
    }
}

#[test]
fn parse_like() {
    let e = parse("name LIKE 'foo%'").unwrap();
    assert!(matches!(e, Expr::Like { .. }));
}

#[test]
fn parse_in_list() {
    let e = parse("kind IN ('a','b','c')").unwrap();
    match e {
        Expr::In { list, .. } => assert_eq!(list.len(), 3),
        _ => panic!("expected IN"),
    }
}

#[test]
fn parse_not_grouped() {
    let e = parse("NOT (a = 1 OR b = 2)").unwrap();
    assert!(matches!(e, Expr::Not(_)));
}

#[test]
fn parse_is_not_null() {
    let e = parse("name IS NOT NULL").unwrap();
    assert!(matches!(e, Expr::IsNotNull(_)));
}

#[test]
fn parse_string_with_escaped_quote() {
    let e = parse("'with ''quote'' inside' = name").unwrap();
    match e {
        Expr::Cmp { lhs, .. } => match *lhs {
            Expr::Literal(Literal::String(s)) => {
                assert_eq!(s, "with 'quote' inside");
            }
            _ => panic!("expected string lhs"),
        },
        _ => panic!("expected cmp"),
    }
}

#[test]
fn parse_arithmetic_in_cmp() {
    let e = parse("a + 1 > 10").unwrap();
    match e {
        Expr::Cmp { op: CmpOp::Gt, lhs, .. } => match *lhs {
            Expr::Arith { op: ArithOp::Add, .. } => {}
            other => panic!("expected Arith Add, got {other:?}"),
        },
        _ => panic!("expected Cmp"),
    }
}

#[test]
fn parse_arithmetic_precedence() {
    // `1 + 2 * 3` must parse as `1 + (2 * 3)`, not `(1 + 2) * 3`.
    let e = parse("a = 1 + 2 * 3").unwrap();
    let rhs = match e {
        Expr::Cmp { rhs, .. } => *rhs,
        _ => panic!("expected Cmp"),
    };
    match rhs {
        Expr::Arith {
            op: ArithOp::Add,
            lhs,
            rhs,
        } => {
            assert!(matches!(*lhs, Expr::Literal(Literal::Int(1))));
            match *rhs {
                Expr::Arith { op: ArithOp::Mul, .. } => {}
                other => panic!("expected inner Mul, got {other:?}"),
            }
        }
        other => panic!("expected outer Add, got {other:?}"),
    }
}

#[test]
fn parse_arithmetic_left_assoc() {
    // `10 - 3 - 2` is `(10 - 3) - 2 = 5`, not `10 - (3 - 2) = 9`.
    let e = parse("a = 10 - 3 - 2").unwrap();
    let r = eval(&e, &attrs(&[("a", Literal::Int(5))])).unwrap();
    assert_eq!(r, Literal::Bool(true));
}

#[test]
fn parse_unary_minus_literal_folds() {
    let e = parse("a = -5").unwrap();
    match e {
        Expr::Cmp { rhs, .. } => assert_eq!(*rhs, Expr::Literal(Literal::Int(-5))),
        _ => panic!("expected Cmp"),
    }
}

#[test]
fn parse_unary_minus_ident_wraps() {
    // `-x` where x is an ident folds to `0 - x` since negation isn't a literal.
    let e = parse("a = -x").unwrap();
    match e {
        Expr::Cmp { rhs, .. } => match *rhs {
            Expr::Arith {
                op: ArithOp::Sub,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Literal(Literal::Int(0))));
                assert!(matches!(*rhs, Expr::Ident(ref s) if s == "x"));
            }
            other => panic!("expected Sub, got {other:?}"),
        },
        _ => panic!("expected Cmp"),
    }
}

#[test]
fn eval_arith_int_overflow_saturates() {
    let e = parse("a = 9000000000000000000 + 9000000000000000000").unwrap();
    // saturating add: both ~9e18 saturate to i64::MAX
    let r = eval(&e, &attrs(&[("a", Literal::Int(i64::MAX))])).unwrap();
    assert_eq!(r, Literal::Bool(true));
}

#[test]
fn eval_arith_divzero_int_is_null() {
    let e = parse("a / 0 > 0").unwrap();
    // Cmp on a null lhs yields null; the outer cmp returns Null, not error.
    let r = eval(&e, &attrs(&[("a", Literal::Int(5))])).unwrap();
    assert!(matches!(r, Literal::Null));
}

#[test]
fn eval_arith_divzero_float_is_null() {
    let e = parse("a / b").unwrap();
    // wrap as identity-cmp to round through arith
    let combined = Expr::Cmp {
        op: CmpOp::Gt,
        lhs: Box::new(e),
        rhs: Box::new(Expr::Literal(Literal::Float(0.0))),
    };
    let r = eval(
        &combined,
        &attrs(&[("a", Literal::Float(1.0)), ("b", Literal::Float(0.0))]),
    )
    .unwrap();
    assert!(matches!(r, Literal::Null));
}

#[test]
fn eval_arith_null_propagates() {
    let e = parse("a + b > 0").unwrap();
    let r = eval(&e, &attrs(&[("a", Literal::Int(1)), ("b", Literal::Null)])).unwrap();
    assert!(matches!(r, Literal::Null));
}

#[test]
fn eval_arith_int_float_promotion() {
    let e = parse("a + 0.5 > 2.0").unwrap();
    let r = eval(&e, &attrs(&[("a", Literal::Int(2))])).unwrap();
    assert_eq!(r, Literal::Bool(true));
}

#[test]
fn eval_arith_string_is_type_error() {
    let e = parse("a + 1 > 2").unwrap();
    let r = eval(&e, &attrs(&[("a", Literal::String("x".into()))]));
    assert!(matches!(r, Err(ExprError::Type(_))));
}

#[test]
fn arith_roundtrip_via_display() {
    let inputs = [
        "a + 1 > 10",
        "a = 1 + 2 * 3",
        "a = 10 - 3 - 2",
        "a = (1 + 2) * 3",
        "a = 1 - (2 - 3)",
        "a = -5",
        "a = b % 7",
    ];
    for s in inputs {
        let e1 = parse(s).unwrap();
        let s2 = format!("{e1}");
        let e2 = parse(&s2).unwrap_or_else(|err| panic!("reparse `{s2}` failed: {err}"));
        assert_eq!(e1, e2, "roundtrip mismatch for `{s}` -> `{s2}`");
    }
}

#[test]
fn parse_function_call_length() {
    let e = parse("length(name) > 5").unwrap();
    match e {
        Expr::Cmp { op: CmpOp::Gt, lhs, .. } => match *lhs {
            Expr::Call { name, args } => {
                assert_eq!(name, "length");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected Call, got {other:?}"),
        },
        _ => panic!("expected Cmp"),
    }
}

#[test]
fn parse_function_unknown_name_rejected() {
    // arity/name validation happens at parse time.
    assert!(matches!(parse("commify(n)"), Err(ExprError::Parse(_))));
    assert!(matches!(parse("foo()"), Err(ExprError::Parse(_))));
}

#[test]
fn parse_function_wrong_arity_rejected() {
    assert!(matches!(parse("length()"), Err(ExprError::Parse(_))));
    assert!(matches!(parse("length(a, b)"), Err(ExprError::Parse(_))));
    assert!(matches!(parse("concat(a)"), Err(ExprError::Parse(_))));
}

#[test]
fn parse_function_case_insensitive() {
    // names normalise to lowercase on the AST.
    let e = parse("UPPER(name) = 'X'").unwrap();
    match e {
        Expr::Cmp { lhs, .. } => match *lhs {
            Expr::Call { name, .. } => assert_eq!(name, "upper"),
            other => panic!("expected Call, got {other:?}"),
        },
        _ => panic!("expected Cmp"),
    }
}

#[test]
fn eval_function_length_string() {
    let a = attrs(&[("s", Literal::String("hellö".into()))]);
    let e = parse("length(s)").unwrap();
    assert_eq!(eval(&e, &a).unwrap(), Literal::Int(5));
}

#[test]
fn eval_function_length_null_propagates() {
    let a = attrs(&[("s", Literal::Null)]);
    let e = parse("length(s)").unwrap();
    assert!(matches!(eval(&e, &a).unwrap(), Literal::Null));
}

#[test]
fn eval_function_upper_lower() {
    let a = attrs(&[("s", Literal::String("Foo".into()))]);
    assert_eq!(
        eval(&parse("upper(s)").unwrap(), &a).unwrap(),
        Literal::String("FOO".into())
    );
    assert_eq!(
        eval(&parse("lower(s)").unwrap(), &a).unwrap(),
        Literal::String("foo".into())
    );
}

#[test]
fn eval_function_abs() {
    assert_eq!(eval(&parse("abs(-5)").unwrap(), &attrs(&[])).unwrap(), Literal::Int(5));
}

#[test]
fn eval_function_round() {
    assert_eq!(
        eval(&parse("round(3.5)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(4.0)
    );
    assert_eq!(
        eval(&parse("round(2.71828, 2)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(2.72)
    );
}

#[test]
fn eval_function_substring() {
    let a = attrs(&[("s", Literal::String("abcdef".into()))]);
    // 1-indexed
    assert_eq!(
        eval(&parse("substring(s, 2, 3)").unwrap(), &a).unwrap(),
        Literal::String("bcd".into())
    );
    assert_eq!(
        eval(&parse("substring(s, 4)").unwrap(), &a).unwrap(),
        Literal::String("def".into())
    );
}

#[test]
fn eval_function_trim() {
    let a = attrs(&[("s", Literal::String("  hello  ".into()))]);
    assert_eq!(
        eval(&parse("trim(s)").unwrap(), &a).unwrap(),
        Literal::String("hello".into())
    );
}

#[test]
fn eval_function_concat_skips_null() {
    let a = attrs(&[("a", Literal::String("x".into())), ("b", Literal::Null)]);
    assert_eq!(
        eval(&parse("concat(a, b, 'y')").unwrap(), &a).unwrap(),
        Literal::String("xy".into())
    );
}

#[test]
fn eval_function_coalesce_short_circuits() {
    let a = attrs(&[("a", Literal::Null), ("b", Literal::Int(5))]);
    // first non-null wins
    assert_eq!(
        eval(&parse("coalesce(a, b, 99)").unwrap(), &a).unwrap(),
        Literal::Int(5)
    );
    // all-null returns NULL
    let a2 = attrs(&[("a", Literal::Null), ("b", Literal::Null)]);
    assert!(matches!(
        eval(&parse("coalesce(a, b)").unwrap(), &a2).unwrap(),
        Literal::Null
    ));
}

#[test]
fn eval_function_coalesce_skips_failing_args() {
    // first arg is non-null; later args (which would raise) are never visited.
    let a = attrs(&[("a", Literal::Int(7))]);
    let e = parse("coalesce(a, missing)").unwrap();
    assert_eq!(eval(&e, &a).unwrap(), Literal::Int(7));
}

#[test]
fn function_roundtrip_via_display() {
    let inputs = [
        "length(name) > 5",
        "upper(name) = 'X'",
        "round(x, 2)",
        "substring(s, 2, 3)",
        "concat(a, b, c)",
        "coalesce(a, b, 0)",
        "min(a, b, c) > 1",
        "max(a, b) <= 10",
        "ceil(x) = 3",
        "floor(x) = 2",
        "sqrt(x) > 1.0",
        "log(x) > 0.0",
        "log(2, x) > 1.0",
        "pow(2, n) = 8",
        "strreplace(name, 'a', 'b') = 'b'",
        "interpolatecolor(t, '#000000', '#ffffff') = '#808080'",
    ];
    for s in inputs {
        let e1 = parse(s).unwrap();
        let s2 = format!("{e1}");
        let e2 = parse(&s2).unwrap_or_else(|err| panic!("reparse `{s2}` failed: {err}"));
        assert_eq!(e1, e2, "roundtrip mismatch for `{s}` -> `{s2}`");
    }
}

#[test]
fn eval_function_min_max() {
    assert_eq!(
        eval(&parse("min(3, 1, 2)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Int(1)
    );
    assert_eq!(
        eval(&parse("max(3, 1, 2)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Int(3)
    );
    // mixed int/float keeps the picked literal's type (3.5 wins via Float)
    let a = attrs(&[("a", Literal::Int(2)), ("b", Literal::Float(3.5))]);
    assert_eq!(eval(&parse("max(a, b)").unwrap(), &a).unwrap(), Literal::Float(3.5));
}

#[test]
fn eval_function_min_max_skip_nulls() {
    let a = attrs(&[("a", Literal::Null), ("b", Literal::Int(5)), ("c", Literal::Int(7))]);
    assert_eq!(eval(&parse("min(a, b, c)").unwrap(), &a).unwrap(), Literal::Int(5));
    let allnull = attrs(&[("a", Literal::Null), ("b", Literal::Null)]);
    assert!(matches!(
        eval(&parse("min(a, b)").unwrap(), &allnull).unwrap(),
        Literal::Null
    ));
}

#[test]
fn eval_function_ceil_floor() {
    assert_eq!(
        eval(&parse("ceil(2.1)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(3.0)
    );
    assert_eq!(
        eval(&parse("floor(2.9)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(2.0)
    );
}

#[test]
fn eval_function_sqrt() {
    assert_eq!(
        eval(&parse("sqrt(16)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(4.0)
    );
    // negative -> NaN -> Null (eval stays total).
    assert!(matches!(
        eval(&parse("sqrt(-1)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Null
    ));
}

#[test]
fn eval_function_log() {
    // natural log
    let r = match eval(&parse("log(2.718281828)").unwrap(), &attrs(&[])).unwrap() {
        Literal::Float(f) => f,
        other => panic!("expected float, got {other:?}"),
    };
    assert!((r - 1.0).abs() < 1e-6);
    // log_2(8) = 3
    let r2 = match eval(&parse("log(2, 8)").unwrap(), &attrs(&[])).unwrap() {
        Literal::Float(f) => f,
        other => panic!("expected float, got {other:?}"),
    };
    assert!((r2 - 3.0).abs() < 1e-9);
    // log of non-positive -> Null
    assert!(matches!(
        eval(&parse("log(0)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Null
    ));
}

#[test]
fn eval_function_pow() {
    assert_eq!(
        eval(&parse("pow(2, 10)").unwrap(), &attrs(&[])).unwrap(),
        Literal::Float(1024.0)
    );
}

#[test]
fn eval_function_strreplace() {
    let a = attrs(&[("s", Literal::String("foo bar foo".into()))]);
    assert_eq!(
        eval(&parse("strReplace(s, 'foo', 'baz')").unwrap(), &a).unwrap(),
        Literal::String("baz bar baz".into())
    );
    // null in any arg propagates
    let a2 = attrs(&[("s", Literal::Null)]);
    assert!(matches!(
        eval(&parse("strReplace(s, 'a', 'b')").unwrap(), &a2).unwrap(),
        Literal::Null
    ));
}

#[test]
fn eval_function_interpolate_color() {
    // midpoint between black and white is mid-grey
    assert_eq!(
        eval(
            &parse("interpolateColor(0.5, '#000000', '#ffffff')").unwrap(),
            &attrs(&[])
        )
        .unwrap(),
        Literal::String("#808080".into())
    );
    // clamp out-of-range t to endpoints
    assert_eq!(
        eval(
            &parse("interpolateColor(2.0, '#000000', '#ffffff')").unwrap(),
            &attrs(&[])
        )
        .unwrap(),
        Literal::String("#ffffff".into())
    );
    assert_eq!(
        eval(
            &parse("interpolateColor(-1.0, '#000000', '#ffffff')").unwrap(),
            &attrs(&[])
        )
        .unwrap(),
        Literal::String("#000000".into())
    );
    // invalid hex raises a type error
    assert!(matches!(
        eval(&parse("interpolateColor(0.5, 'red', '#ffffff')").unwrap(), &attrs(&[])),
        Err(ExprError::Type(_))
    ));
}

#[test]
fn reject_double_quoted() {
    assert!(matches!(parse("\"quoted\""), Err(ExprError::Parse(_))));
}

#[test]
fn parse_regex_case_sensitive() {
    let e = parse("name ~ '^foo'").unwrap();
    match e {
        Expr::Regex {
            pattern,
            case_insensitive,
            ..
        } => {
            assert_eq!(pattern, "^foo");
            assert!(!case_insensitive);
        }
        _ => panic!("expected Regex"),
    }
}

#[test]
fn parse_regex_case_insensitive() {
    let e = parse("name ~* 'foo'").unwrap();
    match e {
        Expr::Regex {
            pattern,
            case_insensitive,
            ..
        } => {
            assert_eq!(pattern, "foo");
            assert!(case_insensitive);
        }
        _ => panic!("expected Regex"),
    }
}

#[test]
fn parse_regex_requires_string_pattern() {
    // bareword / numeric pattern is a parse error - only quoted strings.
    assert!(matches!(parse("name ~ foo"), Err(ExprError::Parse(_))));
    assert!(matches!(parse("name ~ 42"), Err(ExprError::Parse(_))));
}

#[test]
fn eval_regex_case_sensitive() {
    let a = attrs(&[("s", Literal::String("Foobar".into()))]);
    assert_eq!(eval(&parse("s ~ '^Foo'").unwrap(), &a).unwrap(), Literal::Bool(true));
    // case-sensitive: lowercase anchor should not match
    assert_eq!(eval(&parse("s ~ '^foo'").unwrap(), &a).unwrap(), Literal::Bool(false));
}

#[test]
fn eval_regex_case_insensitive() {
    let a = attrs(&[("s", Literal::String("Foobar".into()))]);
    assert_eq!(eval(&parse("s ~* '^foo'").unwrap(), &a).unwrap(), Literal::Bool(true));
    assert_eq!(eval(&parse("s ~* 'BAR$'").unwrap(), &a).unwrap(), Literal::Bool(true));
}

#[test]
fn eval_regex_unanchored_substring() {
    let a = attrs(&[("s", Literal::String("hello world".into()))]);
    assert_eq!(eval(&parse("s ~ 'wor'").unwrap(), &a).unwrap(), Literal::Bool(true));
    assert_eq!(eval(&parse("s ~ 'xyz'").unwrap(), &a).unwrap(), Literal::Bool(false));
}

#[test]
fn eval_regex_escaped_metachars() {
    let a = attrs(&[("s", Literal::String("a.b".into()))]);
    // escaped '.' only matches literal dot
    assert_eq!(eval(&parse("s ~ '^a\\.b$'").unwrap(), &a).unwrap(), Literal::Bool(true));
    // unescaped '.' would also match here, so use a value that distinguishes
    let a2 = attrs(&[("s", Literal::String("aXb".into()))]);
    assert_eq!(
        eval(&parse("s ~ '^a\\.b$'").unwrap(), &a2).unwrap(),
        Literal::Bool(false)
    );
    assert_eq!(eval(&parse("s ~ '^a.b$'").unwrap(), &a2).unwrap(), Literal::Bool(true));
}

#[test]
fn eval_regex_null_propagates() {
    let a = attrs(&[("s", Literal::Null)]);
    assert!(matches!(eval(&parse("s ~ 'foo'").unwrap(), &a).unwrap(), Literal::Null));
}

#[test]
fn eval_regex_invalid_pattern() {
    let a = attrs(&[("s", Literal::String("x".into()))]);
    let r = eval(&parse("s ~ '(unclosed'").unwrap(), &a);
    assert!(matches!(r, Err(ExprError::InvalidRegex { .. })));
}

#[test]
fn regex_roundtrip_via_display() {
    for s in ["name ~ '^foo'", "name ~* 'bar$'", "n ~ 'a\\.b'"] {
        let e1 = parse(s).unwrap();
        let s2 = format!("{e1}");
        let e2 = parse(&s2).unwrap_or_else(|err| panic!("reparse `{s2}` failed: {err}"));
        assert_eq!(e1, e2, "roundtrip mismatch for `{s}` -> `{s2}`");
    }
}

#[test]
fn roundtrip_via_display() {
    let inputs = [
        "ttype = 'forest' AND area >= 1000",
        "name LIKE 'foo%'",
        "kind IN ('a', 'b', 'c')",
        "NOT (a = 1 OR b = 2)",
        "name IS NOT NULL",
        "'with ''quote'' inside' = name",
        "a = 1 OR b = 2 OR c = 3",
        "a = 1 AND (b = 2 OR c = 3)",
    ];
    for s in inputs {
        let e1 = parse(s).unwrap();
        let s2 = format!("{e1}");
        let e2 = parse(&s2).unwrap_or_else(|err| panic!("reparse `{s2}` failed: {err}"));
        assert_eq!(e1, e2, "roundtrip mismatch for `{s}` -> `{s2}`");
    }
}

#[test]
fn parser_rejects_eq_null() {
    // `= NULL` / `!= NULL` are never-true in SQL; the parser steers users
    // to IS NULL / IS NOT NULL instead.
    assert!(matches!(parse("a = NULL"), Err(ExprError::Parse(_))));
    assert!(matches!(parse("a != NULL"), Err(ExprError::Parse(_))));
}

#[test]
fn eval_three_valued_with_null_attr() {
    // building Cmp(Eq, ident, Null) directly bypasses the parser; eval
    // still returns NULL per three-valued logic.
    let e = Expr::Cmp {
        op: CmpOp::Eq,
        lhs: Box::new(Expr::Ident("a".into())),
        rhs: Box::new(Expr::Literal(Literal::Null)),
    };
    let r = eval(&e, &attrs(&[("a", Literal::Int(1))])).unwrap();
    assert!(matches!(r, Literal::Null));
}

#[test]
fn eval_and_truth_table() {
    let a = attrs(&[
        ("t", Literal::Bool(true)),
        ("f", Literal::Bool(false)),
        ("n", Literal::Null),
    ]);
    // null AND true = null
    let e = parse("n = n AND t = t").unwrap();
    // n = n is null; t = t is true
    assert!(matches!(eval(&e, &a).unwrap(), Literal::Null));
    // null AND false = false
    let e = parse("n = n AND f = t").unwrap();
    assert_eq!(eval(&e, &a).unwrap(), Literal::Bool(false));
}

#[test]
fn eval_or_truth_table() {
    let a = attrs(&[
        ("t", Literal::Bool(true)),
        ("f", Literal::Bool(false)),
        ("n", Literal::Null),
    ]);
    // null OR true = true
    let e = parse("n = n OR t = t").unwrap();
    assert_eq!(eval(&e, &a).unwrap(), Literal::Bool(true));
    // null OR false = null
    let e = parse("n = n OR f = t").unwrap();
    assert!(matches!(eval(&e, &a).unwrap(), Literal::Null));
}

#[test]
fn eval_is_null_variants() {
    // missing ident → eval error, not "is null"
    let e = parse("missing IS NULL").unwrap();
    assert!(matches!(eval(&e, &attrs(&[])), Err(ExprError::UnknownIdent(_))));
    // explicit Null → IS NULL true
    let e = parse("x IS NULL").unwrap();
    assert_eq!(eval(&e, &attrs(&[("x", Literal::Null)])).unwrap(), Literal::Bool(true));
    // set value → IS NULL false
    assert_eq!(
        eval(&e, &attrs(&[("x", Literal::Int(7))])).unwrap(),
        Literal::Bool(false)
    );
}

#[test]
fn eval_like_wildcards() {
    let a = attrs(&[("s", Literal::String("foobar".into()))]);
    assert_eq!(eval(&parse("s LIKE 'foo%'").unwrap(), &a).unwrap(), Literal::Bool(true));
    assert_eq!(eval(&parse("s LIKE '%bar'").unwrap(), &a).unwrap(), Literal::Bool(true));
    assert_eq!(
        eval(&parse("s LIKE 'f__bar'").unwrap(), &a).unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        eval(&parse("s LIKE 'baz%'").unwrap(), &a).unwrap(),
        Literal::Bool(false)
    );
    assert_eq!(eval(&parse("s LIKE '%'").unwrap(), &a).unwrap(), Literal::Bool(true));
    assert_eq!(eval(&parse("s LIKE '_'").unwrap(), &a).unwrap(), Literal::Bool(false));
}

#[test]
fn eval_empty_in_list() {
    let e = parse("x IN ()").unwrap();
    assert_eq!(
        eval(&e, &attrs(&[("x", Literal::Int(1))])).unwrap(),
        Literal::Bool(false)
    );
}

#[test]
fn eval_in_match() {
    let e = parse("x IN (1, 2, 3)").unwrap();
    assert_eq!(
        eval(&e, &attrs(&[("x", Literal::Int(2))])).unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        eval(&e, &attrs(&[("x", Literal::Int(9))])).unwrap(),
        Literal::Bool(false)
    );
}

#[test]
fn eval_unknown_ident() {
    let e = parse("missing = 1").unwrap();
    assert!(matches!(eval(&e, &attrs(&[])), Err(ExprError::UnknownIdent(n)) if n == "missing"));
}

#[test]
fn parse_string_with_utf8_multibyte() {
    // the config explicitly uses 'Foreløbig'; byte-as-char would mangle 'ø'.
    let e = parse("status = 'Foreløbig'").unwrap();
    match e {
        Expr::Cmp { rhs, .. } => match *rhs {
            Expr::Literal(Literal::String(s)) => assert_eq!(s, "Foreløbig"),
            _ => panic!("expected string"),
        },
        _ => panic!("expected cmp"),
    }
}

#[test]
fn parse_rejects_deeply_nested_parens() {
    let s = format!("{}x{}", "(".repeat(100), ")".repeat(100));
    assert!(matches!(parse(&s), Err(ExprError::TooDeep { .. })));
}

#[test]
fn parse_rejects_deeply_nested_not() {
    let mut s = String::new();
    for _ in 0..100 {
        s.push_str("NOT ");
    }
    s.push_str("x = 1");
    assert!(matches!(parse(&s), Err(ExprError::TooDeep { .. })));
}

#[test]
fn parse_rejects_non_finite_float() {
    // tokenizer never produces NaN literally (no 'NaN' keyword), but
    // overflow into Inf during parse must be rejected.
    assert!(matches!(parse("x = 1e400"), Err(ExprError::Parse(_))));
}

#[test]
fn float_display_roundtrips_large_value() {
    // 1e20 must format with a decimal point or exponent so reparse stays Float.
    let lit = Literal::Float(1e20);
    let s = format!("{lit}");
    // must contain '.' or 'e' so reparse stays Float
    assert!(s.contains('.') || s.contains('e') || s.contains('E'), "got {s}");
    let e = parse(&format!("x = {s}")).unwrap();
    match e {
        Expr::Cmp { rhs, .. } => match *rhs {
            Expr::Literal(Literal::Float(_)) => {}
            other => panic!("expected Float, got {other:?}"),
        },
        _ => panic!("expected cmp"),
    }
}

#[test]
fn eval_int_float_promotion() {
    let e = parse("x >= 10").unwrap();
    assert_eq!(
        eval(&e, &attrs(&[("x", Literal::Float(10.5))])).unwrap(),
        Literal::Bool(true)
    );
}

// --- ValueExpr -----------------------------------------------------------

#[test]
fn value_parse_literal() {
    assert_eq!(parse_value("42").unwrap(), ValueExpr::Literal(Literal::Int(42)));
    assert_eq!(
        parse_value("'hello'").unwrap(),
        ValueExpr::Literal(Literal::String("hello".into()))
    );
}

#[test]
fn value_parse_ident() {
    assert_eq!(
        parse_value("population").unwrap(),
        ValueExpr::Ident("population".into())
    );
}

#[test]
fn value_parse_categorize() {
    let e = parse_value("categorize(pop, 1000, 'small', 10000, 'medium', 'large')").unwrap();
    match e {
        ValueExpr::Categorize { breaks, default, .. } => {
            assert_eq!(breaks.len(), 2);
            assert_eq!(default, Literal::String("large".into()));
        }
        _ => panic!("expected Categorize"),
    }
}

#[test]
fn value_parse_categorize_rejects_descending_thresholds() {
    let err = parse_value("categorize(p, 10, 'a', 5, 'b', 'c')").unwrap_err();
    assert!(matches!(err, ExprError::Parse(_)));
}

#[test]
fn value_parse_categorize_rejects_wrong_arity() {
    // missing default + breaks
    assert!(parse_value("categorize(p, 10)").is_err());
    // odd arg count -> threshold without a matching output
    assert!(parse_value("categorize(p, 10, 'a', 'b', 20)").is_err());
}

#[test]
fn value_parse_interpolate_linear() {
    let e = parse_value("interpolate(p, linear, 0, 0.0, 100, 1.0)").unwrap();
    match e {
        ValueExpr::Interpolate { mode, stops, .. } => {
            assert_eq!(mode, InterpolateMode::Linear);
            assert_eq!(stops.len(), 2);
        }
        _ => panic!("expected Interpolate"),
    }
}

#[test]
fn value_parse_interpolate_rejects_unknown_mode() {
    assert!(parse_value("interpolate(p, sigmoid, 0, 0.0, 1, 1.0)").is_err());
}

#[test]
fn value_parse_recode() {
    let e = parse_value("recode(kind, 'a', 1, 'b', 2, 0)").unwrap();
    match e {
        ValueExpr::Recode { cases, default, .. } => {
            assert_eq!(cases.len(), 2);
            assert_eq!(default, Literal::Int(0));
        }
        _ => panic!("expected Recode"),
    }
}

#[test]
fn value_eval_categorize_picks_first_matching_break() {
    let e = parse_value("categorize(pop, 1000, 'small', 10000, 'medium', 'large')").unwrap();
    let pop = |n: i64| attrs(&[("pop", Literal::Int(n))]);
    assert_eq!(eval_value(&e, &pop(500)).unwrap(), Literal::String("small".into()));
    assert_eq!(eval_value(&e, &pop(5000)).unwrap(), Literal::String("medium".into()));
    assert_eq!(eval_value(&e, &pop(100_000)).unwrap(), Literal::String("large".into()));
}

#[test]
fn value_eval_categorize_null_input_returns_default() {
    let e = parse_value("categorize(pop, 1000, 'small', 'large')").unwrap();
    assert_eq!(
        eval_value(&e, &attrs(&[("pop", Literal::Null)])).unwrap(),
        Literal::String("large".into())
    );
}

#[test]
fn value_eval_interpolate_linear_midpoint() {
    // s=[0,100], o=[0,10] -> v=50 -> 5.0 linear.
    let e = parse_value("interpolate(p, linear, 0, 0.0, 100, 10.0)").unwrap();
    let got = eval_value(&e, &attrs(&[("p", Literal::Float(50.0))])).unwrap();
    match got {
        Literal::Float(f) => assert!((f - 5.0).abs() < 1e-9, "got {f}"),
        _ => panic!("expected Float"),
    }
}

#[test]
fn value_eval_interpolate_clamps_outside_stops() {
    let e = parse_value("interpolate(p, linear, 10, 1.0, 20, 2.0)").unwrap();
    // v below range -> first output
    assert_eq!(
        eval_value(&e, &attrs(&[("p", Literal::Float(0.0))])).unwrap(),
        Literal::Float(1.0)
    );
    // v above range -> last output
    assert_eq!(
        eval_value(&e, &attrs(&[("p", Literal::Float(99.0))])).unwrap(),
        Literal::Float(2.0)
    );
}

#[test]
fn value_eval_interpolate_cubic_smoothstep_endpoints() {
    // smoothstep(0)=0, smoothstep(1)=1; check endpoints are exact.
    let e = parse_value("interpolate(p, cubic, 0, 0.0, 1, 10.0)").unwrap();
    assert_eq!(
        eval_value(&e, &attrs(&[("p", Literal::Float(0.0))])).unwrap(),
        Literal::Float(0.0)
    );
    assert_eq!(
        eval_value(&e, &attrs(&[("p", Literal::Float(1.0))])).unwrap(),
        Literal::Float(10.0)
    );
    // midpoint: smoothstep(0.5) = 0.5; linear and cubic agree there.
    match eval_value(&e, &attrs(&[("p", Literal::Float(0.5))])).unwrap() {
        Literal::Float(f) => assert!((f - 5.0).abs() < 1e-9),
        _ => panic!("expected Float"),
    }
}

#[test]
fn value_eval_recode_first_match_wins() {
    let e = parse_value("recode(kind, 'tree', 1, 'shrub', 2, 0)").unwrap();
    assert_eq!(
        eval_value(&e, &attrs(&[("kind", Literal::String("tree".into()))])).unwrap(),
        Literal::Int(1)
    );
    assert_eq!(
        eval_value(&e, &attrs(&[("kind", Literal::String("shrub".into()))])).unwrap(),
        Literal::Int(2)
    );
    assert_eq!(
        eval_value(&e, &attrs(&[("kind", Literal::String("rock".into()))])).unwrap(),
        Literal::Int(0)
    );
}

#[test]
fn value_eval_missing_ident_is_null_propagating() {
    // unknown ident in ValueExpr resolves to Null and falls through to
    // default-friendly behaviour (recode: default; categorize: default;
    // interpolate: first output).
    let e = parse_value("categorize(missing, 1, 'a', 'b')").unwrap();
    assert_eq!(eval_value(&e, &attrs(&[])).unwrap(), Literal::String("b".into()));
}

#[test]
fn eval_spatial_predicate_is_not_implemented() {
    let e = Expr::SpatialPred {
        op: crate::SpatialOp::Intersects,
        lhs: crate::GeometryRef::AttrGeom,
        rhs: crate::GeomExpr::Lit(crate::GeometryLit::Bbox {
            coords: [0.0, 0.0, 1.0, 1.0],
            crs: String::new(),
        }),
        distance: None,
    };
    let r = eval(&e, &attrs(&[]));
    assert!(matches!(
        r,
        Err(ExprError::NotImplemented {
            what: "spatial predicate"
        })
    ));
}

#[test]
fn geom_expr_lookup_registers_geom_from_wkt_and_centroid() {
    // both primitives must resolve through the geometry registry so spatial
    // call sites can name them.
    assert!(crate::functions::lookup_geom("geomFromWkt").is_some());
    assert!(crate::functions::lookup_geom("centroid").is_some());
    assert!(crate::functions::lookup_geom("nope").is_none());
}

#[test]
fn spatial_pred_accepts_geom_from_wkt_call_ast() {
    // ast-only construction of `S_INTERSECTS(geom, geomFromWkt('POINT(0 0)'))`.
    // parser support lands in ticket #152; this test confirms the ast shape
    // round-trips through Display without losing information.
    let e = Expr::SpatialPred {
        op: crate::SpatialOp::Intersects,
        lhs: crate::GeometryRef::AttrGeom,
        rhs: crate::GeomExpr::Call {
            name: "geomfromwkt".into(),
            args: vec![crate::GeomArg::Scalar(Expr::Literal(Literal::String(
                "POINT(0 0)".into(),
            )))],
        },
        distance: None,
    };
    let s = format!("{e}");
    assert!(s.contains("S_INTERSECTS"));
    assert!(s.contains("geomfromwkt"));
    assert!(s.contains("'POINT(0 0)'"));
    // eval is still NotImplemented; only sql lowering executes spatial preds.
    assert!(matches!(eval(&e, &attrs(&[])), Err(ExprError::NotImplemented { .. })));
}

#[test]
fn spatial_pred_accepts_centroid_call_ast() {
    let e = Expr::SpatialPred {
        op: crate::SpatialOp::Intersects,
        lhs: crate::GeometryRef::AttrGeom,
        rhs: crate::GeomExpr::Call {
            name: "centroid".into(),
            args: vec![crate::GeomArg::Geom(crate::GeomExpr::AttrGeom)],
        },
        distance: None,
    };
    let s = format!("{e}");
    assert!(s.contains("S_INTERSECTS(geom, centroid(geom))"), "got: {s}");
}

#[test]
fn parse_accepts_cql2_spatial_call_intersects_with_bbox() {
    // native `parse` now delegates spatial-call syntax to the cql2 parser,
    // so a bare `S_INTERSECTS(...)` in a when: string works without routing
    // through the cql2 seam.
    let e = parse("S_INTERSECTS(geom, BBOX(0, 0, 1, 1))").unwrap();
    match e {
        Expr::SpatialPred {
            op: crate::SpatialOp::Intersects,
            rhs: crate::GeomExpr::Lit(crate::GeometryLit::Bbox { coords, .. }),
            ..
        } => assert_eq!(coords, [0.0, 0.0, 1.0, 1.0]),
        other => panic!("expected SpatialPred Intersects, got {other:?}"),
    }
}

#[test]
fn parse_accepts_cql2_spatial_call_within_with_wkt() {
    let e = parse("S_WITHIN(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))").unwrap();
    match e {
        Expr::SpatialPred {
            op: crate::SpatialOp::Within,
            rhs: crate::GeomExpr::Lit(crate::GeometryLit::Wkt(s)),
            ..
        } => assert!(s.starts_with("POLYGON"), "wkt: {s}"),
        other => panic!("expected SpatialPred Within, got {other:?}"),
    }
}

#[test]
fn parse_spatial_call_inside_logical_expression() {
    // spatial predicates compose with the rest of the grammar.
    let e = parse("status = 'active' AND S_INTERSECTS(geom, BBOX(0, 0, 1, 1))").unwrap();
    match e {
        Expr::Logic { op: LogicOp::And, args } => {
            assert_eq!(args.len(), 2);
            assert!(matches!(args[1], Expr::SpatialPred { .. }));
        }
        other => panic!("expected AND, got {other:?}"),
    }
}

#[test]
fn parse_rejects_spatial_call_without_close_paren() {
    assert!(matches!(
        parse("S_INTERSECTS(geom, BBOX(0, 0, 1, 1)"),
        Err(ExprError::Parse(_))
    ));
}

#[test]
fn parse_accepts_s_dwithin_with_distance_and_units() {
    let e = parse("S_DWITHIN(geom, POINT(10 55), 100.0, 'meters')").unwrap();
    match e {
        Expr::SpatialPred {
            op: crate::SpatialOp::DWithin,
            distance: Some(d),
            ..
        } => {
            assert!((d.value - 100.0).abs() < 1e-9);
            assert_eq!(d.units, "meters");
        }
        other => panic!("expected DWithin SpatialPred, got {other:?}"),
    }
}

#[test]
fn parse_accepts_s_beyond_with_bare_distance() {
    let e = parse("S_BEYOND(geom, POINT(0 0), 50)").unwrap();
    match e {
        Expr::SpatialPred {
            op: crate::SpatialOp::Beyond,
            distance: Some(d),
            ..
        } => {
            assert!((d.value - 50.0).abs() < 1e-9);
            assert!(d.units.is_empty());
        }
        other => panic!("expected Beyond SpatialPred, got {other:?}"),
    }
}

#[test]
fn parse_rejects_s_dwithin_without_distance() {
    // missing the distance term entirely is a parse error.
    assert!(matches!(parse("S_DWITHIN(geom, POINT(0 0))"), Err(ExprError::Parse(_))));
}

#[test]
fn spatial_op_needs_distance_matches_expected() {
    assert!(crate::SpatialOp::DWithin.needs_distance());
    assert!(crate::SpatialOp::Beyond.needs_distance());
    assert!(!crate::SpatialOp::Intersects.needs_distance());
}

#[test]
fn dwithin_round_trips_through_display() {
    let e = parse("S_DWITHIN(geom, POINT(10 55), 100.0, 'meters')").unwrap();
    let s = format!("{e}");
    let e2 = parse(&s).unwrap();
    assert_eq!(e, e2, "round-trip mismatch: `{s}`");
}

#[test]
fn eval_temporal_predicate_is_not_implemented() {
    let e = Expr::TemporalPred {
        op: crate::TemporalOp::TDuring,
        lhs: crate::TemporalRef::AttrTime("observed".into()),
        rhs: crate::TemporalLit::Instant("2025-01-01".into()),
    };
    let r = eval(&e, &attrs(&[]));
    assert!(matches!(
        r,
        Err(ExprError::NotImplemented {
            what: "temporal predicate"
        })
    ));
}
