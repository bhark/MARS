//! End-to-end coverage of `MbtilesRasterSource::read_tile` against a tiny
//! MBTiles file synthesised at test setup. Building the fixture in code keeps
//! the crate free of an opaque checked-in binary and proves the adapter
//! against a file written to the canonical MBTiles 1.3 schema.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use mars_source_mbtiles::MbtilesRasterSource;
use mars_types::{CrsCode, SourceCollectionId};
use rusqlite::{Connection, params};
use tempfile::TempDir;

/// Tiniest valid PNG: 1x1 transparent. Used as the tile blob so the test
/// doesn't carry a binary fixture and so a downstream caller could feed the
/// returned bytes into any PNG decoder.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Build a 2-zoom mbtiles pyramid:
///   z=0: 1 tile at (0, 0)
///   z=1: 4 tiles at (0..2, 0..2)
/// Each tile's payload is `b"tile-z<z>-x<x>-y<y_tms>"` so we can verify the
/// y-axis flip end-to-end. metadata.format defaults to PNG; we instead set
/// `format=jpg` here so the content-type plumbing is exercised too -- the
/// payload still being non-png is fine because the port doesn't decode.
fn write_fixture(path: &Path, format: &str) {
    if path.exists() {
        std::fs::remove_file(path).unwrap();
    }
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE metadata (name TEXT, value TEXT);\
         CREATE UNIQUE INDEX metadata_name ON metadata (name);\
         CREATE TABLE tiles (zoom_level INTEGER, tile_column INTEGER, tile_row INTEGER, tile_data BLOB);\
         CREATE UNIQUE INDEX tile_index ON tiles (zoom_level, tile_column, tile_row);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO metadata (name, value) VALUES ('format', ?1)",
        params![format],
    )
    .unwrap();
    conn.execute("INSERT INTO metadata (name, value) VALUES ('name', 'test')", [])
        .unwrap();

    let mut insert = conn
        .prepare("INSERT INTO tiles (zoom_level, tile_column, tile_row, tile_data) VALUES (?1, ?2, ?3, ?4)")
        .unwrap();

    // z=0 single tile
    insert
        .execute(params![0i64, 0i64, 0i64, label(0, 0, 0).as_bytes()])
        .unwrap();
    // z=1 four tiles, tms y-axis (origin south)
    for x in 0..2u32 {
        for y_tms in 0..2u32 {
            insert
                .execute(params![1i64, x as i64, y_tms as i64, label(1, x, y_tms).as_bytes()])
                .unwrap();
        }
    }
    drop(insert);
    conn.close().unwrap();
}

fn write_png_fixture(path: &Path) {
    if path.exists() {
        std::fs::remove_file(path).unwrap();
    }
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE metadata (name TEXT, value TEXT);\
         CREATE UNIQUE INDEX metadata_name ON metadata (name);\
         CREATE TABLE tiles (zoom_level INTEGER, tile_column INTEGER, tile_row INTEGER, tile_data BLOB);\
         CREATE UNIQUE INDEX tile_index ON tiles (zoom_level, tile_column, tile_row);",
    )
    .unwrap();
    conn.execute("INSERT INTO metadata (name, value) VALUES ('format', 'png')", [])
        .unwrap();
    conn.execute(
        "INSERT INTO tiles (zoom_level, tile_column, tile_row, tile_data) VALUES (0, 0, 0, ?1)",
        params![TINY_PNG],
    )
    .unwrap();
    conn.close().unwrap();
}

fn label(z: u32, x: u32, y_tms: u32) -> String {
    format!("tile-z{z}-x{x}-y{y_tms}")
}

fn uri_for(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn binding(locator: String, max_level: u32) -> RasterBinding {
    RasterBinding {
        collection: SourceCollectionId::new("mbtiles_sample"),
        locator,
        source_crs: CrsCode::new("EPSG:3857"),
        tile_size: 256,
        max_level,
    }
}

fn temp_path(tmp: &TempDir, name: &str) -> PathBuf {
    let mut p = tmp.path().to_path_buf();
    p.push(name);
    p
}

fn expect_encoded(tile: RasterTile) -> (Vec<u8>, &'static str) {
    match tile {
        RasterTile::Encoded { bytes, content_type } => (bytes.to_vec(), content_type),
        RasterTile::Scalar { .. } => panic!("expected RasterTile::Encoded, got Scalar"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_returns_blob_with_advertised_format() {
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "sample.mbtiles");
    write_fixture(&path, "jpg");

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);
    let (bytes, ct) = expect_encoded(src.read_tile(&b, 0, 0, 0).await.unwrap());
    assert_eq!(ct, "image/jpeg");
    assert_eq!(bytes.as_slice(), label(0, 0, 0).as_bytes());
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_flips_y_xyz_to_tms() {
    // At z=1, slippy-map xyz y=0 (top row, north) maps to tms y=1, and
    // xyz y=1 maps to tms y=0. Confirm by reading both and checking the
    // payload labels.
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "flip.mbtiles");
    write_fixture(&path, "png");

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);

    let (top_bytes, top_ct) = expect_encoded(src.read_tile(&b, 1, 0, 0).await.unwrap());
    assert_eq!(top_ct, "image/png");
    // xyz y=0 -> tms y=1
    assert_eq!(top_bytes.as_slice(), label(1, 0, 1).as_bytes());

    let (bottom_bytes, _) = expect_encoded(src.read_tile(&b, 1, 0, 1).await.unwrap());
    // xyz y=1 -> tms y=0
    assert_eq!(bottom_bytes.as_slice(), label(1, 0, 0).as_bytes());

    // sanity: same x dimension
    let (top_right_bytes, _) = expect_encoded(src.read_tile(&b, 1, 1, 0).await.unwrap());
    assert_eq!(top_right_bytes.as_slice(), label(1, 1, 1).as_bytes());
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_missing_row_is_tile_absent() {
    // request a tile inside the grid range but absent from the table.
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "sparse.mbtiles");
    // start from the standard fixture, then delete one row.
    write_fixture(&path, "png");
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "DELETE FROM tiles WHERE zoom_level=1 AND tile_column=1 AND tile_row=0",
        [],
    )
    .unwrap();
    conn.close().unwrap();

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);
    // xyz y=1 at x=1 maps to tms y=0 which we just deleted.
    let err = src.read_tile(&b, 1, 1, 1).await.unwrap_err();
    assert!(matches!(err, SourceError::TileAbsent { z: 1, x: 1, y: 1 }));
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_above_max_level_is_absent() {
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "shallow.mbtiles");
    write_fixture(&path, "png");

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);
    let err = src.read_tile(&b, 2, 0, 0).await.unwrap_err();
    assert!(matches!(err, SourceError::TileAbsent { z: 2, .. }));
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_out_of_grid_y_is_absent() {
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "oob.mbtiles");
    write_fixture(&path, "png");

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);
    let err = src.read_tile(&b, 1, 0, 9).await.unwrap_err();
    assert!(matches!(err, SourceError::TileAbsent { .. }));
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_uri_is_invalid_binding() {
    let src = MbtilesRasterSource::new();
    let b = binding("not-a-uri".to_string(), 1);
    let err = src.read_tile(&b, 0, 0, 0).await.unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[tokio::test(flavor = "current_thread")]
async fn missing_file_surfaces_as_backend_error() {
    let src = MbtilesRasterSource::new();
    let b = binding("file:///tmp/this-mbtiles-does-not-exist-xyz.mbtiles".to_string(), 1);
    let err = src.read_tile(&b, 0, 0, 0).await.unwrap_err();
    match err {
        SourceError::Backend { what, .. } => {
            assert!(what.starts_with("mbtiles."), "expected mbtiles.* label, got {what:?}");
        }
        other => panic!("expected Backend error, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn handles_cached_across_calls() {
    // two reads on the same locator should reuse one pooled handle (no
    // direct observation, but both should succeed and the second read hits
    // the warm cache path).
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "cache.mbtiles");
    write_fixture(&path, "png");

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 1);
    let _ = src.read_tile(&b, 0, 0, 0).await.unwrap();
    let _ = src.read_tile(&b, 1, 0, 0).await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn png_blob_round_trips_as_image_png() {
    // sanity that the read path delivers exactly the bytes stored. uses the
    // tiny 1x1 PNG so the content type path matches the payload.
    let tmp = TempDir::new().unwrap();
    let path = temp_path(&tmp, "png.mbtiles");
    write_png_fixture(&path);

    let src = MbtilesRasterSource::new();
    let b = binding(uri_for(&path), 0);
    let (bytes, ct) = expect_encoded(src.read_tile(&b, 0, 0, 0).await.unwrap());
    assert_eq!(ct, "image/png");
    assert_eq!(bytes.as_slice(), TINY_PNG);
}
