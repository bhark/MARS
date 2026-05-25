//! Object-store-backed Cloud Optimized GeoTIFF (COG) raster source adapter.
//!
//! Implements [`mars_source::RasterSource`] against any [`object_store`]
//! backend (S3, GCS, Azure, local files, HTTP). Tiles are fetched via range
//! reads against the COG's IFD tile offset / byte count tables, never a
//! full-file pull — the on-the-wire cost per tile is `O(tile-bytes)`, not
//! `O(image-bytes)`.
//!
//! ## Tiling assumption (v1)
//!
//! For now the COG is assumed to be written with the slippy-map / Web Mercator
//! aligned tiling scheme (the output of `gdal_translate -of COG
//! -co TILING_SCHEME=GoogleMapsCompatible`):
//!
//! * IFD 0 is the highest-resolution level, covering the same `(x, y)` grid
//!   as the source's advertised `max_level`.
//! * Each subsequent IFD halves the resolution: IFD `k` corresponds to zoom
//!   `max_level - k`.
//! * Tile `(x, y)` within an IFD is the global slippy-map tile address at
//!   that zoom (i.e. the COG starts at the slippy-map origin and any
//!   request outside the IFD's tile grid surfaces as
//!   [`mars_source::SourceError::TileAbsent`]).
//!
//! Generic GeoTIFF georeferencing (arbitrary CRS / origin via
//! `ModelTiepoint` + `ModelPixelScale` reprojection per request) is a
//! deliberate follow-up: see the streaming-georef ticket. The assumption
//! above is what every public "COG tile server" reference implementation
//! ships (titiler / rio-cogeo / GDAL's COG driver default).
//!
//! ## Locator format
//!
//! `RasterBinding.locator` is a URI:
//!
//! * `file://<absolute_path>.tif`
//! * `s3://<bucket>/<key>`
//! * `gs://<bucket>/<key>`
//! * `https://<host>/<path>` (object_store HTTP backend; per-host, like vectorfile)
//! * `http://<host>/<path>` (only if `allow_http` was enabled when constructing the source)
//!
//! One [`CogRasterSource`] instance can back any number of distinct
//! collections — backend stores are cached per `(scheme, authority)` and TIFF
//! metadata is cached per locator URI so repeat tiles on the same COG don't
//! re-read the IFD chain.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use async_tiff::TIFF;
use async_tiff::metadata::TiffMetadataReader;
use async_tiff::metadata::cache::ReadaheadMetadataCache;
use async_tiff::reader::{AsyncFileReader, ObjectReader};
use async_trait::async_trait;
use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use object_store::ObjectStore;
use object_store::aws::AmazonS3Builder;
use object_store::client::ClientOptions;
use object_store::gcp::GoogleCloudStorageBuilder;
use object_store::http::HttpBuilder;
use object_store::local::LocalFileSystem;
use object_store::path::Path as OsPath;
use tokio::sync::RwLock;

mod encode;

pub use encode::EncodeError;

/// COG raster source. Implements [`RasterSource`] by range-reading tile
/// offsets out of the IFD chain via [`async_tiff`] and the `object_store`
/// crate.
///
/// Stores and per-COG metadata are pooled internally, so it's safe to clone
/// the source freely or hand the same `Arc<CogRasterSource>` to many
/// collections.
pub struct CogRasterSource {
    stores: RwLock<HashMap<StoreKey, Arc<dyn ObjectStore>>>,
    metadata: RwLock<HashMap<String, Arc<CogHandle>>>,
    allow_http: bool,
}

impl std::fmt::Debug for CogRasterSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CogRasterSource")
            .field("allow_http", &self.allow_http)
            .finish_non_exhaustive()
    }
}

impl Default for CogRasterSource {
    fn default() -> Self {
        Self::new(false)
    }
}

impl CogRasterSource {
    /// Construct an empty source. `allow_http` controls whether plain
    /// `http://` URIs (no TLS) are routed through `object_store`'s HTTP
    /// backend. Defaults to false in [`Default`] for the same secure-by-default
    /// posture used by the vector-file adapter.
    #[must_use]
    pub fn new(allow_http: bool) -> Self {
        Self {
            stores: RwLock::new(HashMap::new()),
            metadata: RwLock::new(HashMap::new()),
            allow_http,
        }
    }

    /// Whether plain `http://` cog locators are accepted by this instance.
    /// Exposed for composition-root tests; production code branches on the
    /// config value, not the source.
    #[must_use]
    pub fn allow_http(&self) -> bool {
        self.allow_http
    }

    async fn resolve_store(&self, parsed: &ParsedUri) -> Result<Arc<dyn ObjectStore>, SourceError> {
        let key = StoreKey {
            scheme: parsed.scheme.clone(),
            authority: parsed.authority.clone(),
        };
        if let Some(s) = self.stores.read().await.get(&key) {
            return Ok(s.clone());
        }
        let store = build_store(parsed, self.allow_http)?;
        let mut w = self.stores.write().await;
        // re-check under write lock in case a peer raced us.
        if let Some(existing) = w.get(&key) {
            return Ok(existing.clone());
        }
        w.insert(key, store.clone());
        Ok(store)
    }

    async fn handle(&self, locator: &str) -> Result<Arc<CogHandle>, SourceError> {
        if let Some(h) = self.metadata.read().await.get(locator) {
            return Ok(h.clone());
        }
        let parsed = ParsedUri::parse(locator)?;
        let store = self.resolve_store(&parsed).await?;
        let path = OsPath::from(parsed.object_path.as_str());
        let reader: Arc<dyn AsyncFileReader> = Arc::new(ObjectReader::new(store, path));
        let cache = ReadaheadMetadataCache::new(reader.clone());
        let mut meta = TiffMetadataReader::try_open(&cache)
            .await
            .map_err(|e| SourceError::backend("cog.meta.open", AsyncTiffErr(e.to_string())))?;
        let ifds = meta
            .read_all_ifds(&cache)
            .await
            .map_err(|e| SourceError::backend("cog.meta.ifds", AsyncTiffErr(e.to_string())))?;
        if ifds.is_empty() {
            return Err(SourceError::backend_msg(
                "cog.meta.no_ifds",
                format!("COG at {locator:?} exposes no IFDs"),
            ));
        }
        let tiff = TIFF::new(ifds, meta.endianness());
        let handle = Arc::new(CogHandle { tiff, reader });
        let mut w = self.metadata.write().await;
        if let Some(existing) = w.get(locator) {
            return Ok(existing.clone());
        }
        w.insert(locator.to_owned(), handle.clone());
        Ok(handle)
    }
}

/// Cached per-locator TIFF metadata plus the reader used to range-fetch
/// tile bodies on demand.
struct CogHandle {
    tiff: TIFF,
    reader: Arc<dyn AsyncFileReader>,
}

#[async_trait]
impl RasterSource for CogRasterSource {
    async fn read_tile(&self, binding: &RasterBinding, z: u32, x: u32, y: u32) -> Result<RasterTile, SourceError> {
        if z > binding.max_level {
            return Err(SourceError::TileAbsent { z, x, y });
        }
        let handle = self.handle(&binding.locator).await?;
        let ifd_idx = (binding.max_level - z) as usize;
        let ifd = handle
            .tiff
            .ifds()
            .get(ifd_idx)
            .ok_or(SourceError::TileAbsent { z, x, y })?;

        // verify the tile coordinates fall inside this IFD's tile grid.
        // image_width / image_height + tile_width / tile_height are all u32 in
        // async-tiff. divide-round-up matches how COG writers lay out the
        // right / bottom edges (partial tiles still count).
        let tile_w = ifd
            .tile_width()
            .ok_or_else(|| SourceError::backend_msg("cog.tile.no_tile_width", "COG IFD missing TileWidth tag"))?;
        let tile_h = ifd
            .tile_height()
            .ok_or_else(|| SourceError::backend_msg("cog.tile.no_tile_height", "COG IFD missing TileLength tag"))?;
        let tiles_x = u32::from(tile_w != 0) * ifd.image_width().div_ceil(tile_w);
        let tiles_y = u32::from(tile_h != 0) * ifd.image_height().div_ceil(tile_h);
        if x >= tiles_x || y >= tiles_y {
            return Err(SourceError::TileAbsent { z, x, y });
        }
        // GDAL stores nodata as a free-form ASCII string in tag 42113;
        // parse defensively and pass through verbatim - upstream junk
        // shouldn't fail the read, the runtime just treats it as "no
        // nodata sentinel".
        let nodata = ifd.gdal_nodata().and_then(|s| s.trim().parse::<f64>().ok());

        let tile = ifd
            .fetch_tile(x as usize, y as usize, handle.reader.as_ref())
            .await
            .map_err(|e| SourceError::backend("cog.tile.fetch", AsyncTiffErr(e.to_string())))?;
        let array = tile
            .decode(&Default::default())
            .map_err(|e| SourceError::backend("cog.tile.decode", AsyncTiffErr(e.to_string())))?;

        encode::array_to_tile(&array, nodata).map_err(|e| SourceError::backend("cog.tile.encode", e))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StoreKey {
    scheme: String,
    authority: String,
}

/// Parsed URI: scheme, authority (bucket / host), and object path within
/// that backend. Mirrors `mars-source-vectorfile::fetch::ParsedUri` — kept
/// here rather than shared because each adapter owns its own URI grammar
/// and crossing adapter boundaries to share three lines is the kind of
/// cross-adapter coupling the hex check exists to prevent.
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
            .ok_or_else(|| SourceError::InvalidBinding(format!("cog locator missing scheme: {uri:?}")))?;
        let scheme = scheme.to_ascii_lowercase();
        match scheme.as_str() {
            "s3" | "gs" => {
                let (bucket, key) = rest
                    .split_once('/')
                    .ok_or_else(|| SourceError::InvalidBinding(format!("cog locator missing bucket/key: {uri:?}")))?;
                if bucket.is_empty() || key.is_empty() {
                    return Err(SourceError::InvalidBinding(format!(
                        "cog locator has empty bucket or key: {uri:?}"
                    )));
                }
                Ok(Self {
                    scheme,
                    authority: bucket.to_string(),
                    object_path: key.to_string(),
                })
            }
            "file" => {
                // file://<absolute_path>. object_store::LocalFileSystem is
                // rooted at "/", so strip a single leading slash to leave
                // a relative path inside the backend (object_store strips it
                // internally too, but staying explicit avoids surprises on
                // Windows-style absolute paths).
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
                        "cog locator missing host: {uri:?}"
                    )));
                }
                Ok(Self {
                    scheme,
                    authority: host.to_string(),
                    object_path: path.to_string(),
                })
            }
            other => Err(SourceError::InvalidBinding(format!(
                "cog locator unsupported scheme {other:?}: {uri:?}"
            ))),
        }
    }
}

fn build_store(parsed: &ParsedUri, allow_http: bool) -> Result<Arc<dyn ObjectStore>, SourceError> {
    match parsed.scheme.as_str() {
        "s3" => {
            let mut b = AmazonS3Builder::from_env().with_bucket_name(&parsed.authority);
            if let Ok(region) = std::env::var("AWS_REGION").or_else(|_| std::env::var("AWS_DEFAULT_REGION")) {
                b = b.with_region(region);
            }
            let store = b.build().map_err(|e| SourceError::backend("cog.store.s3_build", e))?;
            Ok(Arc::new(store))
        }
        "gs" => {
            let store = GoogleCloudStorageBuilder::from_env()
                .with_bucket_name(&parsed.authority)
                .build()
                .map_err(|e| SourceError::backend("cog.store.gs_build", e))?;
            Ok(Arc::new(store))
        }
        "file" => Ok(Arc::new(LocalFileSystem::new())),
        "http" | "https" => {
            let url = format!("{}://{}", parsed.scheme, parsed.authority);
            let store = HttpBuilder::new()
                .with_url(url)
                .with_client_options(ClientOptions::new().with_allow_http(allow_http))
                .build()
                .map_err(|e| SourceError::backend("cog.store.http_build", e))?;
            Ok(Arc::new(store))
        }
        _ => Err(SourceError::InvalidBinding(format!(
            "cog locator unsupported scheme: {}://{}",
            parsed.scheme, parsed.authority
        ))),
    }
}

/// Newtype wrapper so an `async_tiff` error string can be carried in
/// `SourceError::Backend.source` without forcing a direct port-level
/// dependency on the COG library.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct AsyncTiffErr(String);

#[cfg(test)]
mod tests;
