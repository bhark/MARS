//! Queryables descriptor (OGC API - Features Part 3 §6, reused by OGC API -
//! Tiles for the queryables conformance class). JSON Schema Draft 2019-09
//! document describing the property names usable on the `filter=` and bare
//! `?<prop>=<value>` short-circuit forms.
//!
//! Emit shape (per OGC 21-065 §6.4):
//! ```json
//! {
//!   "$schema": "https://json-schema.org/draft/2019-09/schema",
//!   "$id": "https://host/.../collections/{id}/queryables",
//!   "type": "object",
//!   "title": "Queryables for {id}",
//!   "properties": {
//!     "<name>": { "title": "...", "type": "string" }
//!   }
//! }
//! ```

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

/// Top-level queryables descriptor.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Queryables {
    /// JSON Schema dialect URI. Hardcoded to Draft 2019-09 to match the
    /// OGC reference encoding.
    #[serde(rename = "$schema")]
    pub schema: String,
    /// Stable document URI; `{base_url}/collections/{id}/queryables`.
    #[serde(rename = "$id")]
    pub id: String,
    /// Always `object`.
    #[serde(rename = "type")]
    pub type_: String,
    pub title: String,
    /// Property descriptors, keyed by property name. Each value is a
    /// JSON-Schema fragment, e.g. `{"title": "...", "type": "string"}`.
    pub properties: BTreeMap<String, Value>,
}

/// Default `$schema` URI; JSON Schema Draft 2019-09 per OGC 21-065 §6.4.
pub const QUERYABLES_DIALECT_URI: &str = "https://json-schema.org/draft/2019-09/schema";
