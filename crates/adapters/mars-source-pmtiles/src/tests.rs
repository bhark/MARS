//! unit tests for the pmtiles raster source.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs::File;
use std::path::Path;

use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use mars_types::{CrsCode, SourceCollectionId};
use pmtiles::{Compression, PmTilesWriter, TileCoord as PmTileCoord, TileType};
use tempfile::tempdir;

use super::*;

/// minimal 1x1 PNG (8x8 transparent) used as the stand-in tile body. the
/// adapter never decodes the payload; it just round-trips bytes from the
/// archive.
const FAKE_PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake-bytes";

/// build a tiny pmtiles file at `path` containing tile (0,0,0) with body
/// `FAKE_PNG` so the adapter can be exercised without a checked-in fixture.
fn write_min_pmtiles(path: &Path, tile_type: TileType) {
    let file = File::create(path).unwrap();
    let mut w = PmTilesWriter::new(tile_type)
        .min_zoom(0)
        .max_zoom(0)
        .tile_compression(Compression::None)
        .create(file)
        .unwrap();
    w.add_raw_tile(PmTileCoord::new(0, 0, 0).unwrap(), FAKE_PNG).unwrap();
    w.finalize().unwrap();
}

fn file_uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn binding(locator: &str) -> RasterBinding {
    RasterBinding {
        collection: SourceCollectionId::new("pmtiles_sample"),
        locator: locator.to_owned(),
        source_crs: CrsCode::new("EPSG:3857"),
        tile_size: 256,
        max_level: 0,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_returns_archive_payload_and_content_type() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("min.pmtiles");
    write_min_pmtiles(&p, TileType::Png);
    let src = PmtilesRasterSource::default();
    let tile = src.read_tile(&binding(&file_uri(&p)), 0, 0, 0).await.unwrap();
    let RasterTile::Encoded { bytes, content_type } = tile else {
        panic!("expected RasterTile::Encoded, got {tile:?}");
    };
    assert_eq!(content_type, "image/png");
    assert_eq!(&bytes[..], FAKE_PNG);
}

#[tokio::test(flavor = "current_thread")]
async fn content_type_tracks_archive_header() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("jpeg.pmtiles");
    write_min_pmtiles(&p, TileType::Jpeg);
    let src = PmtilesRasterSource::default();
    let tile = src.read_tile(&binding(&file_uri(&p)), 0, 0, 0).await.unwrap();
    let RasterTile::Encoded { content_type, .. } = tile else {
        panic!("expected RasterTile::Encoded, got {tile:?}");
    };
    assert_eq!(content_type, "image/jpeg");
}

#[tokio::test(flavor = "current_thread")]
async fn missing_tile_surfaces_as_tile_absent() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("absent.pmtiles");
    write_min_pmtiles(&p, TileType::Png);
    let src = PmtilesRasterSource::default();
    // archive only carries (0,0,0); (0,1,0) lives outside the directory.
    let err = src.read_tile(&binding(&file_uri(&p)), 0, 1, 0).await.unwrap_err();
    assert!(
        matches!(err, SourceError::TileAbsent { z: 0, x: 1, y: 0 }),
        "got {err:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn zoom_past_binding_max_level_is_tile_absent_without_io() {
    // never opens the archive, so an obviously-bad locator is fine.
    let src = PmtilesRasterSource::default();
    let err = src
        .read_tile(&binding("file:///does-not-exist.pmtiles"), 5, 0, 0)
        .await
        .unwrap_err();
    assert!(matches!(err, SourceError::TileAbsent { z: 5, .. }), "got {err:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn zoom_over_u8_max_is_tile_absent() {
    let src = PmtilesRasterSource::default();
    let mut b = binding("file:///does-not-exist.pmtiles");
    b.max_level = u32::MAX;
    let err = src.read_tile(&b, 256, 0, 0).await.unwrap_err();
    assert!(matches!(err, SourceError::TileAbsent { z: 256, .. }), "got {err:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn second_read_reuses_pooled_reader() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("pool.pmtiles");
    write_min_pmtiles(&p, TileType::Png);
    let src = PmtilesRasterSource::default();
    let uri = file_uri(&p);
    src.read_tile(&binding(&uri), 0, 0, 0).await.unwrap();
    src.read_tile(&binding(&uri), 0, 0, 0).await.unwrap();
    // the readers map caches per-locator; observable via the internal map size.
    assert_eq!(src.readers.read().await.len(), 1, "expected one pooled reader");
}

#[test]
fn parsed_uri_s3_splits_bucket_and_key() {
    let p = ParsedUri::parse("s3://my-bucket/path/tiles.pmtiles").unwrap();
    assert_eq!(p.scheme, "s3");
    assert_eq!(p.authority, "my-bucket");
    assert_eq!(p.object_path, "path/tiles.pmtiles");
}

#[test]
fn parsed_uri_gs_splits_bucket_and_key() {
    let p = ParsedUri::parse("gs://b/k.pmtiles").unwrap();
    assert_eq!(p.scheme, "gs");
    assert_eq!(p.authority, "b");
    assert_eq!(p.object_path, "k.pmtiles");
}

#[test]
fn parsed_uri_file_strips_leading_slash() {
    let p = ParsedUri::parse("file:///tmp/x.pmtiles").unwrap();
    assert_eq!(p.scheme, "file");
    assert_eq!(p.authority, "");
    assert_eq!(p.object_path, "tmp/x.pmtiles");
}

#[test]
fn parsed_uri_https_splits_host_and_path() {
    let p = ParsedUri::parse("https://example.org/tiles/world.pmtiles").unwrap();
    assert_eq!(p.scheme, "https");
    assert_eq!(p.authority, "example.org");
    assert_eq!(p.object_path, "tiles/world.pmtiles");
}

#[test]
fn parsed_uri_rejects_missing_scheme() {
    let err = ParsedUri::parse("just-a-path.pmtiles").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parsed_uri_rejects_unknown_scheme() {
    let err = ParsedUri::parse("ftp://host/file.pmtiles").unwrap_err();
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[test]
fn parsed_uri_rejects_empty_bucket_or_key() {
    assert!(matches!(
        ParsedUri::parse("s3:///key").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
    assert!(matches!(
        ParsedUri::parse("s3://bucket/").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
}

#[test]
fn parsed_uri_rejects_https_without_host() {
    assert!(matches!(
        ParsedUri::parse("https:///path").unwrap_err(),
        SourceError::InvalidBinding(_)
    ));
}

#[test]
fn allow_http_is_off_by_default() {
    let s = PmtilesRasterSource::default();
    assert!(!s.allow_http());
}

#[test]
fn allow_http_can_be_enabled() {
    let s = PmtilesRasterSource::new(true);
    assert!(s.allow_http());
}
