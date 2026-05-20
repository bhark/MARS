#![allow(clippy::unwrap_used, clippy::panic)]

use serde_json::{Value, json};

use super::*;

#[test]
fn substitutes_string_scalar() {
    // PATH is virtually guaranteed to exist
    let mut v: Value = json!("path=${PATH}");
    substitute_value(&mut v).unwrap();
    let s = v.as_str().unwrap();
    assert!(!s.contains("${PATH}"));
}

#[test]
fn default_fallback_when_unset() {
    let mut v: Value = json!("val=${MARS_TEST_JSON_UNSET:-fallback}");
    substitute_value(&mut v).unwrap();
    assert_eq!(v.as_str().unwrap(), "val=fallback");
}

#[test]
fn missing_var_errors() {
    let mut v: Value = json!("val=${MARS_TEST_JSON_UNSET_NO_DEFAULT}");
    let err = substitute_value(&mut v).unwrap_err();
    assert!(matches!(err, ConfigError::EnvMissing(name) if name == "MARS_TEST_JSON_UNSET_NO_DEFAULT"));
}

#[test]
fn double_dollar_escapes_to_literal() {
    let mut v: Value = json!("cost is $$5");
    substitute_value(&mut v).unwrap();
    assert_eq!(v.as_str().unwrap(), "cost is $5");
}

#[test]
fn rejects_nested_defaults() {
    let mut v: Value = json!("val=${A:-${B:-x}}");
    let err = substitute_value(&mut v).unwrap_err();
    assert!(err.to_string().contains("nested"));
}

#[test]
fn recurses_into_arrays() {
    let mut v: Value = json!(["a=${MARS_TEST_JSON_A:-one}", "b=${MARS_TEST_JSON_B:-two}"]);
    substitute_value(&mut v).unwrap();
    let arr = v.as_array().unwrap();
    assert_eq!(arr[0].as_str().unwrap(), "a=one");
    assert_eq!(arr[1].as_str().unwrap(), "b=two");
}

#[test]
fn recurses_into_objects() {
    let mut v: Value = json!({
        "dsn": "postgres://${MARS_TEST_JSON_USER:-anon}@host/db",
        "nested": {
            "token": "${MARS_TEST_JSON_TOK:-secret}"
        }
    });
    substitute_value(&mut v).unwrap();
    assert_eq!(v["dsn"].as_str().unwrap(), "postgres://anon@host/db");
    assert_eq!(v["nested"]["token"].as_str().unwrap(), "secret");
}

#[test]
fn keys_are_not_substituted_and_error_if_token_present() {
    let mut v: Value = serde_json::from_str(r#"{"${MARS_TEST_JSON_KEY:-foo}": "bar"}"#).unwrap();
    let err = substitute_value(&mut v).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(msg) if msg.contains("object keys")));
}

#[test]
fn embedded_newline_in_env_value_rejected() {
    // emulate via a default carrying a newline; same code path as a real env var
    let mut v: Value = json!("val=${MARS_TEST_JSON_NL:-foo\nbar}");
    let err = substitute_value(&mut v).unwrap_err();
    assert!(err.to_string().contains("newline"));
}

#[test]
fn embedded_tab_in_env_value_rejected() {
    let mut v: Value = json!("val=${MARS_TEST_JSON_TAB:-foo\tbar}");
    let err = substitute_value(&mut v).unwrap_err();
    assert!(err.to_string().contains("tab"));
}

#[test]
fn non_string_scalars_passthrough() {
    let mut v: Value = json!({
        "n": 42,
        "b": true,
        "z": null,
        "f": 1.5
    });
    substitute_value(&mut v).unwrap();
    assert_eq!(v["n"], json!(42));
    assert_eq!(v["b"], json!(true));
    assert_eq!(v["z"], json!(null));
    assert_eq!(v["f"], json!(1.5));
}

#[test]
fn multiple_tokens_in_one_scalar() {
    let mut v: Value = json!("a=${MARS_TEST_JSON_X:-1} b=${MARS_TEST_JSON_Y:-2}");
    substitute_value(&mut v).unwrap();
    assert_eq!(v.as_str().unwrap(), "a=1 b=2");
}

#[test]
fn double_dollar_does_not_trigger_nested_check() {
    let mut v: Value = json!("a=$${BAR:-x}");
    substitute_value(&mut v).unwrap();
    assert_eq!(v.as_str().unwrap(), "a=${BAR:-x}");
}
