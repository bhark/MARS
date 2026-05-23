#![allow(clippy::unwrap_used)]

use mars_config::{TileMatrixLevel, TileMatrixSet};
use mars_types::CrsCode;

use super::*;

// scale denominator at z0 for WebMercatorQuad: span = 2 * 20_037_508.342_789_244,
// matrix is 1x1 at z0 in this synthetic, so pixel_size = span / 256, and
// scale_denominator = pixel_size / STANDARDIZED_PIXEL_SIZE_M.
const WEBMERCATOR_HALF_SPAN: f64 = 20_037_508.342_789_244;

fn tms_webmercator_z0() -> TileMatrixSet {
    let pixel_size_units = (WEBMERCATOR_HALF_SPAN * 2.0) / 256.0;
    TileMatrixSet {
        crs: CrsCode::new("EPSG:3857"),
        top_left: [-WEBMERCATOR_HALF_SPAN, WEBMERCATOR_HALF_SPAN],
        tile_size: [256, 256],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: pixel_size_units / STANDARDIZED_PIXEL_SIZE_M,
            matrix_width: 1,
            matrix_height: 1,
        }],
    }
}

fn tms_worldcrs84_z0() -> TileMatrixSet {
    // WorldCRS84Quad z0 covers 360deg across 2x1 tiles, so a single tile
    // spans 180deg; pixel_size_units = 180 / 256.
    let pixel_size_units = 180.0 / 256.0;
    TileMatrixSet {
        crs: CrsCode::new("EPSG:4326"),
        top_left: [-180.0, 90.0],
        tile_size: [256, 256],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: pixel_size_units * METERS_PER_DEGREE_EQUATOR / STANDARDIZED_PIXEL_SIZE_M,
            matrix_width: 2,
            matrix_height: 1,
        }],
    }
}

#[test]
fn webmercator_quad_origin_tile_spans_full_extent() {
    let tms = tms_webmercator_z0();
    let bbox = tile_bbox(&tms, tms.levels[0].scale_denominator, 0, 0, 1e9).unwrap();
    assert!((bbox.min_x - -WEBMERCATOR_HALF_SPAN).abs() < 1e-6);
    assert!((bbox.max_x - WEBMERCATOR_HALF_SPAN).abs() < 1e-6);
    assert!((bbox.max_y - WEBMERCATOR_HALF_SPAN).abs() < 1e-6);
    assert!((bbox.min_y - -WEBMERCATOR_HALF_SPAN).abs() < 1e-6);
}

#[test]
fn worldcrs84_quad_top_left_tile_bbox() {
    let tms = tms_worldcrs84_z0();
    let bbox = tile_bbox(&tms, tms.levels[0].scale_denominator, 0, 0, 1e9).unwrap();
    assert!((bbox.min_x - -180.0).abs() < 1e-9);
    assert!((bbox.max_x - 0.0).abs() < 1e-9);
    assert!((bbox.max_y - 90.0).abs() < 1e-9);
    assert!((bbox.min_y - -90.0).abs() < 1e-9);
}

#[test]
fn meters_per_unit_projected_metric_crses() {
    assert_eq!(meters_per_unit_for("EPSG:3857"), Some(1.0));
    assert_eq!(meters_per_unit_for("EPSG:3034"), Some(1.0));
    assert_eq!(meters_per_unit_for("EPSG:3035"), Some(1.0));
    assert_eq!(meters_per_unit_for("EPSG:25832"), Some(1.0));
    assert_eq!(meters_per_unit_for("EPSG:25833"), Some(1.0));
}

#[test]
fn meters_per_unit_geographic_crses() {
    let expected = METERS_PER_DEGREE_EQUATOR;
    assert_eq!(meters_per_unit_for("EPSG:4326"), Some(expected));
    assert_eq!(meters_per_unit_for("urn:ogc:def:crs:EPSG::4326"), Some(expected));
    assert_eq!(meters_per_unit_for("CRS84"), Some(expected));
    assert_eq!(meters_per_unit_for("urn:ogc:def:crs:OGC:1.3:CRS84"), Some(expected));
}

#[test]
fn meters_per_unit_unknown_returns_none() {
    assert_eq!(meters_per_unit_for("EPSG:99999"), None);
    assert_eq!(meters_per_unit_for(""), None);
}

#[test]
fn invalid_scale_zero() {
    let tms = tms_webmercator_z0();
    let err = tile_bbox(&tms, 0.0, 0, 0, 1e9).unwrap_err();
    assert_eq!(err, TileMathError::InvalidScale);
}

#[test]
fn invalid_scale_negative() {
    let tms = tms_webmercator_z0();
    let err = tile_bbox(&tms, -1.0, 0, 0, 1e9).unwrap_err();
    assert_eq!(err, TileMathError::InvalidScale);
}

#[test]
fn invalid_scale_nan() {
    let tms = tms_webmercator_z0();
    let err = tile_bbox(&tms, f64::NAN, 0, 0, 1e9).unwrap_err();
    assert_eq!(err, TileMathError::InvalidScale);
}

#[test]
fn unknown_crs_reports_crs_string() {
    let tms = TileMatrixSet {
        crs: CrsCode::new("EPSG:99999"),
        top_left: [0.0, 0.0],
        tile_size: [256, 256],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: 1000.0,
            matrix_width: 1,
            matrix_height: 1,
        }],
    };
    let err = tile_bbox(&tms, 1000.0, 0, 0, 1e9).unwrap_err();
    assert_eq!(err, TileMathError::UnknownCrs("EPSG:99999".to_owned()));
}

#[test]
fn over_max_reports_max_coord() {
    let tms = tms_webmercator_z0();
    let err = tile_bbox(&tms, tms.levels[0].scale_denominator, 10_000_000, 0, 1e9).unwrap_err();
    assert_eq!(err, TileMathError::OverMax(1e9));
}

#[test]
fn cell_size_matches_pixel_size() {
    let tms = tms_webmercator_z0();
    let cell = cell_size_for(&tms, tms.levels[0].scale_denominator).unwrap();
    let expected = (WEBMERCATOR_HALF_SPAN * 2.0) / 256.0;
    assert!((cell - expected).abs() < 1e-6);
}

#[test]
fn cell_size_invalid_scale() {
    let tms = tms_webmercator_z0();
    let err = cell_size_for(&tms, 0.0).unwrap_err();
    assert_eq!(err, TileMathError::InvalidScale);
}

#[test]
fn cell_size_unknown_crs() {
    let tms = TileMatrixSet {
        crs: CrsCode::new("EPSG:99999"),
        top_left: [0.0, 0.0],
        tile_size: [256, 256],
        levels: vec![],
    };
    let err = cell_size_for(&tms, 1000.0).unwrap_err();
    assert_eq!(err, TileMathError::UnknownCrs("EPSG:99999".to_owned()));
}
