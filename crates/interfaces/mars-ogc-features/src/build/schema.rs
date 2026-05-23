//! Build `/collections/{id}/schema` feature-property JSON Schema.

use std::collections::BTreeMap;

use mars_config::{Config, Layer};
use mars_types::Manifest;
use serde_json::{Value, json};

use crate::build::queryables::collect_attribute_typing;
use crate::build::schema_type::json_schema_for;
use crate::dto::queryables::QUERYABLES_DIALECT_URI;
use crate::dto::schema::FeatureSchema;

/// Build the feature schema document for `collection_id`. Returns `None`
/// when the collection is absent or raster-only.
#[must_use]
pub fn build_schema_json(cfg: &Config, manifest: &Manifest, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !is_vector_layer(layer) {
        return None;
    }
    let mut properties: BTreeMap<String, Value> = BTreeMap::new();
    properties.insert("type".to_owned(), json!({ "type": "string", "const": "Feature" }));
    properties.insert("id".to_owned(), json!({ "type": ["integer", "string"] }));
    properties.insert(
        "geometry".to_owned(),
        json!({ "$ref": "https://geojson.org/schema/Geometry.json" }),
    );
    let mut prop_inner: BTreeMap<String, Value> = BTreeMap::new();
    for (name, hint, nullable) in collect_attribute_typing(layer, manifest) {
        prop_inner.insert(name, json_schema_for(hint, nullable));
    }
    properties.insert(
        "properties".to_owned(),
        json!({
            "type": "object",
            "properties": prop_inner,
        }),
    );
    let s = FeatureSchema {
        schema: QUERYABLES_DIALECT_URI.to_owned(),
        id: format!("{base_url}/collections/{}/schema", layer.name.as_str()),
        type_: "object".to_owned(),
        title: format!("Feature schema for {}", layer.name.as_str()),
        properties,
        required: vec!["type".to_owned(), "geometry".to_owned(), "properties".to_owned()],
    };
    Some(serde_json::to_value(s).unwrap_or(Value::Null))
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}
