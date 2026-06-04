//! Exercises `build_tile_sink`: construct an MBTiles sink from a `TileExport`,
//! stream a couple of XYZ tiles through the port, finish, then reopen the
//! file and assert the tiles + metadata committed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use bytes::Bytes;
use mars_bin_shared::build_tile_sink;
use mars_config::{TileExport, TileExportFormat, TileExportSink};
use mars_store::{TileCoord, TileSinkMetadata};
use mars_types::{ImageFormat, LayerId};
use rusqlite::Connection;

fn export(output: &str) -> TileExport {
    TileExport {
        name: "factory-test".into(),
        layer: LayerId::new("roads"),
        tile_matrix_set: "web".into(),
        bbox: [-10.0, -10.0, 10.0, 10.0],
        zoom: [0, 1],
        format: TileExportFormat::Png,
        sink: TileExportSink::Mbtiles,
        output: output.into(),
    }
}

fn metadata() -> TileSinkMetadata {
    TileSinkMetadata {
        name: "factory-test".into(),
        format: ImageFormat::Png,
        min_zoom: 0,
        max_zoom: 1,
        bounds: Some((-10.0, -10.0, 10.0, 10.0)),
        description: None,
        attribution: None,
    }
}

#[test]
fn factory_writes_populated_mbtiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mbtiles");
    let path_str = path.to_str().unwrap().to_owned();

    let mut sink = build_tile_sink(&export(&path_str), metadata()).expect("build sink");
    // two XYZ tiles at z=1; the mbtiles sink flips rows to TMS at write time.
    sink.put_tile(TileCoord { z: 1, x: 0, y: 0 }, Bytes::from_static(b"tile-a"))
        .unwrap();
    sink.put_tile(TileCoord { z: 1, x: 1, y: 1 }, Bytes::from_static(b"tile-b"))
        .unwrap();
    sink.finish().expect("finish commits");

    let conn = Connection::open(&path).unwrap();

    let count: i64 = conn.query_row("SELECT COUNT(*) FROM tiles", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 2, "both tiles committed");

    // metadata name lands verbatim.
    let name: String = conn
        .query_row("SELECT value FROM metadata WHERE name = 'name'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(name, "factory-test");
    let format: String = conn
        .query_row("SELECT value FROM metadata WHERE name = 'format'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(format, "png");

    // xyz (z=1, y=0) -> tms row (2^1 - 1) - 0 = 1; payload preserved verbatim.
    let body: Vec<u8> = conn
        .query_row(
            "SELECT tile_data FROM tiles WHERE zoom_level = 1 AND tile_column = 0 AND tile_row = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(body, b"tile-a");
}

#[test]
fn factory_selects_pmtiles_backend() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.pmtiles");
    let path_str = path.to_str().unwrap().to_owned();

    let mut ex = export(&path_str);
    ex.sink = TileExportSink::Pmtiles;

    let mut sink = build_tile_sink(&ex, metadata()).expect("build pmtiles sink");
    sink.put_tile(TileCoord { z: 0, x: 0, y: 0 }, Bytes::from_static(b"tile"))
        .unwrap();
    sink.finish().expect("finish commits");

    let meta = std::fs::metadata(&path).expect("pmtiles file exists");
    assert!(meta.len() > 0, "pmtiles archive is non-empty");
}
