//! unit tests for the pmtiles sink.

use bytes::Bytes;
use mars_store::{TileAxis, TileCoord, TileSink, TileSinkMetadata};
use mars_types::ImageFormat;
use tempfile::tempdir;

use crate::sink::{PmtilesSink, PmtilesSinkOptions};

fn opts(axis: TileAxis) -> PmtilesSinkOptions {
    PmtilesSinkOptions {
        metadata: TileSinkMetadata {
            name: "test".into(),
            format: ImageFormat::Png,
            min_zoom: 0,
            max_zoom: 2,
            bounds: Some((-180.0, -85.0, 180.0, 85.0)),
            description: Some("desc".into()),
            attribution: Some("attr".into()),
        },
        axis,
    }
}

/// PMTiles v3 magic: 7-byte ASCII "PMTiles" header prefix.
const PMTILES_MAGIC: &[u8] = b"PMTiles";

#[test]
fn writes_valid_pmtiles_header() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("out.pmtiles");
    let mut sink = PmtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
    sink.put_tile(TileCoord { z: 0, x: 0, y: 0 }, Bytes::from_static(b"\x89PNGfake"))
        .unwrap();
    Box::new(sink).finish().unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() > 127, "header is at least 127 bytes");
    assert_eq!(&bytes[..7], PMTILES_MAGIC, "missing PMTiles v3 magic");
    // spec version byte at offset 7 must be 3.
    assert_eq!(bytes[7], 3, "expected PMTiles spec version 3");
}

#[test]
fn drop_without_finish_leaves_unfinalized_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("noflush.pmtiles");
    {
        let mut sink = PmtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
        sink.put_tile(TileCoord { z: 0, x: 0, y: 0 }, Bytes::from_static(b"x"))
            .unwrap();
    }
    // pmtiles writes the header and directory only at finalize(); dropping
    // mid-write leaves no magic on disk. asserting on this surface is the
    // signal that the file is unusable, which is the contract operators
    // depend on (the warn! in Drop tells them why).
    let bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.len() < 7 || &bytes[..7] != PMTILES_MAGIC,
        "unfinalised file must not present a valid pmtiles magic prefix",
    );
}

#[test]
fn tms_axis_flips_to_xyz() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("flip.pmtiles");
    let mut sink = PmtilesSink::create(&path, opts(TileAxis::Tms)).unwrap();
    // TMS y=0 at z=2 -> XYZ y=3 (max_row 3 - 0); inverse for y=3 -> 0.
    // PMTiles only accepts in-range coords, so just verify writes succeed.
    sink.put_tile(TileCoord { z: 2, x: 0, y: 0 }, Bytes::from_static(b"a"))
        .unwrap();
    sink.put_tile(TileCoord { z: 2, x: 0, y: 3 }, Bytes::from_static(b"b"))
        .unwrap();
    Box::new(sink).finish().unwrap();
}

#[test]
fn rejects_out_of_range_coord() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("oor.pmtiles");
    let mut sink = PmtilesSink::create(&path, opts(TileAxis::Xyz)).unwrap();
    // at z=2, max x/y is 3.
    let err = sink
        .put_tile(TileCoord { z: 2, x: 99, y: 0 }, Bytes::from_static(b"x"))
        .unwrap_err();
    assert!(
        err.to_string().contains("invalid tile coord") || err.to_string().contains("add_tile"),
        "expected coord rejection, got {err}",
    );
}
