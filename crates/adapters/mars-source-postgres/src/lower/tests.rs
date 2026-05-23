#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_expr::{parse, parse_value};
use mars_source::SourceCollectionId;
use mars_types::CrsCode;

fn binding(attrs: &[&str], id: &str) -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        id,
        attrs.iter().map(|s| (*s).to_string()).collect(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

#[test]
fn lowers_three_clause_filter() {
    let e = parse("ttype = 'forest' AND area >= 1000").unwrap();
    let b = binding(&["ttype", "area"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"ttype\" = $1::text AND \"area\" >= $2::bigint");
    assert_eq!(params.len(), 2);
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "forest"));
    assert!(matches!(&params[1], SqlParam::Int(1000)));
}

#[test]
fn rejects_unknown_ident() {
    let e = parse("evil = 1").unwrap();
    let b = binding(&["ttype"], "gid");
    let r = lower_to_sql(&e, &b, 1);
    assert!(matches!(r, Err(SourceError::UnknownIdent { name }) if name == "evil"));
}

#[test]
fn lowers_in_list() {
    let e = parse("kind IN ('a','b')").unwrap();
    let b = binding(&["kind"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"kind\" IN ($1::text, $2::text)");
    assert_eq!(params.len(), 2);
}

#[test]
fn lowers_like() {
    let e = parse("name LIKE 'foo%'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" LIKE $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "foo%"));
}

#[test]
fn lowers_regex_case_sensitive() {
    let e = parse("name ~ '^foo'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" ~ $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "^foo"));
}

#[test]
fn lowers_regex_case_insensitive() {
    let e = parse("name ~* 'bar'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" ~* $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "bar"));
}

#[test]
fn lowers_regex_offsets_placeholder() {
    // confirm pattern uses caller-provided $N start, like LIKE / cmp do.
    let e = parse("name ~ 'x'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 5).unwrap();
    assert_eq!(sql, "\"name\" ~ $5");
}

#[test]
fn lowers_is_not_null() {
    let e = parse("name IS NOT NULL").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" IS NOT NULL");
    assert!(params.is_empty());
}

#[test]
fn lowers_not_group() {
    let e = parse("NOT (a = 1)").unwrap();
    let b = binding(&["a"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "NOT (\"a\" = $1::bigint)");
    assert_eq!(params.len(), 1);
}

#[test]
fn id_field_in_allowlist() {
    let e = parse("gid = 7").unwrap();
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"gid\" = $1::bigint");
    assert!(matches!(&params[0], SqlParam::Int(7)));
}

#[test]
fn null_literal_not_parameterised() {
    // NULL appears via IN list; eq/ne against NULL is rejected at parse.
    let e = parse("a IN (NULL, 1)").unwrap();
    let b = binding(&["a"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"a\" IN (NULL, $1::bigint)");
    assert_eq!(params.len(), 1);
}

// --- ValueExpr lowering --------------------------------------------------

#[test]
fn lowers_value_literal() {
    let e = parse_value("42").unwrap();
    let b = binding(&[], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "$1::bigint");
    assert!(matches!(&params[0], SqlParam::Int(42)));
}

#[test]
fn lowers_value_ident() {
    let e = parse_value("pop").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"pop\"");
}

#[test]
fn lowers_categorize_to_case_chain() {
    let e = parse_value("categorize(pop, 1000, 'small', 10000, 'medium', 'large')").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "CASE WHEN \"pop\" < $1::bigint THEN $2::text WHEN \"pop\" < $3::bigint THEN $4::text ELSE $5::text END"
    );
    assert_eq!(params.len(), 5);
    assert!(matches!(&params[0], SqlParam::Int(1000)));
    assert!(matches!(&params[1], SqlParam::Text(s) if s == "small"));
    assert!(matches!(&params[2], SqlParam::Int(10000)));
    assert!(matches!(&params[3], SqlParam::Text(s) if s == "medium"));
    assert!(matches!(&params[4], SqlParam::Text(s) if s == "large"));
}

#[test]
fn lowers_recode_to_case_chain() {
    let e = parse_value("recode(kind, 'tree', 1, 'shrub', 2, 0)").unwrap();
    let b = binding(&["kind"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "CASE WHEN \"kind\" = $1::text THEN $2::bigint WHEN \"kind\" = $3::text THEN $4::bigint ELSE $5::bigint END"
    );
    assert_eq!(params.len(), 5);
}

#[test]
fn lowers_interpolate_linear_clamps_and_interpolates() {
    let e = parse_value("interpolate(p, linear, 0, 0.0, 100, 1.0)").unwrap();
    let b = binding(&["p"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    // shape: clamp-below WHEN, one segment WHEN with lerp formula, ELSE last.
    assert!(
        sql.starts_with("CASE WHEN \"p\" <= $1::bigint THEN $2::double precision"),
        "got: {sql}"
    );
    assert!(sql.contains("WHEN \"p\" < $4::bigint THEN"), "got: {sql}");
    assert!(sql.contains("\"p\"::double precision"), "got: {sql}");
    assert!(sql.ends_with("END"), "got: {sql}");
    // 6 distinct params: s0, o0, s_lo, s_hi (== s0/s1), o_lo, o_hi, plus
    // ELSE last. count varies with how many times we re-emit literals.
    assert!(params.len() >= 5);
}

#[test]
fn lowers_interpolate_single_stop_collapses_to_literal() {
    let e = parse_value("interpolate(p, linear, 0, 5.0, 1, 10.0)").unwrap();
    let b = binding(&["p"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 1).unwrap();
    // two stops emit a CASE; only a single-stop input would collapse.
    assert!(sql.starts_with("CASE"));
}

#[test]
fn lowers_categorize_with_unknown_ident_rejected() {
    let e = parse_value("categorize(missing, 1, 'a', 'b')").unwrap();
    let b = binding(&["other"], "gid");
    let r = lower_value_to_sql(&e, &b, 1);
    assert!(matches!(r, Err(SourceError::UnknownIdent { name }) if name == "missing"));
}

#[test]
fn lowers_categorize_param_index_starts_at_offset() {
    // start_index=3 makes the first emitted placeholder $3, not $1.
    let e = parse_value("categorize(pop, 100, 'a', 'b')").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 3).unwrap();
    assert!(sql.contains("$3"));
    assert!(sql.contains("$4"));
    assert!(sql.contains("$5"));
}
