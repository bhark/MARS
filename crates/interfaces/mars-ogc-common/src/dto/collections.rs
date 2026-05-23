//! OGC API - Common collections list + single collection descriptor. Each
//! protocol projects its resources as collections (Tiles surfaces layers as
//! tileable collections, Maps surfaces them as renderable collections, etc.).

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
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

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Extent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spatial: Option<SpatialExtent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporal: Option<TemporalExtent>,
    /// custom axes per OGC API - Common Part 2. each axis serialises as a
    /// sibling of `spatial`/`temporal` keyed by the axis name.
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, DimensionExtent>,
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

/// Temporal extent per OGC API - Common. `interval` is a list of
/// `[start, end]` pairs in RFC 3339 form; `None` on either side marks an
/// open-ended interval. `trs` advertises the temporal reference system
/// when not the spec default (ISO 8601 Gregorian UTC).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemporalExtent {
    pub interval: Vec<[Option<String>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trs: Option<String>,
}

/// Custom-axis extent per OGC API - Common Part 2. callers populate either
/// a closed/open interval (continuous axis) or an enumerated `values`
/// list (discrete axis); `reference` advertises the axis-specific reference
/// system (e.g. EPSG vertical CRS for elevation) when relevant.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DimensionExtent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<[Option<String>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "reference_system")]
    pub reference: Option<String>,
}
