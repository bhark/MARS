//! Build `/collections/{id}/queryables` JSON Schema descriptors. Shared by
//! OGC API - Features (Part 3) and OGC API - Tiles (queryables conformance
//! class) so both protocols advertise an identical filterable-attribute set
//! sourced from the same binding metadata.
//!
//! `json_schema_for` and `collect_attribute_typing` are public so the
//! Features `schema` endpoint can emit identical per-attribute typing.

use std::collections::{BTreeMap, BTreeSet};

use mars_config::{Config, Layer};
use mars_types::{AttrSchema, AttrTypeHint, BindingMetadata, Manifest};
use serde_json::{Value, json};

use crate::dto::queryables::{QUERYABLES_DIALECT_URI, Queryables};

/// Build the queryables document for `collection_id`. Returns `None` when
/// the collection is absent or raster-only (handlers translate to 404).
#[must_use]
pub fn build_queryables_json(cfg: &Config, manifest: &Manifest, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !is_vector_layer(layer) {
        return None;
    }
    let mut properties: BTreeMap<String, Value> = BTreeMap::new();
    for (name, hint, nullable) in collect_attribute_typing(layer, manifest) {
        let mut schema = json_schema_for(hint, nullable);
        if let Value::Object(map) = &mut schema {
            map.insert("title".to_owned(), json!(name));
        }
        properties.insert(name, schema);
    }
    // canonical geometry queryable; ogc 21-065 requires it to be advertised
    // so spatial cql2 predicates can use the implicit attribute geometry.
    properties.insert(
        "geometry".to_owned(),
        json!({
            "title": "geometry",
            "$ref": "https://geojson.org/schema/Geometry.json",
        }),
    );
    let q = Queryables {
        schema: QUERYABLES_DIALECT_URI.to_owned(),
        id: format!("{base_url}/collections/{}/queryables", layer.name.as_str()),
        type_: "object".to_owned(),
        title: format!("Queryables for {}", layer.name.as_str()),
        properties,
    };
    Some(serde_json::to_value(q).unwrap_or(Value::Null))
}

/// merge per-binding `attribute_schemas` from the manifest with the layer's
/// configured attribute list. config order wins; first hint-bearing match
/// across bindings supplies the type and nullability.
#[must_use]
pub fn collect_attribute_typing(layer: &Layer, manifest: &Manifest) -> Vec<(String, AttrTypeHint, bool)> {
    let manifest_schemas = manifest_schemas_for_layer(layer, manifest);
    let mut seen = BTreeSet::new();
    let mut out: Vec<(String, AttrTypeHint, bool)> = Vec::new();
    for binding in &layer.sources {
        for name in &binding.attributes {
            if !seen.insert(name.clone()) {
                continue;
            }
            let (hint, nullable) = manifest_schemas
                .iter()
                .find(|s| s.name == *name)
                .map(|s| (s.type_hint, s.nullable))
                .unwrap_or((AttrTypeHint::Unknown, true));
            out.push((name.clone(), hint, nullable));
        }
    }
    out
}

/// build a json schema fragment for one attribute. `nullable` widens
/// `type` into a `[t, "null"]` array; for `Unknown` it is ignored because
/// the emitter has no base type to extend. shared by `queryables` and the
/// Features `schema` endpoint so both emit identical per-attribute typing.
#[must_use]
pub fn json_schema_for(hint: AttrTypeHint, nullable: bool) -> Value {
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

fn manifest_schemas_for_layer<'m>(layer: &Layer, manifest: &'m Manifest) -> Vec<&'m AttrSchema> {
    let mut acc: Vec<&AttrSchema> = Vec::new();
    for sb in &layer.sources {
        let descriptor = sb.source_descriptor();
        for bm in manifest
            .bindings
            .iter()
            .filter(|b| binding_matches(b.source_table.as_str(), &descriptor))
        {
            extend_unique(&mut acc, bm);
        }
    }
    acc
}

fn extend_unique<'m>(acc: &mut Vec<&'m AttrSchema>, bm: &'m BindingMetadata) {
    for s in &bm.attribute_schemas {
        if !acc.iter().any(|prev| prev.name == s.name) {
            acc.push(s);
        }
    }
}

fn binding_matches(manifest_table: &str, descriptor: &str) -> bool {
    manifest_table == descriptor || manifest_table.contains(descriptor) || descriptor.contains(manifest_table)
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}
