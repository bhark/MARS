//! OGC API - Common collections list + single collection descriptor. Each
//! protocol projects its resources as collections (Tiles surfaces layers as
//! tileable collections, Maps surfaces them as renderable collections, etc.).

use serde::Serialize;
use utoipa::ToSchema;

use super::links::Link;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Collections {
    pub links: Vec<Link>,
    pub collections: Vec<Collection>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Item type per OGC API - Common. Tile collections set this to `map`,
    /// feature collections to `feature`, etc.
    #[serde(skip_serializing_if = "Option::is_none", rename = "itemType")]
    pub item_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extent: Option<Extent>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub crs: Vec<String>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Extent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spatial: Option<SpatialExtent>,
}

/// Spatial extent per OGC API - Common. `bbox` is a list of 4-element
/// arrays in CRS order (multi-bbox supports anti-meridian crossings).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpatialExtent {
    pub bbox: Vec<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crs: Option<String>,
}
