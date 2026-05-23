//! Feature-property JSON Schema (`/collections/{id}/schema`). Describes the
//! shape of a Feature's `properties` object so clients can hydrate strongly
//! typed models without DescribeFeatureType.
//!
//! Same phase-1 limitation as `queryables`: per-attribute SQL type info is
//! not yet tracked on `BindingMetadata`, so attribute types fall back to
//! `string`. Geometry is described with the GeoJSON geometry alias.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

/// Feature schema document.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeatureSchema {
    #[serde(rename = "$schema")]
    pub schema: String,
    #[serde(rename = "$id")]
    pub id: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub title: String,
    /// JSON-Schema for a single feature: properties + geometry + id.
    pub properties: BTreeMap<String, Value>,
    /// Names from `properties` the client should assume present.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
}
