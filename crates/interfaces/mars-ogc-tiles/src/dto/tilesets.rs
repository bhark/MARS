//! OGC API - Tiles tilesets list + single tileset descriptor (`Tileset` /
//! `TilesetSummary`). One tileset = one (collection, TileMatrixSet) pair.
//!
//! `dimensions` on `Tileset` is a MARS extension: the OGC API - Tiles 1.0
//! spec does not standardise per-tileset dimension metadata (it lives on the
//! collection instead), but the field is useful for clients that consume the
//! tileset doc directly. The shape mirrors OGC API - Common Part 2's
//! `DimensionExtent` (interval-or-values) for consistency.

use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use super::links::Link;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TilesetsList {
    pub tilesets: Vec<TilesetSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
}

/// Per-tileset entry in `/collections/{id}/map/tiles`.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TilesetSummary {
    pub title: String,
    #[serde(rename = "tileMatrixSetURI")]
    pub tile_matrix_set_uri: String,
    #[serde(rename = "crs")]
    pub crs: String,
    #[serde(rename = "dataType")]
    pub data_type: String,
    pub links: Vec<Link>,
}

/// Full tileset metadata at `/collections/{id}/map/tiles/{tms}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tileset {
    pub title: String,
    #[serde(rename = "tileMatrixSetURI")]
    pub tile_matrix_set_uri: String,
    #[serde(rename = "crs")]
    pub crs: String,
    #[serde(rename = "dataType")]
    pub data_type: String,
    #[serde(skip_serializing_if = "Vec::is_empty", rename = "tileMatrixSetLimits")]
    pub tile_matrix_set_limits: Vec<TileMatrixLimits>,
    /// Per-axis dimension metadata. Non-standard MARS extension; mirrors the
    /// `DimensionExtent` shape from OGC API - Common Part 2 so the tileset
    /// doc can advertise temporal / elevation / custom axes inline. Empty
    /// vector is omitted from the wire output.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dimensions: Vec<TilesetDimension>,
    pub links: Vec<Link>,
}

/// One axis of dimension metadata on a `Tileset`. Either an interval
/// (continuous) or an enumerated values list (discrete); never both.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TilesetDimension {
    /// axis name as it appears on the wire: `time`, `elevation`, or the
    /// custom suffix used by clients to filter the tile request.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<[Option<String>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "referenceSystem")]
    pub reference: Option<String>,
}

/// Per-level extent inside a tileset. Optional in the spec; emitted only
/// when a layer's configured bbox constrains the matrix.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TileMatrixLimits {
    #[serde(rename = "tileMatrix")]
    pub tile_matrix: String,
    #[serde(rename = "minTileRow")]
    pub min_tile_row: u32,
    #[serde(rename = "maxTileRow")]
    pub max_tile_row: u32,
    #[serde(rename = "minTileCol")]
    pub min_tile_col: u32,
    #[serde(rename = "maxTileCol")]
    pub max_tile_col: u32,
}
