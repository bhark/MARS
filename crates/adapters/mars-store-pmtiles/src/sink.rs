//! PMTiles v3 sink.

use std::fs::File;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use mars_store::{StoreError, TileAxis, TileCoord, TileSink, TileSinkMetadata};
use mars_types::ImageFormat;
use pmtiles::{PmTilesStreamWriter, PmTilesWriter, TileCoord as PmTileCoord, TileType};

/// Construction options for [`PmtilesSink`].
#[derive(Debug, Clone)]
pub struct PmtilesSinkOptions {
    /// Pyramid metadata baked into the PMTiles header + JSON metadata blob.
    pub metadata: TileSinkMetadata,
    /// Axis convention of caller-supplied `TileCoord.y`. PMTiles is XYZ;
    /// TMS inputs are flipped at insert time.
    pub axis: TileAxis,
}

/// PMTiles sink. Wraps `pmtiles::PmTilesStreamWriter` over a `File`. The
/// writer is move-consumed by `finalize()`; we keep an Option so `finish`
/// can take it without unsafe.
pub struct PmtilesSink {
    inner: Option<PmTilesStreamWriter<File>>,
    path: PathBuf,
    axis: TileAxis,
}

impl PmtilesSink {
    /// Open `path` as a fresh PMTiles file (clobbering any prior contents).
    pub fn create(path: impl AsRef<Path>, opts: PmtilesSinkOptions) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        let file = File::create(&path).map_err(|e| backend(format!("create pmtiles {}: {e}", path.display())))?;
        let mut builder = PmTilesWriter::new(tile_type(opts.metadata.format))
            .min_zoom(opts.metadata.min_zoom)
            .max_zoom(opts.metadata.max_zoom);
        if let Some((minx, miny, maxx, maxy)) = opts.metadata.bounds {
            builder = builder.bounds(minx, miny, maxx, maxy);
        }
        let json = metadata_json(&opts.metadata);
        builder = builder.metadata(&json);
        let writer = builder
            .create(file)
            .map_err(|e| backend(format!("init pmtiles writer: {e}")))?;
        Ok(Self {
            inner: Some(writer),
            path,
            axis: opts.axis,
        })
    }

    /// Path of the open file, useful for logging.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TileSink for PmtilesSink {
    fn put_tile(&mut self, coord: TileCoord, body: Bytes) -> Result<(), StoreError> {
        let writer = self
            .inner
            .as_mut()
            .ok_or_else(|| backend("put_tile after finish".to_owned()))?;
        let y = match self.axis {
            TileAxis::Xyz => coord.y,
            TileAxis::Tms => max_row_for_zoom(coord.z).saturating_sub(coord.y),
        };
        let pmt_coord =
            PmTileCoord::new(coord.z, coord.x, y).map_err(|e| backend(format!("invalid tile coord: {e}")))?;
        // add_raw_tile preserves the encoded payload (png/jpeg/webp already
        // carry their own compression headers); add_tile would re-wrap them
        // per the configured `tile_compression`.
        writer
            .add_raw_tile(pmt_coord, &body)
            .map_err(|e| backend(format!("add_tile z={} x={} y={}: {e}", coord.z, coord.x, y)))?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), StoreError> {
        let writer = self
            .inner
            .take()
            .ok_or_else(|| backend("finish called twice".to_owned()))?;
        writer
            .finalize()
            .map_err(|e| backend(format!("finalize pmtiles: {e}")))?;
        Ok(())
    }
}

impl Drop for PmtilesSink {
    fn drop(&mut self) {
        if self.inner.is_some() {
            // pmtiles writer drops without flushing footer; the on-disk file is
            // truncated. log the leak so operators don't ship a half-written
            // file thinking it's valid.
            tracing::warn!(
                path = %self.path.display(),
                "PmtilesSink dropped without finish(); footer was not written and the file is unusable",
            );
        }
    }
}

const fn tile_type(f: ImageFormat) -> TileType {
    match f {
        ImageFormat::Png | ImageFormat::Png8 => TileType::Png,
        ImageFormat::Jpeg => TileType::Jpeg,
        ImageFormat::Webp => TileType::Webp,
    }
}

const fn max_row_for_zoom(z: u8) -> u32 {
    if z >= 32 { u32::MAX } else { (1u32 << z) - 1 }
}

fn metadata_json(meta: &TileSinkMetadata) -> String {
    // pmtiles embeds a TileJSON-ish blob in the metadata region; only `name`
    // and optional `description` / `attribution` are universally honoured by
    // readers, so we keep the payload minimal and stable.
    let mut obj = serde_json::Map::with_capacity(4);
    obj.insert("name".into(), serde_json::Value::String(meta.name.clone()));
    if let Some(d) = &meta.description {
        obj.insert("description".into(), serde_json::Value::String(d.clone()));
    }
    if let Some(a) = &meta.attribution {
        obj.insert("attribution".into(), serde_json::Value::String(a.clone()));
    }
    serde_json::Value::Object(obj).to_string()
}

fn backend(msg: String) -> StoreError {
    StoreError::Backend(msg)
}
