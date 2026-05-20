#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use serde_json::json;

#[test]
fn primitives_render_canonically() {
    let mut out = String::new();
    emit_value(&mut out, &json!(42), 0);
    assert_eq!(out, "42");

    let mut out = String::new();
    emit_value(&mut out, &json!(true), 0);
    assert_eq!(out, "true");

    let mut out = String::new();
    emit_value(&mut out, &json!("hello"), 0);
    assert_eq!(out, "\"hello\"");
}

#[test]
fn strings_with_special_chars_are_escaped() {
    let mut out = String::new();
    emit_value(&mut out, &json!("a\"b\\c\nd"), 0);
    assert_eq!(out, "\"a\\\"b\\\\c\\nd\"");
}

#[test]
fn null_top_level_fields_dropped() {
    let body = emit_struct_body(&json!({"a": null, "b": 1}), 0);
    assert_eq!(body, "b: 1\n");
}

#[test]
fn null_nested_fields_dropped() {
    let mut out = String::new();
    emit_value(&mut out, &json!({"a": null, "b": 1}), 0);
    assert_eq!(out, "{\n  b: 1\n}");
}

#[test]
fn empty_object_renders_braces() {
    let mut out = String::new();
    emit_value(&mut out, &json!({}), 0);
    assert_eq!(out, "{}");

    // an object whose every entry is null collapses to `{}` after the filter.
    let mut out = String::new();
    emit_value(&mut out, &json!({"a": null}), 0);
    assert_eq!(out, "{}");
}

#[test]
fn empty_array_renders_brackets() {
    let mut out = String::new();
    emit_value(&mut out, &json!([]), 0);
    assert_eq!(out, "[]");
}

#[test]
fn non_identifier_keys_get_quoted() {
    let body = emit_struct_body(&json!({"image/png": 1, "a-b": 2, "ok": 3}), 0);
    assert!(body.contains("\"image/png\": 1"));
    assert!(body.contains("\"a-b\": 2"));
    assert!(body.contains("ok: 3"));
}

#[test]
fn cue_keyword_keys_get_quoted() {
    let body = emit_struct_body(&json!({"package": 1, "for": 2, "let": 3}), 0);
    assert!(body.contains("\"package\": 1"));
    assert!(body.contains("\"for\": 2"));
    assert!(body.contains("\"let\": 3"));
}

#[test]
fn nested_structures_indent_two_spaces() {
    let body = emit_struct_body(&json!({"a": {"b": [1, 2]}}), 0);
    assert_eq!(body, "a: {\n  b: [\n    1,\n    2,\n  ]\n}\n");
}
