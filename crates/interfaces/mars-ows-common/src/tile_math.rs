//! Tile geometry shared across OGC tile protocols. The pixel-size constant
//! and meters-per-unit lookup encode the WMTS/OGC-API-Tiles span convention;
//! [`tile_bbox`] turns `(tms, scale_denominator, col, row)` into a `Bbox` in
//! CRS units. WMTS and OGC API - Tiles both call through here so the two
//! protocols cannot drift on geometry.

use mars_config::TileMatrixSet;
use mars_types::Bbox;

/// OGC WMTS standardised pixel size (0.28 mm), used to derive ground span
/// from a level's scale denominator. Numerically equal to
/// `mars_runtime::OGC_STANDARDIZED_PIXEL_SIZE_M`, but that one is the render
/// pipeline's DPI handle - kept independent so a future render-side change
/// can't desync tile geometry.
pub const STANDARDIZED_PIXEL_SIZE_M: f64 = 0.000_28;

/// Equator-meters per degree on a sphere of WGS84 mean radius. Standard
/// value baked into OGC well-known WGS84 TMS scale-set definitions.
pub const METERS_PER_DEGREE_EQUATOR: f64 = 111_319.490_793_273_57;

/// Geometry-time errors raised by [`tile_bbox`] / [`cell_size_for`]. Callers
/// map these onto their own protocol error type at the boundary so the
/// shared math stays protocol-agnostic.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum TileMathError {
    #[error("scale_denominator must be positive and finite")]
    InvalidScale,
    #[error("no meters-per-unit known for crs `{0}`")]
    UnknownCrs(String),
    #[error("computed bbox coordinate is non-finite")]
    NonFinite,
    #[error("computed bbox coordinate magnitude exceeds {0}")]
    OverMax(f64),
}

/// meters-per-unit lookup for the small CRS allowlist v1 ships with. Returns
/// `None` for unknown CRSes; operators wanting another CRS must add it here
/// (or, eventually, lift this into a PROJ-aware lookup).
#[must_use]
pub fn meters_per_unit_for(crs: &str) -> Option<f64> {
    match crs {
        "EPSG:25832" | "EPSG:25833" | "EPSG:3857" | "EPSG:3034" | "EPSG:3035" => Some(1.0),
        "EPSG:4326" | "urn:ogc:def:crs:EPSG::4326" | "CRS84" | "urn:ogc:def:crs:OGC:1.3:CRS84" => {
            Some(METERS_PER_DEGREE_EQUATOR)
        }
        _ => None,
    }
}

/// Compute the bbox for `(col, row)` at the given scale denominator.
///
/// `pixel_size_in_meters = scale_denominator * STANDARDIZED_PIXEL_SIZE_M`;
/// conversion to CRS units divides by the CRS's meters-per-unit (1.0 for
/// projected metric CRSes, `METERS_PER_DEGREE_EQUATOR` for geographic).
pub fn tile_bbox(
    tms: &TileMatrixSet,
    scale_denominator: f64,
    col: u32,
    row: u32,
    max_coord: f64,
) -> Result<Bbox, TileMathError> {
    if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
        return Err(TileMathError::InvalidScale);
    }

    let meters_per_unit =
        meters_per_unit_for(tms.crs.as_str()).ok_or_else(|| TileMathError::UnknownCrs(tms.crs.as_str().to_owned()))?;

    let pixel_size_units = scale_denominator * STANDARDIZED_PIXEL_SIZE_M / meters_per_unit;
    let [tw, th] = tms.tile_size;
    let span_x = pixel_size_units * f64::from(tw);
    let span_y = pixel_size_units * f64::from(th);

    let min_x = tms.top_left[0] + f64::from(col) * span_x;
    let max_x = min_x + span_x;
    let max_y = tms.top_left[1] - f64::from(row) * span_y;
    let min_y = max_y - span_y;

    for v in [min_x, min_y, max_x, max_y] {
        if !v.is_finite() {
            return Err(TileMathError::NonFinite);
        }
        if v.abs() > max_coord {
            return Err(TileMathError::OverMax(max_coord));
        }
    }

    Ok(Bbox::new(min_x, min_y, max_x, max_y))
}

/// Ground span of a single pixel at `scale_denominator`, expressed in the
/// TMS CRS's native units. The OGC API - Tiles `cellSize` field on
/// tilematrix descriptors expects exactly this value.
pub fn cell_size_for(tms: &TileMatrixSet, scale_denominator: f64) -> Result<f64, TileMathError> {
    if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
        return Err(TileMathError::InvalidScale);
    }
    let meters_per_unit =
        meters_per_unit_for(tms.crs.as_str()).ok_or_else(|| TileMathError::UnknownCrs(tms.crs.as_str().to_owned()))?;
    Ok(scale_denominator * STANDARDIZED_PIXEL_SIZE_M / meters_per_unit)
}

#[cfg(test)]
mod tests;
