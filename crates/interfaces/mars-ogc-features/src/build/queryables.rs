//! Build `/collections/{id}/queryables` JSON Schema descriptors.
//!
//! Phase 1: every attribute is emitted as `{"type": "string"}` because
//! `BindingMetadata` does not yet carry per-attribute SQL types. The
//! emitter is structured so the type lift is local once attribute metadata
//! lands on the manifest.

use std::collections::BTreeMap;

use mars_config::{Config, Layer};
use serde_json::{Value, json};

use crate::dto::queryables::{QUERYABLES_DIALECT_URI, Queryables};

/// Build the queryables document for `collection_id`. Returns `None` when
/// the collection is absent or raster-only (handlers translate to 404).
#[must_use]
pub fn build_queryables_json(cfg: &Config, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !is_vector_layer(layer) {
        return None;
    }
    let mut properties: BTreeMap<String, Value> = BTreeMap::new();
    for attr in collect_attribute_names(layer) {
        properties.insert(
            attr.clone(),
            json!({
                "title": attr,
                "type": "string",
            }),
        );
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

fn collect_attribute_names(layer: &Layer) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for binding in &layer.sources {
        for a in &binding.attributes {
            if seen.insert(a.clone()) {
                out.push(a.clone());
            }
        }
    }
    out
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}
