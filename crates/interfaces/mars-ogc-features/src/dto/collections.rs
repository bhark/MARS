//! OGC API - Features collections list + single feature collection
//! descriptor. The base types are re-exported from `mars_ogc_common`;
//! Features adds a `storage_crs` field that's specific to vector data
//! delivery, so we wrap the base `Collection` for emit and serialise our
//! own DTO. (Keeping the base DTO unchanged avoids polluting Tiles / Maps
//! collection JSON with vector concepts.)

use serde::Serialize;
use utoipa::ToSchema;

pub use mars_ogc_common::dto::collections::{Collections, Extent, SpatialExtent, TemporalExtent};
use mars_ogc_common::dto::links::Link;

/// Features-flavoured collection. Mirrors the OGC API - Common base shape
/// and adds `storageCrs` plus the OGC URI list for `crs` (Features Part 2).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeatureCollection {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Always `feature` for OGC API - Features collections.
    #[serde(rename = "itemType")]
    pub item_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extent: Option<Extent>,
    /// Advertised CRS list; first entry is the default for emit when the
    /// request omits `crs=`. Features Part 2 mandates OGC URIs not EPSG
    /// shorthand; callers normalise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub crs: Vec<String>,
    /// CRS rows are physically stored in. Reported verbatim per Features
    /// Part 2 §6.5 so clients can avoid round-tripping when storage already
    /// matches the desired output CRS.
    #[serde(skip_serializing_if = "Option::is_none", rename = "storageCrs")]
    pub storage_crs: Option<String>,
    pub links: Vec<Link>,
}

/// Features list response. Mirrors `mars_ogc_common::dto::collections::Collections`
/// but holds `FeatureCollection` entries.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeatureCollections {
    pub links: Vec<Link>,
    pub collections: Vec<FeatureCollection>,
}
