//! Unit tests for the MBTiles raster source. Locator parsing + the
//! XYZ -> TMS row flip are pure; end-to-end coverage (open + read) lives in
//! `tests/read_tile.rs` against a fixture built in code.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn parse_file_locator_strips_scheme() {
    let p = parse_file_locator("file:///tmp/x.mbtiles").unwrap();
    assert_eq!(p, std::path::PathBuf::from("/tmp/x.mbtiles"));
}

#[test]
fn parse_file_locator_rejects_missing_scheme() {
    let err = parse_file_locator("/tmp/x.mbtiles").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parse_file_locator_rejects_empty_path() {
    let err = parse_file_locator("file://").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parse_file_locator_rejects_unknown_scheme() {
    let err = parse_file_locator("s3://bucket/key.mbtiles").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn flip_y_z0_is_identity() {
    // single-tile pyramid (1x1 grid): tms == xyz.
    assert_eq!(flip_y_xyz_to_tms(0, 0), Some(0));
}

#[test]
fn flip_y_z1_swaps_top_and_bottom() {
    // 2x2 grid: xyz y=0 (north) <-> tms y=1; xyz y=1 (south) <-> tms y=0.
    assert_eq!(flip_y_xyz_to_tms(1, 0), Some(1));
    assert_eq!(flip_y_xyz_to_tms(1, 1), Some(0));
}

#[test]
fn flip_y_zn_general() {
    // 2^z - 1 - y. spot-check z=3 (8 rows).
    assert_eq!(flip_y_xyz_to_tms(3, 0), Some(7));
    assert_eq!(flip_y_xyz_to_tms(3, 3), Some(4));
    assert_eq!(flip_y_xyz_to_tms(3, 7), Some(0));
}

#[test]
fn flip_y_out_of_range_is_none() {
    // y >= 2^z is outside the grid; signal as `None` so the caller can
    // surface `TileAbsent` rather than reading the wrong row.
    assert_eq!(flip_y_xyz_to_tms(2, 4), None);
    assert_eq!(flip_y_xyz_to_tms(2, u32::MAX), None);
}

#[test]
fn flip_y_z32_rejected() {
    // 2^32 overflows u32; reject so the math never wraps.
    assert_eq!(flip_y_xyz_to_tms(32, 0), None);
    assert_eq!(flip_y_xyz_to_tms(64, 0), None);
}

#[test]
fn mbtiles_format_content_types() {
    assert_eq!(MbtilesFormat::Png.content_type(), "image/png");
    assert_eq!(MbtilesFormat::Jpeg.content_type(), "image/jpeg");
    assert_eq!(MbtilesFormat::Webp.content_type(), "image/webp");
}

#[test]
fn read_format_defaults_to_png_when_absent() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE metadata (name TEXT, value TEXT);")
        .unwrap();
    let f = read_format(&conn).unwrap();
    assert!(matches!(f, MbtilesFormat::Png));
}

#[test]
fn read_format_reads_jpg_jpeg_webp() {
    for (raw, expected_ct) in [("jpg", "image/jpeg"), ("JPEG", "image/jpeg"), ("webp", "image/webp")] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE metadata (name TEXT, value TEXT);")
            .unwrap();
        conn.execute("INSERT INTO metadata (name, value) VALUES ('format', ?1)", params![raw])
            .unwrap();
        assert_eq!(read_format(&conn).unwrap().content_type(), expected_ct);
    }
}

#[test]
fn read_format_rejects_pbf_and_unknown() {
    for raw in ["pbf", "bogus"] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE metadata (name TEXT, value TEXT);")
            .unwrap();
        conn.execute("INSERT INTO metadata (name, value) VALUES ('format', ?1)", params![raw])
            .unwrap();
        let err = read_format(&conn).unwrap_err();
        assert!(
            matches!(err, SourceError::InvalidBinding(_)),
            "expected InvalidBinding for {raw:?}, got {err:?}"
        );
    }
}
