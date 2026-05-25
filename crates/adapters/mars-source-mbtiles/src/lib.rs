//! MBTiles 1.3 raster source adapter.
//!
//! Implements [`mars_source::RasterSource`] against a local SQLite-backed
//! `.mbtiles` archive. The on-disk schema follows the [MBTiles 1.3 spec][spec]:
//!
//! * `tiles(zoom_level, tile_column, tile_row, tile_data)` keyed uniquely.
//! * `metadata(name, value)` carrying at minimum `format` (png / jpg / webp).
//!
//! MBTiles stores rows in TMS y-axis (origin at the south); slippy-map / XYZ
//! callers number y from the north. The port's `read_tile(z, x, y)` takes
//! slippy y, so this adapter flips with `y_tms = (2^z - 1) - y_xyz` before
//! the lookup.
//!
//! ## Locator format
//!
//! `RasterBinding.locator` is a URI:
//!
//! * `file://<absolute_path>.mbtiles`
//!
//! No remote backend is wired here - MBTiles is a single file; remote tile
//! pyramids belong in `mars-source-xyz` (HTTP) or a dedicated PMTiles adapter.
//!
//! ## Pooling
//!
//! One [`MbtilesRasterSource`] instance can back any number of distinct
//! collections. SQLite connections are opened lazily on the first read for a
//! given locator and pooled inside the source so repeat lookups skip the
//! re-open cost. Each pooled connection is wrapped in a [`parking_lot::Mutex`]
//! because [`rusqlite::Connection`] is `Send` but not `Sync`; the lookup
//! itself is a single indexed read so contention is small in practice.
//!
//! [spec]: https://github.com/mapbox/mbtiles-spec/blob/master/1.3/spec.md

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use mars_source::{RasterBinding, RasterSource, RasterTile, SourceError};
use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use tokio::sync::RwLock;

/// MBTiles raster source. Implements [`RasterSource`] by indexed lookups on
/// the `tiles` table of a SQLite-backed `.mbtiles` archive.
pub struct MbtilesRasterSource {
    handles: RwLock<HashMap<String, Arc<MbtilesHandle>>>,
}

impl std::fmt::Debug for MbtilesRasterSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MbtilesRasterSource").finish_non_exhaustive()
    }
}

impl Default for MbtilesRasterSource {
    fn default() -> Self {
        Self::new()
    }
}

impl MbtilesRasterSource {
    /// Construct an empty source. Connections are opened lazily as
    /// [`RasterSource::read_tile`] is called.
    #[must_use]
    pub fn new() -> Self {
        Self {
            handles: RwLock::new(HashMap::new()),
        }
    }

    async fn handle(&self, locator: &str) -> Result<Arc<MbtilesHandle>, SourceError> {
        if let Some(h) = self.handles.read().await.get(locator) {
            return Ok(h.clone());
        }
        let path = parse_file_locator(locator)?;
        // open once outside the write lock so a slow open doesn't starve
        // other locators. spawn_blocking keeps the sync open() off the
        // async reactor.
        let path_for_open = path.clone();
        let conn = tokio::task::spawn_blocking(move || open_readonly(&path_for_open))
            .await
            .map_err(|e| SourceError::backend("mbtiles.open.join", JoinErr(e.to_string())))??;
        let format = read_format(&conn)?;
        let handle = Arc::new(MbtilesHandle {
            conn: Mutex::new(conn),
            content_type: format.content_type(),
        });
        let mut w = self.handles.write().await;
        if let Some(existing) = w.get(locator) {
            return Ok(existing.clone());
        }
        w.insert(locator.to_owned(), handle.clone());
        Ok(handle)
    }
}

/// Pooled per-locator SQLite handle plus the cached content type advertised
/// by the file's metadata.
struct MbtilesHandle {
    conn: Mutex<Connection>,
    content_type: &'static str,
}

#[async_trait]
impl RasterSource for MbtilesRasterSource {
    async fn read_tile(&self, binding: &RasterBinding, z: u32, x: u32, y: u32) -> Result<RasterTile, SourceError> {
        if z > binding.max_level {
            return Err(SourceError::TileAbsent { z, x, y });
        }
        let y_tms = flip_y_xyz_to_tms(z, y).ok_or(SourceError::TileAbsent { z, x, y })?;
        let handle = self.handle(&binding.locator).await?;
        let bytes = {
            let conn = handle.conn.lock();
            lookup_tile(&conn, z, x, y_tms)
                .map_err(|e| SourceError::backend("mbtiles.tile.read", SqliteErr(e.to_string())))?
        };
        match bytes {
            Some(b) => Ok(RasterTile::Encoded {
                bytes: Bytes::from(b),
                content_type: handle.content_type,
            }),
            None => Err(SourceError::TileAbsent { z, x, y }),
        }
    }
}

fn parse_file_locator(uri: &str) -> Result<PathBuf, SourceError> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or_else(|| SourceError::InvalidBinding(format!("mbtiles locator must use file:// scheme: {uri:?}")))?;
    if rest.is_empty() {
        return Err(SourceError::InvalidBinding(format!(
            "mbtiles locator has empty path: {uri:?}"
        )));
    }
    Ok(PathBuf::from(rest))
}

fn open_readonly(path: &std::path::Path) -> Result<Connection, SourceError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
    Connection::open_with_flags(path, flags)
        .map_err(|e| SourceError::backend("mbtiles.open", SqliteErr(format!("open {}: {e}", path.display()))))
}

/// Image format advertised by the `metadata` table. MBTiles 1.3 enumerates
/// `pbf`, `png`, `jpg`, `webp`; `pbf` is vector-tile and not a raster source.
#[derive(Debug, Clone, Copy)]
enum MbtilesFormat {
    Png,
    Jpeg,
    Webp,
}

impl MbtilesFormat {
    const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }
}

fn read_format(conn: &Connection) -> Result<MbtilesFormat, SourceError> {
    let value: Option<String> = conn
        .query_row("SELECT value FROM metadata WHERE name = 'format'", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(|e| SourceError::backend("mbtiles.meta.format", SqliteErr(e.to_string())))?;
    // default to PNG when metadata.format is absent: the spec marks `format`
    // as required but plenty of older mbtiles files omit it, and PNG is the
    // common case for raster pyramids.
    let normalised = value.as_deref().map(|v| v.trim().to_ascii_lowercase());
    match normalised.as_deref() {
        Some("png") | None => Ok(MbtilesFormat::Png),
        Some("jpg" | "jpeg") => Ok(MbtilesFormat::Jpeg),
        Some("webp") => Ok(MbtilesFormat::Webp),
        // pbf is vector-tile; any other string is unknown. either way it's not
        // raster bytes we can pass through, so treat as an invalid binding
        // rather than a transient backend fault.
        Some(other) => Err(SourceError::InvalidBinding(format!(
            "mbtiles metadata.format={other:?} is not a raster encoding"
        ))),
    }
}

fn lookup_tile(conn: &Connection, z: u32, x: u32, y_tms: u32) -> rusqlite::Result<Option<Vec<u8>>> {
    conn.query_row(
        "SELECT tile_data FROM tiles \
         WHERE zoom_level = ?1 AND tile_column = ?2 AND tile_row = ?3",
        params![z as i64, x as i64, y_tms as i64],
        |row| row.get::<_, Vec<u8>>(0),
    )
    .optional()
}

/// XYZ y -> TMS y. Returns `None` if the input is out of range for the zoom
/// (caller treats it as `TileAbsent` rather than producing a wrong row).
fn flip_y_xyz_to_tms(z: u32, y: u32) -> Option<u32> {
    if z >= 32 {
        // 2^32 overflows u32; out of practical range for any tile pyramid.
        return None;
    }
    let edge = 1u32 << z;
    if y >= edge {
        return None;
    }
    Some(edge - 1 - y)
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct SqliteErr(String);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct JoinErr(String);

#[cfg(test)]
mod tests;
