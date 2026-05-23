//! MBTiles tile sink.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use mars_store::{StoreError, TileAxis, TileCoord, TileSink, TileSinkMetadata};
use mars_types::ImageFormat;
use rusqlite::{Connection, params};

/// Construction options for [`MbtilesSink`].
#[derive(Debug, Clone)]
pub struct MbtilesSinkOptions {
    /// Pyramid metadata. Lands in the MBTiles `metadata` table.
    pub metadata: TileSinkMetadata,
    /// Axis convention of the caller-supplied `TileCoord.y`. MBTiles always
    /// stores TMS; XYZ inputs are flipped at insert time.
    pub axis: TileAxis,
}

/// MBTiles sink. Holds an open SQLite connection inside a transaction so
/// each insert is cheap; the transaction commits in [`TileSink::finish`].
pub struct MbtilesSink {
    conn: Connection,
    path: PathBuf,
    axis: TileAxis,
    /// drop-guard: set in `finish` so the rollback in `Drop` is a no-op.
    /// callers cannot misuse the sink because `finish` consumes `Box<Self>`.
    committed: bool,
}

impl MbtilesSink {
    /// Open `path` as a fresh MBTiles file (clobbering any prior contents)
    /// and write the metadata table.
    pub fn create(path: impl AsRef<Path>, opts: MbtilesSinkOptions) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| backend(format!("remove pre-existing mbtiles: {e}")))?;
        }
        let conn = Connection::open(&path).map_err(|e| backend(format!("open mbtiles {}: {e}", path.display())))?;
        apply_pragmas(&conn)?;
        create_schema(&conn)?;
        write_metadata(&conn, &opts.metadata)?;
        // bulk-insert transaction; commits on finish.
        conn.execute_batch("BEGIN")
            .map_err(|e| backend(format!("begin tx: {e}")))?;
        Ok(Self {
            conn,
            path,
            axis: opts.axis,
            committed: false,
        })
    }

    /// Path of the open file, useful for logging.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TileSink for MbtilesSink {
    fn put_tile(&mut self, coord: TileCoord, body: Bytes) -> Result<(), StoreError> {
        let row = match self.axis {
            TileAxis::Tms => coord.y,
            // xyz -> tms: invert against (2^z - 1). saturating sub guards
            // against y > max_row (callers' bug, not ours).
            TileAxis::Xyz => max_row_for_zoom(coord.z).saturating_sub(coord.y),
        };
        self.conn
            .execute(
                "INSERT OR REPLACE INTO tiles (zoom_level, tile_column, tile_row, tile_data) VALUES (?1, ?2, ?3, ?4)",
                params![coord.z as i64, coord.x as i64, row as i64, body.as_ref()],
            )
            .map_err(|e| backend(format!("insert tile z={} x={} y={}: {e}", coord.z, coord.x, coord.y)))?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), StoreError> {
        // mark committed before COMMIT so a failure mid-commit doesn't trigger
        // a redundant rollback in Drop. partial state on disk surfaces via the
        // returned error rather than being silently masked.
        self.committed = true;
        self.conn
            .execute_batch("COMMIT")
            .map_err(|e| backend(format!("commit tx: {e}")))?;
        // ANALYZE keeps the SQLite query planner honest for downstream readers
        // (martin, tippecanoe, ...) without forcing a full VACUUM. operators
        // wanting a compacted file can VACUUM out-of-band.
        self.conn
            .execute_batch("ANALYZE")
            .map_err(|e| backend(format!("analyze: {e}")))?;
        Ok(())
    }
}

impl Drop for MbtilesSink {
    fn drop(&mut self) {
        if !self.committed {
            // half-written file; roll the open tx back so it isn't left on
            // disk as a partially-loaded mbtiles that a reader would silently
            // accept.
            let _ = self.conn.execute_batch("ROLLBACK");
            tracing::warn!(
                path = %self.path.display(),
                "MbtilesSink dropped without finish(); transaction rolled back",
            );
        }
    }
}

fn apply_pragmas(conn: &Connection) -> Result<(), StoreError> {
    // bulk-load pragma set: WAL journal, off synchronous, large page cache.
    // safe for one-shot writes; readers see the final commit only.
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;\
         PRAGMA synchronous=OFF;\
         PRAGMA temp_store=MEMORY;\
         PRAGMA cache_size=-65536;\
         PRAGMA page_size=4096;",
    )
    .map_err(|e| backend(format!("pragmas: {e}")))?;
    Ok(())
}

fn create_schema(conn: &Connection) -> Result<(), StoreError> {
    // tables + indices mirror the MBTiles 1.3 spec exactly so readers like
    // martin / tippecanoe accept the file without coercion.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS metadata (name TEXT, value TEXT);\
         CREATE UNIQUE INDEX IF NOT EXISTS metadata_name ON metadata (name);\
         CREATE TABLE IF NOT EXISTS tiles (\
            zoom_level INTEGER, tile_column INTEGER, tile_row INTEGER, tile_data BLOB\
         );\
         CREATE UNIQUE INDEX IF NOT EXISTS tile_index ON tiles (zoom_level, tile_column, tile_row);",
    )
    .map_err(|e| backend(format!("create schema: {e}")))?;
    Ok(())
}

fn write_metadata(conn: &Connection, meta: &TileSinkMetadata) -> Result<(), StoreError> {
    let put = |k: &str, v: &str| -> Result<(), StoreError> {
        conn.execute(
            "INSERT OR REPLACE INTO metadata (name, value) VALUES (?1, ?2)",
            params![k, v],
        )
        .map_err(|e| backend(format!("metadata {k}: {e}")))?;
        Ok(())
    };
    put("name", &meta.name)?;
    put("format", mbtiles_format(meta.format))?;
    put("type", "overlay")?;
    put("version", "1.0")?;
    put("minzoom", &meta.min_zoom.to_string())?;
    put("maxzoom", &meta.max_zoom.to_string())?;
    if let Some((minx, miny, maxx, maxy)) = meta.bounds {
        put("bounds", &format!("{minx},{miny},{maxx},{maxy}"))?;
    }
    if let Some(d) = &meta.description {
        put("description", d)?;
    }
    if let Some(a) = &meta.attribution {
        put("attribution", a)?;
    }
    Ok(())
}

const fn mbtiles_format(f: ImageFormat) -> &'static str {
    match f {
        ImageFormat::Png | ImageFormat::Png8 => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
    }
}

const fn max_row_for_zoom(z: u8) -> u32 {
    // 2^z - 1; saturates at z >= 32 which is well past any tiled use case.
    if z >= 32 { u32::MAX } else { (1u32 << z) - 1 }
}

fn backend(msg: String) -> StoreError {
    StoreError::Backend(msg)
}
