//! end-to-end coverage of `CogRasterSource::read_tile` against a real COG
//! fixture on the local filesystem (`file://` scheme).
//!
//! The fixture is a 64x64 RGB ramp written by `gdal_translate -of COG
//! -co BLOCKSIZE=32 -co COMPRESS=DEFLATE`. It exposes two IFDs:
//!
//!   IFD0: 64x64 image,  32x32 tiles -> 2x2 tile grid
//!   IFD1: 32x32 image, 128x128 tiles -> 1x1 tile grid (one overview)
//!
//! With `max_level = 5` in the binding, IFD0 maps to z=5 and IFD1 to z=4.
//! Anything outside `[z=4, z=5]` or outside the IFD's tile grid is a
//! `TileAbsent`. The decoded tiles come back as 8-bit RGB PNGs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use mars_source_cog::CogRasterSource;
use mars_types::{CrsCode, SourceCollectionId};

fn fixture_uri() -> String {
    // tests/fixtures/sample.tif relative to the crate root.
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests");
    p.push("fixtures");
    p.push("sample.tif");
    format!("file://{}", p.display())
}

fn binding() -> RasterBinding {
    RasterBinding {
        collection: SourceCollectionId::new("cog_sample"),
        locator: fixture_uri(),
        source_crs: CrsCode::new("EPSG:3857"),
        tile_size: 32,
        // IFD0 is the highest-res -> mapped to z=5. IFD1 is one overview -> z=4.
        max_level: 5,
    }
}

fn expect_encoded_png(tile: RasterTile) -> bytes::Bytes {
    match tile {
        RasterTile::Encoded { bytes, content_type } => {
            assert_eq!(content_type, "image/png");
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "expected PNG signature, got {:x?}",
                &bytes[..bytes.len().min(16)]
            );
            bytes
        }
        RasterTile::Scalar { samples, .. } => panic!("expected Encoded PNG, got Scalar {}", samples.kind()),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_returns_png_at_native_zoom() {
    let src = CogRasterSource::default();
    let tile = src.read_tile(&binding(), 5, 0, 0).await.expect("z=5 tile (0,0)");
    let _ = expect_encoded_png(tile);
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_returns_png_at_overview_zoom() {
    let src = CogRasterSource::default();
    let tile = src.read_tile(&binding(), 4, 0, 0).await.expect("z=4 overview tile");
    let _ = expect_encoded_png(tile);
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_covers_all_native_tiles() {
    // IFD0 has 2x2 tiles; every (x,y) in {0,1}x{0,1} must decode cleanly
    // and they should not be byte-for-byte identical (the fixture is a
    // gradient).
    let src = CogRasterSource::default();
    let mut payloads = Vec::new();
    for y in 0..2u32 {
        for x in 0..2u32 {
            let tile = src.read_tile(&binding(), 5, x, y).await.expect("tile decode");
            payloads.push(expect_encoded_png(tile));
        }
    }
    // sanity: at least two of the four tiles differ - the ramp is non-constant.
    let all_equal = payloads.windows(2).all(|w| w[0] == w[1]);
    assert!(!all_equal, "all four tiles encoded to identical bytes; gradient lost");
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_out_of_range_x_y_is_absent() {
    let src = CogRasterSource::default();
    let err = src.read_tile(&binding(), 5, 2, 0).await.expect_err("x out of range");
    assert!(matches!(err, SourceError::TileAbsent { z: 5, x: 2, y: 0 }));
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_zoom_above_max_level_is_absent() {
    let src = CogRasterSource::default();
    let err = src.read_tile(&binding(), 6, 0, 0).await.expect_err("z above max");
    assert!(matches!(err, SourceError::TileAbsent { z: 6, x: 0, y: 0 }));
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_zoom_below_lowest_ifd_is_absent() {
    // max_level=5, IFDs=2 -> ifd_idx = max_level - z; z=3 would need IFD index 2
    // which does not exist (only 0 and 1).
    let src = CogRasterSource::default();
    let err = src
        .read_tile(&binding(), 3, 0, 0)
        .await
        .expect_err("z below lowest IFD");
    assert!(matches!(err, SourceError::TileAbsent { z: 3, x: 0, y: 0 }));
}

#[tokio::test(flavor = "current_thread")]
async fn read_tile_caches_metadata_across_calls() {
    // single CogRasterSource serving multiple reads should reuse the open
    // TIFF metadata. We can't observe the cache directly, but two
    // successive reads with the same locator should both succeed and the
    // second one observes the metadata HashMap entry installed by the
    // first.
    let src = CogRasterSource::default();
    let _ = src.read_tile(&binding(), 5, 0, 0).await.expect("first");
    let _ = src.read_tile(&binding(), 5, 1, 1).await.expect("second");
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_uri_is_invalid_binding() {
    let src = CogRasterSource::default();
    let mut b = binding();
    b.locator = "not-a-uri".into();
    let err = src.read_tile(&b, 5, 0, 0).await.expect_err("bad uri");
    assert!(matches!(err, SourceError::InvalidBinding(_)));
}

#[tokio::test(flavor = "current_thread")]
async fn missing_file_surfaces_as_backend_error() {
    let src = CogRasterSource::default();
    let mut b = binding();
    b.locator = "file:///tmp/this-file-definitely-does-not-exist-xyz.tif".into();
    let err = src.read_tile(&b, 5, 0, 0).await.expect_err("missing file");
    match err {
        SourceError::Backend { what, .. } => {
            assert!(what.starts_with("cog."), "expected cog.* backend label, got {what:?}");
        }
        other => panic!("expected Backend error, got {other:?}"),
    }
}
