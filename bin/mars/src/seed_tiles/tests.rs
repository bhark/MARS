#![allow(clippy::unwrap_used, clippy::expect_used)]

use mars_config::{TileMatrixLevel, TileMatrixSet};
use mars_types::{Bbox, CrsCode};

use super::{compute_tile_range, default_concurrency, tile_path};

fn tms_webmercator(levels: Vec<TileMatrixLevel>) -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:3857"),
        // standard web-mercator world top-left
        top_left: [-20_037_508.342_789_244, 20_037_508.342_789_244],
        tile_size: [256, 256],
        levels,
    }
}

fn level(id: u32, scale: f64, wh: u32) -> TileMatrixLevel {
    TileMatrixLevel {
        id,
        scale_denominator: scale,
        matrix_width: wh,
        matrix_height: wh,
    }
}

#[test]
fn z0_world_covers_single_tile() {
    let l0 = level(0, 559_082_264.028_716_8, 1);
    let tms = tms_webmercator(vec![l0.clone()]);
    let coverage = compute_tile_range(
        &tms,
        l0.scale_denominator,
        1,
        1,
        Bbox::new(-20_037_508.0, -20_037_508.0, 20_037_508.0, 20_037_508.0),
    )
    .unwrap();
    assert_eq!(coverage.col_range, (0, 0));
    assert_eq!(coverage.row_range, (0, 0));
    assert_eq!(coverage.tile_count(), 1);
}

#[test]
fn z1_world_covers_four_tiles() {
    let l1 = level(1, 279_541_132.014_358_4, 2);
    let tms = tms_webmercator(vec![l1.clone()]);
    let coverage = compute_tile_range(
        &tms,
        l1.scale_denominator,
        2,
        2,
        Bbox::new(-20_037_508.0, -20_037_508.0, 20_037_508.0, 20_037_508.0),
    )
    .unwrap();
    assert_eq!(coverage.col_range, (0, 1));
    assert_eq!(coverage.row_range, (0, 1));
    assert_eq!(coverage.tile_count(), 4);
}

#[test]
fn z1_quadrant_covers_one_tile() {
    let l1 = level(1, 279_541_132.014_358_4, 2);
    let tms = tms_webmercator(vec![l1.clone()]);
    // request strictly within the lower-left (positive-x, negative-y on
    // top-down rows = bottom-half / left-half = col 0, row 1).
    let coverage = compute_tile_range(
        &tms,
        l1.scale_denominator,
        2,
        2,
        Bbox::new(-15_000_000.0, -15_000_000.0, -5_000_000.0, -5_000_000.0),
    )
    .unwrap();
    assert_eq!(coverage.col_range, (0, 0));
    assert_eq!(coverage.row_range, (1, 1));
}

#[test]
fn unknown_crs_errors() {
    let l0 = level(0, 1.0, 1);
    let tms = TileMatrixSet {
        crs: CrsCode::new("EPSG:DOES_NOT_EXIST"),
        top_left: [0.0, 0.0],
        tile_size: [256, 256],
        levels: vec![l0.clone()],
    };
    let err = compute_tile_range(&tms, l0.scale_denominator, 1, 1, Bbox::new(0.0, 0.0, 1.0, 1.0)).unwrap_err();
    assert!(err.to_string().contains("meters-per-unit"));
}

#[test]
fn tile_path_layout_is_slippy_map() {
    let p = tile_path(std::path::Path::new("/out"), 7, 12, 34);
    assert_eq!(p, std::path::PathBuf::from("/out/7/12/34.png"));
}

#[test]
fn default_concurrency_at_least_one() {
    assert!(default_concurrency() >= 1);
}
