//! Object-store-backed PMTiles v3 raster source adapter.
//!
//! Implements [`mars_source::RasterSource`] against any [`object_store`]
//! backend (S3, GCS, Azure, local files, HTTP). Tile bytes are pulled via
//! the range-read path the `pmtiles` crate's [`pmtiles::AsyncPmTilesReader`]
//! already drives — header + directory + tile body, all served from
//! `Bytes::slice` over object_store range fetches. No full-file pull.
//!
//! ## Tile addressing
//!
//! PMTiles v3 archives are XYZ-addressed and store their own pyramid; the
//! header advertises `min_zoom` / `max_zoom` and the tile body's
//! `content_type` (PNG / JPEG / WebP / AVIF) is taken straight from the
//! archive header. The bin-side binding's `max_level` is advisory — out-of-
//! range tiles surface as [`mars_source::SourceError::TileAbsent`] anyway,
//! the same shape as missing entries in the directory.
//!
//! Raster PMTiles archives are written with `tile_compression = None` per
//! the v3 spec (PNG / JPEG / WebP all self-compress); a non-`None`
//! compression on the header is rejected up front rather than wrapped in
//! a lazy decompressor that pulls in brotli / zstd runtime deps.
//!
//! ## Locator format
//!
//! `RasterBinding.locator` is a URI:
//!
//! * `file://<absolute_path>.pmtiles`
//! * `s3://<bucket>/<key>`
//! * `gs://<bucket>/<key>`
//! * `https://<host>/<path>`
//! * `http://<host>/<path>` (only if `allow_http` was enabled at construction)
//!
//! One [`PmtilesRasterSource`] instance can back any number of distinct
//! collections — archive readers (header + root directory state) are
//! pooled per locator so repeat tiles on the same archive don't re-read
//! the header. Each archive open builds a fresh object_store backend; the
//! backend itself (reqwest / aws-sdk) pools its own connections, and a
//! production config has tens of pmtiles locators at most.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use object_store::ObjectStore;
use object_store::aws::AmazonS3Builder;
use object_store::client::ClientOptions;
use object_store::gcp::GoogleCloudStorageBuilder;
use object_store::http::HttpBuilder;
use object_store::local::LocalFileSystem;
use object_store::path::Path as OsPath;
use pmtiles::{AsyncPmTilesReader, Compression, ObjectStoreBackend, TileCoord as PmTileCoord};
use tokio::sync::RwLock;

/// PMTiles raster source. Implements [`RasterSource`] by driving the
/// `pmtiles` crate's async reader over an object-store backend.
///
/// Per-archive readers are pooled internally, so a single instance can be
/// shared (Arc-cloned) across as many collections as the config has
/// PMTiles raster layers.
pub struct PmtilesRasterSource {
    readers: RwLock<HashMap<String, Arc<ArchiveHandle>>>,
    allow_http: bool,
}

impl std::fmt::Debug for PmtilesRasterSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PmtilesRasterSource")
            .field("allow_http", &self.allow_http)
            .finish_non_exhaustive()
    }
}

impl Default for PmtilesRasterSource {
    fn default() -> Self {
        Self::new(false)
    }
}

impl PmtilesRasterSource {
    /// Construct an empty source. `allow_http` controls whether plain
    /// `http://` URIs (no TLS) are routed through `object_store`'s HTTP
    /// backend. Defaults to false in [`Default`] — same secure-by-default
    /// posture as the COG and vectorfile adapters.
    #[must_use]
    pub fn new(allow_http: bool) -> Self {
        Self {
            readers: RwLock::new(HashMap::new()),
            allow_http,
        }
    }

    /// Whether plain `http://` pmtiles locators are accepted by this
    /// instance. Exposed for composition-root tests; production code branches
    /// on the config value, not the source.
    #[must_use]
    pub fn allow_http(&self) -> bool {
        self.allow_http
    }

    async fn archive(&self, locator: &str) -> Result<Arc<ArchiveHandle>, SourceError> {
        if let Some(h) = self.readers.read().await.get(locator) {
            return Ok(h.clone());
        }
        let parsed = ParsedUri::parse(locator)?;
        let store = build_store(&parsed, self.allow_http)?;
        let path = OsPath::from(parsed.object_path.as_str());
        let backend = ObjectStoreBackend::new(store, path);
        let reader = AsyncPmTilesReader::try_from_source(backend)
            .await
            .map_err(|e| SourceError::backend("pmtiles.open", PmtErr(e.to_string())))?;
        let header = reader.get_header();
        if header.tile_compression != Compression::None {
            return Err(SourceError::backend_msg(
                "pmtiles.header.tile_compression_unsupported",
                format!(
                    "pmtiles archive at {locator:?} reports tile_compression={:?}; \
                     only Compression::None is supported (raster pmtiles self-compress)",
                    header.tile_compression,
                ),
            ));
        }
        let content_type = header.tile_type.content_type();
        let handle = Arc::new(ArchiveHandle { reader, content_type });
        let mut w = self.readers.write().await;
        if let Some(existing) = w.get(locator) {
            return Ok(existing.clone());
        }
        w.insert(locator.to_owned(), handle.clone());
        Ok(handle)
    }
}

/// Cached per-locator reader plus the resolved IANA content-type so the
/// hot path doesn't re-derive it per tile.
struct ArchiveHandle {
    reader: AsyncPmTilesReader<ObjectStoreBackend>,
    content_type: &'static str,
}

#[async_trait]
impl RasterSource for PmtilesRasterSource {
    async fn read_tile(&self, binding: &RasterBinding, z: u32, x: u32, y: u32) -> Result<RasterTile, SourceError> {
        if z > binding.max_level {
            return Err(SourceError::TileAbsent { z, x, y });
        }
        // pmtiles TileCoord takes z: u8; anything past z=31 is also outside
        // the 32-bit XYZ grid the spec covers, so map both overflow and
        // out-of-range to TileAbsent.
        let z_u8: u8 = u8::try_from(z).map_err(|_| SourceError::TileAbsent { z, x, y })?;
        let coord = PmTileCoord::new(z_u8, x, y).map_err(|_| SourceError::TileAbsent { z, x, y })?;
        let handle = self.archive(&binding.locator).await?;
        let bytes = handle
            .reader
            .get_tile(coord)
            .await
            .map_err(|e| SourceError::backend("pmtiles.get_tile", PmtErr(e.to_string())))?
            .ok_or(SourceError::TileAbsent { z, x, y })?;
        Ok(RasterTile::Encoded {
            bytes,
            content_type: handle.content_type,
        })
    }
}

/// Parsed URI: scheme, authority (bucket / host), and object path within
/// that backend. Mirrors the cog and vectorfile adapters — kept local rather
/// than shared because each adapter owns its own URI grammar and crossing
/// adapter boundaries to share a few lines is the kind of cross-adapter
/// coupling the hex check exists to prevent.
#[derive(Debug, Clone)]
struct ParsedUri {
    scheme: String,
    authority: String,
    object_path: String,
}

impl ParsedUri {
    fn parse(uri: &str) -> Result<Self, SourceError> {
        let (scheme, rest) = uri
            .split_once("://")
            .ok_or_else(|| SourceError::InvalidBinding(format!("pmtiles locator missing scheme: {uri:?}")))?;
        let scheme = scheme.to_ascii_lowercase();
        match scheme.as_str() {
            "s3" | "gs" => {
                let (bucket, key) = rest.split_once('/').ok_or_else(|| {
                    SourceError::InvalidBinding(format!("pmtiles locator missing bucket/key: {uri:?}"))
                })?;
                if bucket.is_empty() || key.is_empty() {
                    return Err(SourceError::InvalidBinding(format!(
                        "pmtiles locator has empty bucket or key: {uri:?}"
                    )));
                }
                Ok(Self {
                    scheme,
                    authority: bucket.to_string(),
                    object_path: key.to_string(),
                })
            }
            "file" => {
                // strip a single leading slash so the path is relative to
                // object_store::LocalFileSystem's root ("/"); cog and
                // vectorfile do the same.
                let path = rest.strip_prefix('/').unwrap_or(rest).to_string();
                Ok(Self {
                    scheme,
                    authority: String::new(),
                    object_path: path,
                })
            }
            "http" | "https" => {
                let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
                if host.is_empty() {
                    return Err(SourceError::InvalidBinding(format!(
                        "pmtiles locator missing host: {uri:?}"
                    )));
                }
                Ok(Self {
                    scheme,
                    authority: host.to_string(),
                    object_path: path.to_string(),
                })
            }
            other => Err(SourceError::InvalidBinding(format!(
                "pmtiles locator unsupported scheme {other:?}: {uri:?}"
            ))),
        }
    }
}

fn build_store(parsed: &ParsedUri, allow_http: bool) -> Result<Box<dyn ObjectStore>, SourceError> {
    match parsed.scheme.as_str() {
        "s3" => {
            let mut b = AmazonS3Builder::from_env().with_bucket_name(&parsed.authority);
            if let Ok(region) = std::env::var("AWS_REGION").or_else(|_| std::env::var("AWS_DEFAULT_REGION")) {
                b = b.with_region(region);
            }
            let store = b
                .build()
                .map_err(|e| SourceError::backend("pmtiles.store.s3_build", e))?;
            Ok(Box::new(store))
        }
        "gs" => {
            let store = GoogleCloudStorageBuilder::from_env()
                .with_bucket_name(&parsed.authority)
                .build()
                .map_err(|e| SourceError::backend("pmtiles.store.gs_build", e))?;
            Ok(Box::new(store))
        }
        "file" => Ok(Box::new(LocalFileSystem::new())),
        "http" | "https" => {
            let url = format!("{}://{}", parsed.scheme, parsed.authority);
            let store = HttpBuilder::new()
                .with_url(url)
                .with_client_options(ClientOptions::new().with_allow_http(allow_http))
                .build()
                .map_err(|e| SourceError::backend("pmtiles.store.http_build", e))?;
            Ok(Box::new(store))
        }
        _ => Err(SourceError::InvalidBinding(format!(
            "pmtiles locator unsupported scheme: {}://{}",
            parsed.scheme, parsed.authority
        ))),
    }
}

/// Newtype wrapper so a `pmtiles` error string can ride in
/// `SourceError::Backend.source` without forcing a direct port-level
/// dependency on the pmtiles library.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct PmtErr(String);

#[cfg(test)]
mod tests;
