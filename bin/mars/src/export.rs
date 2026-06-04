//! `mars tile-export`: drive the configured `tile_export` jobs. For each job
//! the pyramid is rendered exactly as `seed-tiles` would, but the tiles stream
//! into a single-file `TileSink` (MBTiles / PMTiles) instead of a slippy
//! directory. Requires a published manifest (run the compiler first).
//!
//! Renderers run concurrently on the tokio pool; the sink is a single-writer,
//! `!Send` chokepoint, so a dedicated blocking thread owns it and consumes
//! rendered tiles over a channel, committing once via `finish()`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use mars_bin_shared::build_tile_sink;
use mars_config::{Config, TileExport, TileMatrixSet};
use mars_store::{TileCoord, TileSink, TileSinkMetadata};
use mars_types::Bbox;
use tokio::sync::Semaphore;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::composition;
use crate::seed_tiles::{build_runtime, compute_tile_range, render_tile};

pub(crate) async fn run(config: PathBuf, concurrency: Option<usize>) -> Result<()> {
    let cfg = Arc::new(composition::load_and_validate(&config)?);
    if cfg.tile_export.is_empty() {
        return Err(anyhow!(
            "no tile_export jobs configured; add a `tile_export:` block to the config"
        ));
    }
    let runtime = build_runtime(cfg.as_ref()).await?;
    let parallelism = concurrency.unwrap_or_else(default_concurrency).max(1);

    let mut total = 0u64;
    for export in &cfg.tile_export {
        let n = run_one(cfg.as_ref(), &runtime, export, parallelism).await?;
        total += n;
        println!("tile_export {:?}: wrote {n} tile(s) to {}", export.name, export.output);
    }
    tracing::info!(jobs = cfg.tile_export.len(), tiles = total, "tile-export: done");
    Ok(())
}

/// Render one export's pyramid and commit it to its sink. Returns the tile
/// count actually written.
async fn run_one(
    cfg: &Config,
    runtime: &Arc<mars_runtime::Runtime>,
    export: &TileExport,
    parallelism: usize,
) -> Result<u64> {
    let layer = export.layer.clone();
    let tms = cfg
        .tile_matrix_sets
        .get(&export.tile_matrix_set)
        .ok_or_else(|| anyhow!("tile matrix set {:?} not declared", export.tile_matrix_set))?
        .clone();
    let (lo, hi) = export.zoom_range();
    let metadata = export_metadata(export, &tms, lo, hi);

    // the sink is `!Send`, so it is created and owned entirely inside the
    // blocking worker; only the `Send` export + metadata cross the boundary.
    // rendered tiles arrive over the channel; finish() commits once and
    // surfaces any write error to the caller.
    let (tx, mut rx) = mpsc::channel::<(TileCoord, bytes::Bytes)>(parallelism.max(1) * 2);
    let export_owned = export.clone();
    let writer = tokio::task::spawn_blocking(move || -> Result<u64> {
        let mut sink: Box<dyn TileSink> = build_tile_sink(&export_owned, metadata)?;
        let mut written = 0u64;
        while let Some((coord, body)) = rx.blocking_recv() {
            sink.put_tile(coord, body).context("sink put_tile")?;
            written += 1;
        }
        sink.finish().context("sink finish")?;
        Ok(written)
    });

    let permits = Arc::new(Semaphore::new(parallelism));
    let request_bbox = export.bbox();
    let mut produce_err: Option<anyhow::Error> = None;

    'levels: for z in lo..=hi {
        let level = tms.levels.iter().find(|l| l.id == z).ok_or_else(|| {
            anyhow!(
                "zoom level {z} not declared in tile matrix set {:?}",
                export.tile_matrix_set
            )
        })?;
        let coverage = compute_tile_range(
            &tms,
            level.scale_denominator,
            level.matrix_width,
            level.matrix_height,
            request_bbox,
        )?;
        let scale = level.scale_denominator;

        let mut tasks: JoinSet<Result<(TileCoord, bytes::Bytes)>> = JoinSet::new();
        for row in coverage.row_range.0..=coverage.row_range.1 {
            for col in coverage.col_range.0..=coverage.col_range.1 {
                let runtime = runtime.clone();
                let tms = tms.clone();
                let layer = layer.clone();
                let permits = permits.clone();
                let format = export.image_format();
                tasks.spawn(async move {
                    let _permit = permits
                        .acquire_owned()
                        .await
                        .map_err(|_| anyhow!("tile-export semaphore closed"))?;
                    let bytes = render_tile(&runtime, &tms, scale, &layer, z, col, row, format).await?;
                    Ok((
                        TileCoord {
                            z: z_u8(z)?,
                            x: col,
                            y: row,
                        },
                        bytes::Bytes::from(bytes),
                    ))
                });
            }
        }

        while let Some(joined) = tasks.join_next().await {
            let tile = match joined {
                Ok(Ok(tile)) => tile,
                Ok(Err(e)) => {
                    produce_err = Some(e);
                    break 'levels;
                }
                Err(e) => {
                    produce_err = Some(anyhow!("tile-export task panicked: {e}"));
                    break 'levels;
                }
            };
            if tx.send(tile).await.is_err() {
                // writer hung up: it already failed, surface that below.
                break 'levels;
            }
        }
    }

    drop(tx);
    let written = writer.await.context("tile-export writer join")??;
    if let Some(e) = produce_err {
        return Err(e);
    }
    Ok(written)
}

/// Build the sink metadata from an export job. WGS84 `bounds` are written only
/// when the TMS is already lon/lat; reprojecting metric bboxes is out of scope
/// for the export glue, so other CRSs leave bounds unset.
fn export_metadata(export: &TileExport, tms: &TileMatrixSet, lo: u32, hi: u32) -> TileSinkMetadata {
    let bounds = wgs84_bounds(tms, export.bbox());
    TileSinkMetadata {
        name: export.name.clone(),
        format: export.image_format(),
        min_zoom: z_u8(lo).unwrap_or(0),
        max_zoom: z_u8(hi).unwrap_or(u8::MAX),
        bounds,
        description: None,
        attribution: None,
    }
}

fn wgs84_bounds(tms: &TileMatrixSet, bbox: Bbox) -> Option<(f64, f64, f64, f64)> {
    let crs = tms.crs.as_str();
    if crs.eq_ignore_ascii_case("EPSG:4326")
        || crs.eq_ignore_ascii_case("CRS:84")
        || crs.eq_ignore_ascii_case("OGC:CRS84")
    {
        Some((bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y))
    } else {
        None
    }
}

fn z_u8(z: u32) -> Result<u8> {
    u8::try_from(z).map_err(|_| anyhow!("zoom level {z} exceeds tile addressing range (0..=255)"))
}

fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map(usize::from)
        .map(|n| n.div_ceil(2))
        .unwrap_or(1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
