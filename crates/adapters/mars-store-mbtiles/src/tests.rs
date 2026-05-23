//! unit tests for the mbtiles sink.

use bytes::Bytes;
use mars_store::{TileAxis, TileCoord, TileSink, TileSinkMetadata};
use mars_types::ImageFormat;
use rusqlite::Connection;
use tempfile::tempdir;

use crate::sink::{MbtilesSink, MbtilesSinkOptions};

fn opts(axis: TileAxis) -> MbtilesSinkOptions {
    MbtilesSinkOptions {
        metadata: TileSinkMetadata {
            name: "test".into(),
            format: ImageFormat::Png,
            min_zoom: 0,
            max_zoom: 4,
            bounds: Some((-180.0, -85.05, 180.0, 85.05)),
            description: Some("desc".into()),
            attribution: Some("attr".into()),
        },
        axis,
    }
}

fn read_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM metadata WHERE name = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
}

#[test]
fn writes_metadata_and_tiles() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("out.mbtiles");
    let mut sink = MbtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
    sink.put_tile(TileCoord { z: 1, x: 0, y: 0 }, Bytes::from_static(b"AAA"))
        .unwrap();
    sink.put_tile(TileCoord { z: 1, x: 1, y: 1 }, Bytes::from_static(b"BBB"))
        .unwrap();
    Box::new(sink).finish().unwrap();

    let conn = Connection::open(&path).unwrap();
    assert_eq!(read_meta(&conn, "name").as_deref(), Some("test"));
    assert_eq!(read_meta(&conn, "format").as_deref(), Some("png"));
    assert_eq!(read_meta(&conn, "minzoom").as_deref(), Some("0"));
    assert_eq!(read_meta(&conn, "maxzoom").as_deref(), Some("4"));
    assert_eq!(read_meta(&conn, "bounds").as_deref(), Some("-180,-85.05,180,85.05"));
    assert_eq!(read_meta(&conn, "description").as_deref(), Some("desc"));
    assert_eq!(read_meta(&conn, "attribution").as_deref(), Some("attr"));

    let count: i64 = conn.query_row("SELECT COUNT(*) FROM tiles", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 2);
}

#[test]
fn xyz_axis_flips_to_tms_on_write() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("flip.mbtiles");
    let mut sink = MbtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
    // at z=2: max_row = 3. XYZ y=0 (top) must land at TMS row=3 (top in TMS).
    sink.put_tile(TileCoord { z: 2, x: 1, y: 0 }, Bytes::from_static(b"top"))
        .unwrap();
    sink.put_tile(TileCoord { z: 2, x: 1, y: 3 }, Bytes::from_static(b"bot"))
        .unwrap();
    Box::new(sink).finish().unwrap();

    let conn = Connection::open(&path).unwrap();
    let top_row: i64 = conn
        .query_row(
            "SELECT tile_row FROM tiles WHERE zoom_level = 2 AND tile_column = 1 AND tile_data = X'746F70'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(top_row, 3);
    let bot_row: i64 = conn
        .query_row(
            "SELECT tile_row FROM tiles WHERE zoom_level = 2 AND tile_column = 1 AND tile_data = X'626F74'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(bot_row, 0);
}

#[test]
fn tms_axis_preserves_row() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("tms.mbtiles");
    let mut sink = MbtilesSink::create(&path, opts(TileAxis::Tms)).unwrap();
    sink.put_tile(TileCoord { z: 2, x: 1, y: 2 }, Bytes::from_static(b"x"))
        .unwrap();
    Box::new(sink).finish().unwrap();

    let conn = Connection::open(&path).unwrap();
    let row: i64 = conn
        .query_row(
            "SELECT tile_row FROM tiles WHERE zoom_level = 2 AND tile_column = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(row, 2);
}

#[test]
fn replaces_existing_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("replace.mbtiles");
    std::fs::write(&path, b"junk").unwrap();
    let sink = MbtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
    Box::new(sink).finish().unwrap();

    // file must be a valid sqlite db with the schema, not the junk bytes.
    let conn = Connection::open(&path).unwrap();
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('metadata','tiles')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 2);
}

#[test]
fn drop_without_finish_rolls_back() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rollback.mbtiles");
    {
        let mut sink = MbtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
        sink.put_tile(TileCoord { z: 0, x: 0, y: 0 }, Bytes::from_static(b"x"))
            .unwrap();
        // intentionally drop without finish
    }
    let conn = Connection::open(&path).unwrap();
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM tiles", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 0, "uncommitted tile must not be visible");
}
