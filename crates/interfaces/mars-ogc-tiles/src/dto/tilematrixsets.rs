//! TMS 2.0 JSON encoding. `TileMatrixSetDoc` is the full document served at
//! `/tileMatrixSets/{id}`; `TileMatrixDoc` is one zoom-level entry.

use serde::Serialize;
use utoipa::ToSchema;

use super::links::Link;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TileMatrixSetDoc {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub crs: String,
    #[serde(rename = "orderedAxes")]
    pub ordered_axes: Vec<String>,
    #[serde(rename = "tileMatrices")]
    pub tile_matrices: Vec<TileMatrixDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
}

/// Single zoom level in a TileMatrixSet. `cellSize` is ground span of one
/// pixel in CRS units; `pointOfOrigin` is the matrix top-left corner.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TileMatrixDoc {
    pub id: String,
    #[serde(rename = "scaleDenominator")]
    pub scale_denominator: f64,
    #[serde(rename = "cellSize")]
    pub cell_size: f64,
    #[serde(rename = "pointOfOrigin")]
    pub point_of_origin: [f64; 2],
    #[serde(rename = "tileWidth")]
    pub tile_width: u32,
    #[serde(rename = "tileHeight")]
    pub tile_height: u32,
    #[serde(rename = "matrixWidth")]
    pub matrix_width: u32,
    #[serde(rename = "matrixHeight")]
    pub matrix_height: u32,
}
