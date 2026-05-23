//! OGC API - Tiles tilesets list + single tileset descriptor (`Tileset` /
//! `TilesetSummary`). One tileset = one (collection, TileMatrixSet) pair.

use serde::Serialize;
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
    pub links: Vec<Link>,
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
