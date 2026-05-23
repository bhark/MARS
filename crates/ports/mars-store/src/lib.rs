//! port traits for artifact storage and manifest pub/sub.
//!
//! - [`ObjectStore`] - the shared, cloud-grade artifact bucket (S3 / R2 / GCS / FS).
//! - [`LocalCache`]  - the per-pod SSD cache (mirrored key layout, mmap-friendly).
//! - [`ManifestStore`] - publish, read, and watch the current manifest pointer
//!
//!
//! adapters live under `crates/adapters/mars-store-*`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use mars_types::{ArtifactKey, ContentHash, ImageFormat, MANIFEST_FORMAT_VERSION, Manifest};
use serde::Deserialize;

/// Errors from the storage subsystem.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The adapter does not implement this method yet (stub).
    #[error("not implemented: {what}")]
    NotImplemented {
        /// Human-readable name of the unimplemented operation.
        what: &'static str,
    },
    /// The object was not present in the store.
    #[error("object not found: {0}")]
    NotFound(ArtifactKey),
    /// Backend / transport error.
    #[error("backend error: {0}")]
    Backend(String),
    /// Transient backend error (network blip, throttling). Callers may retry
    /// after backoff. Adapters opt in by mapping known-retriable errors here
    /// instead of [`StoreError::Backend`].
    #[error("transient backend error: {0}")]
    Transient(String),
    /// Content hash mismatch on read (corruption or wrong version pointer).
    #[error("content hash mismatch for {key}")]
    HashMismatch {
        /// Key whose contents did not match the expected hash.
        key: ArtifactKey,
    },
    /// Manifest envelope is at a `format_version` this binary cannot decode.
    #[error("unsupported manifest format_version {found}; this binary supports {supported}")]
    UnsupportedManifestVersion {
        /// `format_version` read from the manifest body.
        found: u32,
        /// Highest `format_version` this binary understands.
        supported: u32,
    },
}

/// Decode a manifest body, gating on `format_version`. Single-pass on the
/// happy path; on parse failure, an inexpensive peek extracts `format_version`
/// so structural drift surfaces as [`StoreError::UnsupportedManifestVersion`]
/// rather than an opaque serde error.
pub fn decode_manifest(bytes: &[u8], context: &str) -> Result<Manifest, StoreError> {
    #[derive(Deserialize)]
    struct VersionPeek {
        format_version: u32,
    }
    match serde_json::from_slice::<Manifest>(bytes) {
        Ok(m) if m.format_version == MANIFEST_FORMAT_VERSION => Ok(m),
        Ok(m) => Err(StoreError::UnsupportedManifestVersion {
            found: m.format_version,
            supported: MANIFEST_FORMAT_VERSION,
        }),
        Err(parse_err) => {
            if let Ok(peek) = serde_json::from_slice::<VersionPeek>(bytes)
                && peek.format_version != MANIFEST_FORMAT_VERSION
            {
                return Err(StoreError::UnsupportedManifestVersion {
                    found: peek.format_version,
                    supported: MANIFEST_FORMAT_VERSION,
                });
            }
            Err(StoreError::Backend(format!("parse manifest {context}: {parse_err}")))
        }
    }
}

/// Read/write port for the shared artifact object store.
#[async_trait]
pub trait ObjectStore: Send + Sync + 'static {
    /// Fetch an object by key, verifying its content hash.
    async fn get(&self, key: &ArtifactKey, expected: ContentHash) -> Result<Bytes, StoreError>;

    /// Store an object under `key`. Returns the content hash actually written.
    async fn put(&self, key: &ArtifactKey, body: Bytes) -> Result<ContentHash, StoreError>;

    /// Delete an object.
    async fn delete(&self, key: &ArtifactKey) -> Result<(), StoreError>;

    /// List object keys under a prefix.
    async fn list(&self, prefix: &str) -> Result<Vec<ArtifactKey>, StoreError>;
}

/// Per-pod local SSD cache. Layout mirrors the object-store key layout.
#[async_trait]
pub trait LocalCache: Send + Sync + 'static {
    /// Returns the cached bytes for `key`, fetching through `origin` on miss.
    async fn get_or_fetch(
        &self,
        key: &ArtifactKey,
        expected: ContentHash,
        origin: &dyn ObjectStore,
    ) -> Result<Bytes, StoreError>;
}

/// Single port for manifest pub/sub. Publish, read, and watch on one trait
/// object; consumers hold one `Arc<dyn ManifestStore>`.
#[async_trait]
pub trait ManifestStore: Send + Sync + 'static {
    /// Write the manifest body and atomically swap `manifests/current`.
    /// Returns the version that was published.
    async fn publish(&self, manifest: &Manifest) -> Result<u64, StoreError>;

    /// Returns the current manifest, or `None` if none has been published yet.
    async fn current(&self) -> Result<Option<Manifest>, StoreError>;

    /// Stream of `Manifest` snapshots; the stream yields the current manifest
    /// once on subscribe, then again whenever the pointer changes.
    async fn watch(&self) -> Result<BoxStream<'static, Result<Manifest, StoreError>>, StoreError>;
}

/// Tile pyramid coordinate (TMS), addressed by `(z, x, y)`. `y` follows the
/// XYZ / TMS axis the caller has already committed to: MBTiles flips at
/// serialisation time, PMTiles encodes XYZ directly, callers convert at the
/// seam. The sink itself only stores what it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileCoord {
    /// Zoom level (0..=24 in practice).
    pub z: u8,
    /// Tile column.
    pub x: u32,
    /// Tile row (XYZ orientation: 0 at the top).
    pub y: u32,
}

/// Axis convention for tile row addressing. MBTiles stores rows TMS-flipped
/// (0 at the bottom); PMTiles, XYZ slippy maps, and most web clients use
/// XYZ (0 at the top). The sink declares which convention its inputs use so
/// the writer can flip once at the seam rather than spreading the rule
/// across call sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileAxis {
    /// row 0 at the top (XYZ / slippy convention).
    Xyz,
    /// row 0 at the bottom (TMS convention).
    Tms,
}

/// Pyramid-level metadata written once before any tile, used by sinks that
/// embed it in the output (e.g. MBTiles `metadata` table, PMTiles header).
#[derive(Debug, Clone)]
pub struct TileSinkMetadata {
    /// Human-readable layer name.
    pub name: String,
    /// Encoded tile format. Sinks rely on it to pick a sensible default
    /// content-type / `format` entry.
    pub format: ImageFormat,
    /// Inclusive zoom range. Sinks that store it (PMTiles) consult both
    /// fields; sinks that derive it from data (MBTiles) treat the bounds as
    /// a hint and still emit what was actually written.
    pub min_zoom: u8,
    /// See `min_zoom`.
    pub max_zoom: u8,
    /// WGS84 bounds `(min_lon, min_lat, max_lon, max_lat)`. `None` lets the
    /// sink skip writing bounds metadata entirely.
    pub bounds: Option<(f64, f64, f64, f64)>,
    /// Optional human-readable description.
    pub description: Option<String>,
    /// Optional attribution string.
    pub attribution: Option<String>,
}

/// Streaming writer for a tile pyramid (MBTiles, PMTiles, ...). Callers
/// invoke `put_tile` once per tile, then `finish` exactly once; subsequent
/// `put_tile` after `finish` returns [`StoreError::Backend`].
///
/// Sinks own their on-disk layout entirely; the port carries the minimum
/// (coordinates + bytes) needed to drive that layout. Single-file sinks are
/// the common case so the trait is not async (PMTiles streaming finalize and
/// SQLite both block); callers wrap in `spawn_blocking` when integrating with
/// a tokio runtime.
///
/// Not `Send`: a tile sink is a single-writer chokepoint and some backends
/// (PMTiles, for instance) hold non-Send compressors internally. Callers that
/// need to hand the sink across threads should park it on a dedicated worker
/// thread and drive it via a channel.
pub trait TileSink: 'static {
    /// Append a tile. Order is arbitrary; sinks that need ordering buffer
    /// internally.
    fn put_tile(&mut self, coord: TileCoord, body: Bytes) -> Result<(), StoreError>;

    /// Finalise the output (write footer, vacuum the index, commit). After
    /// this returns, the sink must not be reused. Always called exactly once
    /// per writer; dropping a sink without calling `finish` is a bug and may
    /// leave the on-disk file in a half-written state.
    fn finish(self: Box<Self>) -> Result<(), StoreError>;
}

/// In-memory implementations of the store ports for unit / integration tests.
/// Enabled by the `test-utils` feature or when compiling `mars-store` tests.
#[cfg(any(test, feature = "test-utils"))]
pub mod mem;
