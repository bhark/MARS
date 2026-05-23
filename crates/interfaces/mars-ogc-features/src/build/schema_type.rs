//! map `AttrTypeHint` + nullability to a JSON Schema `type` fragment.
//!
//! shared by `queryables` and `schema` so both endpoints emit identical
//! per-attribute typing. `Unknown` collapses to `{}` (no constraint) since
//! the adapter has no opinion on the column's value domain.

use mars_types::AttrTypeHint;
use serde_json::{Value, json};

/// build a json schema fragment for one attribute. `nullable` widens
/// `type` into a `[t, "null"]` array; for `Unknown` it is ignored because
/// the emitter has no base type to extend.
#[must_use]
pub(super) fn json_schema_for(hint: AttrTypeHint, nullable: bool) -> Value {
    match hint {
        AttrTypeHint::Bool => with_nullable("boolean", nullable, None, None),
        AttrTypeHint::Int => with_nullable("integer", nullable, None, None),
        AttrTypeHint::Float => with_nullable("number", nullable, None, None),
        AttrTypeHint::String => with_nullable("string", nullable, None, None),
        AttrTypeHint::Bytes => with_nullable("string", nullable, None, Some(("contentEncoding", "base64"))),
        AttrTypeHint::Timestamp => with_nullable("string", nullable, Some("date-time"), None),
        AttrTypeHint::Date => with_nullable("string", nullable, Some("date"), None),
        AttrTypeHint::Uuid => with_nullable("string", nullable, Some("uuid"), None),
        AttrTypeHint::Unknown => json!({}),
    }
}

fn with_nullable(base: &str, nullable: bool, format: Option<&str>, extra: Option<(&str, &str)>) -> Value {
    let type_field = if nullable { json!([base, "null"]) } else { json!(base) };
    let mut obj = serde_json::Map::new();
    obj.insert("type".to_owned(), type_field);
    if let Some(fmt) = format {
        obj.insert("format".to_owned(), json!(fmt));
    }
    if let Some((k, v)) = extra {
        obj.insert(k.to_owned(), json!(v));
    }
    Value::Object(obj)
}
