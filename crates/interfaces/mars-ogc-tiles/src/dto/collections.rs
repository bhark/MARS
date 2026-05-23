//! OGC API - Common collections list + single collection descriptor.
//! `Collection` here is a MARS layer projected as a "geodata resource" per
//! OGC API - Tiles - i.e. tileable through `/map/tiles`.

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
    /// Item type per OGC API - Common. MARS tile collections set this to
    /// `map` so clients route to `/map/tiles` rather than `/items`.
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
/// arrays in CRS order (multi-bbox supports anti-meridian crossings; MARS
/// emits a single bbox today).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpatialExtent {
    pub bbox: Vec<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crs: Option<String>,
}
