//! `mars seed-tiles`: walk a TMS over a bbox + zoom range and pre-render the
//! covered tiles into a slippy-map directory (`<out>/<z>/<x>/<y>.png`).
//!
//! Composition mirrors the runtime boot path (minus HTTP, caps cache, manifest
//! reload loop) and drives `Runtime::render` once per tile through a tokio
//! semaphore. The pyramid-walk + runtime-build helpers are shared with the
//! config-driven [`crate::export`] path that streams the same tiles into a
//! single-file `TileSink` (MBTiles / PMTiles).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, anyhow};
use mars_bin_shared::{build_store_and_publisher, build_stylesheet, load_fonts};
use mars_config::{Compression as ConfigCompression, Config, TileMatrixSet};
use mars_ows_common::tile_math::{self, STANDARDIZED_PIXEL_SIZE_M};
use mars_render::{Compression as RenderCompression, TinySkiaEncoder, TinySkiaRenderer};
use mars_render_plan::{OGC_STANDARDIZED_PIXEL_SIZE_M, PerRequestOverrides, RenderPlan};
use mars_runtime::{Deps as RuntimeDeps, Runtime, RuntimeState};
use mars_store::LocalCache;
use mars_store_fs::FsCache;
use mars_types::{Bbox, ImageFormat, LayerId};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::cli::{BboxArg, ZoomRange};
use crate::composition;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    config: PathBuf,
    layer: String,
    tms_id: String,
    bbox: BboxArg,
    zoom: ZoomRange,
    out: PathBuf,
    concurrency: Option<usize>,
) -> Result<()> {
    let cfg = Arc::new(composition::load_and_validate(&config)?);
    let layer_id = LayerId::new(layer);
    if !cfg.layers.iter().any(|l| l.name == layer_id) {
        return Err(anyhow!(
            "layer `{}` is not declared in the configuration",
            layer_id.as_str()
        ));
    }
    let tms = cfg
        .tile_matrix_sets
        .get(&tms_id)
        .ok_or_else(|| anyhow!("tile matrix set `{tms_id}` is not declared in the configuration"))?
        .clone();
    if zoom.hi < zoom.lo {
        return Err(anyhow!("zoom range invalid: {} > {}", zoom.lo, zoom.hi));
    }

    let runtime = build_runtime(cfg.as_ref()).await?;

    let parallelism = concurrency.unwrap_or_else(default_concurrency).max(1);
    let permits = Arc::new(Semaphore::new(parallelism));

    std::fs::create_dir_all(&out).with_context(|| format!("create output directory {}", out.display()))?;

    let request_bbox = Bbox::new(bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y);
    let total_done = Arc::new(AtomicU64::new(0));
    let total_failed = Arc::new(AtomicU64::new(0));

    for z in zoom.lo..=zoom.hi {
        let level = tms
            .levels
            .iter()
            .find(|l| l.id == z)
            .ok_or_else(|| anyhow!("zoom level {z} is not declared in tile matrix set `{tms_id}`"))?;
        let coverage = compute_tile_range(
            &tms,
            level.scale_denominator,
            level.matrix_width,
            level.matrix_height,
            request_bbox,
        )?;
        tracing::info!(
            zoom = z,
            x = ?coverage.col_range,
            y = ?coverage.row_range,
            tiles = coverage.tile_count(),
            "seed-tiles: zoom level"
        );

        let mut tasks: JoinSet<Result<()>> = JoinSet::new();
        for row in coverage.row_range.0..=coverage.row_range.1 {
            for col in coverage.col_range.0..=coverage.col_range.1 {
                let runtime = runtime.clone();
                let tms = tms.clone();
                let scale = level.scale_denominator;
                let layer_id = layer_id.clone();
                let out_dir = out.clone();
                let permits = permits.clone();
                let total_done = total_done.clone();
                let total_failed = total_failed.clone();

                tasks.spawn(async move {
                    let permit = permits
                        .acquire_owned()
                        .await
                        .map_err(|_| anyhow!("seed-tiles semaphore closed"))?;
                    let bytes = render_tile(&runtime, &tms, scale, &layer_id, z, col, row, ImageFormat::Png).await?;
                    let path = tile_path(&out_dir, z, col, row);
                    if let Some(parent) = path.parent() {
                        tokio::fs::create_dir_all(parent)
                            .await
                            .with_context(|| format!("create {}", parent.display()))?;
                    }
                    tokio::fs::write(&path, &bytes)
                        .await
                        .with_context(|| format!("write {}", path.display()))?;
                    drop(permit);
                    let done = total_done.fetch_add(1, Ordering::Relaxed) + 1;
                    if done.is_multiple_of(64) {
                        let failed = total_failed.load(Ordering::Relaxed);
                        tracing::info!(rendered = done, failed, "seed-tiles: progress");
                    }
                    Ok(())
                });
            }
        }

        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    total_failed.fetch_add(1, Ordering::Relaxed);
                    tracing::error!(error = %e, "seed-tiles: tile failed");
                }
                Err(e) => {
                    total_failed.fetch_add(1, Ordering::Relaxed);
                    tracing::error!(error = %e, "seed-tiles: task panicked");
                }
            }
        }
    }

    let rendered = total_done.load(Ordering::Relaxed);
    let failed = total_failed.load(Ordering::Relaxed);
    tracing::info!(rendered, failed, "seed-tiles: done");
    if failed > 0 {
        return Err(anyhow!("seed-tiles: {failed} tile(s) failed; see logs"));
    }
    println!("rendered {rendered} tile(s)");
    Ok(())
}

#[derive(Debug)]
pub(crate) struct TileCoverage {
    pub(crate) col_range: (u32, u32),
    pub(crate) row_range: (u32, u32),
}

impl TileCoverage {
    pub(crate) fn tile_count(&self) -> u64 {
        let w = u64::from(self.col_range.1 - self.col_range.0 + 1);
        let h = u64::from(self.row_range.1 - self.row_range.0 + 1);
        w * h
    }
}

/// Map the request bbox onto integer tile coords at the level. Tiles whose
/// bbox overlaps the request bbox are included; ranges are clamped to the
/// matrix dimensions declared on the level.
pub(crate) fn compute_tile_range(
    tms: &TileMatrixSet,
    scale_denominator: f64,
    matrix_width: u32,
    matrix_height: u32,
    bbox: Bbox,
) -> Result<TileCoverage> {
    if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
        return Err(anyhow!("scale_denominator must be positive and finite"));
    }
    let meters_per_unit = tile_math::meters_per_unit_for(tms.crs.as_str())
        .ok_or_else(|| anyhow!("no meters-per-unit known for crs `{}`", tms.crs.as_str()))?;
    let pixel_size_units = scale_denominator * STANDARDIZED_PIXEL_SIZE_M / meters_per_unit;
    let [tw, th] = tms.tile_size;
    if tw == 0 || th == 0 {
        return Err(anyhow!("tile matrix set declares zero tile_size"));
    }
    let span_x = pixel_size_units * f64::from(tw);
    let span_y = pixel_size_units * f64::from(th);

    let col_lo_f = (bbox.min_x - tms.top_left[0]) / span_x;
    let col_hi_f = (bbox.max_x - tms.top_left[0]) / span_x;
    // rows are top-down: top_left[1] - row*span_y = max_y of that row.
    let row_lo_f = (tms.top_left[1] - bbox.max_y) / span_y;
    let row_hi_f = (tms.top_left[1] - bbox.min_y) / span_y;

    let col_lo = col_lo_f.floor().max(0.0) as i64;
    // hi is half-open in float; subtract a touch so an aligned edge does not
    // include an empty tile beyond the requested span.
    let col_hi = (col_hi_f - 1e-9).floor().max(0.0) as i64;
    let row_lo = row_lo_f.floor().max(0.0) as i64;
    let row_hi = (row_hi_f - 1e-9).floor().max(0.0) as i64;

    if col_hi < col_lo || row_hi < row_lo {
        return Err(anyhow!("bbox does not intersect the tile matrix at this zoom level"));
    }
    let col_lo = u32::try_from(col_lo).unwrap_or(0).min(matrix_width.saturating_sub(1));
    let col_hi = u32::try_from(col_hi).unwrap_or(0).min(matrix_width.saturating_sub(1));
    let row_lo = u32::try_from(row_lo).unwrap_or(0).min(matrix_height.saturating_sub(1));
    let row_hi = u32::try_from(row_hi).unwrap_or(0).min(matrix_height.saturating_sub(1));
    Ok(TileCoverage {
        col_range: (col_lo, col_hi),
        row_range: (row_lo, row_hi),
    })
}

/// Render one tile through `Runtime::render`. Shared by the slippy-dir seed
/// path and the config-driven sink export. `row`/`col` are XYZ (top-down).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn render_tile(
    runtime: &Runtime,
    tms: &TileMatrixSet,
    scale: f64,
    layer: &LayerId,
    z: u32,
    col: u32,
    row: u32,
    format: ImageFormat,
) -> Result<Vec<u8>> {
    let bbox = tile_math::tile_bbox(tms, scale, col, row, f64::MAX)
        .map_err(|e| anyhow!("compute bbox for {z}/{col}/{row}: {e}"))?;
    let [tw, th] = tms.tile_size;
    let plan = RenderPlan {
        layers: vec![layer.clone()],
        bbox,
        width: tw,
        height: th,
        crs: tms.crs.clone(),
        format,
        scale_pixel_size_m: OGC_STANDARDIZED_PIXEL_SIZE_M,
        overrides: PerRequestOverrides::default(),
    };
    runtime
        .render(&plan)
        .await
        .map_err(|e| anyhow!("render {z}/{col}/{row}: {e}"))
}

fn tile_path(out: &Path, z: u32, col: u32, row: u32) -> PathBuf {
    out.join(z.to_string()).join(col.to_string()).join(format!("{row}.png"))
}

fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map(usize::from)
        .map(|n| n.div_ceil(2))
        .unwrap_or(1)
}

/// Compose a minimal Runtime against the manifest currently published in the
/// configured store. Mirrors the runtime boot path (`boot::runtime::run`)
/// minus HTTP, capabilities cache and the manifest reload loop.
pub(crate) async fn build_runtime(cfg: &Config) -> Result<Arc<Runtime>> {
    let metrics = mars_observability::Metrics::new_with_options(mars_observability::MetricsOptions {
        per_layer_render_histogram: cfg.observability.per_layer_render_histogram,
    })
    .context("init metrics")?;
    let (store, publisher) = build_store_and_publisher(cfg, &metrics)?;
    let cache = build_cache(cfg, &metrics)?;
    let stylesheet = build_stylesheet(cfg);
    let fonts = load_fonts(cfg)?;
    let images = Arc::new(mars_runtime::images::MutableImageRegistry::new());
    let raster_sources = composition::build_raster_sources(cfg).context("build raster source registry")?;
    let render_pool = mars_runtime::new_render_pool(cfg.render.render_pool_size).context("build render thread pool")?;
    let encode_pool = mars_runtime::new_encode_pool(cfg.render.encode_pool_size).context("build encode thread pool")?;
    let pixel_budget = mars_runtime::resolve_pixel_budget(&cfg.render).context("resolve render.pixel_budget")?;
    let runtime = Arc::new(Runtime::with_pixel_budget(
        RuntimeDeps {
            store,
            cache,
            renderer: Arc::new(TinySkiaRenderer::with_metrics(
                fonts.clone(),
                images.clone(),
                metrics.clone(),
            )),
            encoder: Arc::new(TinySkiaEncoder::new(
                cfg.render.jpeg_quality,
                map_compression(cfg.render.compression),
            )),
            metrics,
            fonts,
            images,
            raster_sources,
            render_pool,
            encode_pool,
        },
        pixel_budget,
        None,
    ));
    let manifest = publisher
        .current()
        .await
        .context("read current manifest from publisher")?
        .ok_or_else(|| {
            anyhow!(
                "no manifest published yet; run the compiler before seeding tiles \
                 (mars --mode compiler ..., or mars-compile)"
            )
        })?;
    if let Some(image_artifact) = manifest.image_artifact.as_ref() {
        match mars_runtime::images::load_from_manifest(
            Some(image_artifact),
            &runtime.deps().cache,
            &runtime.deps().store,
        )
        .await
        {
            Ok(map) => runtime.deps().images.set(map),
            Err(e) => tracing::warn!(error = %e, "image_artifact load failed; continuing without images"),
        }
    }
    let state = RuntimeState::from_config_and_manifest(cfg, stylesheet, manifest)
        .context("build runtime state from current manifest")?;
    runtime.swap_state(Arc::new(state));
    Ok(runtime)
}

fn build_cache(cfg: &Config, metrics: &mars_observability::Metrics) -> Result<Arc<dyn LocalCache>> {
    let max = cfg
        .artifacts
        .cache
        .max_size_bytes()
        .map_err(|e| anyhow!("parse cache max_size: {e}"))?;
    let cache = FsCache::with_trust_path_hash(&cfg.artifacts.cache.path, max, cfg.artifacts.cache.trust_path_hash)
        .context("open fs cache")?
        .with_metrics(metrics.clone());
    Ok(Arc::new(cache))
}

fn map_compression(c: ConfigCompression) -> RenderCompression {
    match c {
        ConfigCompression::Fast => RenderCompression::Fast,
        ConfigCompression::Balanced => RenderCompression::Balanced,
        ConfigCompression::Compact => RenderCompression::Compact,
    }
}

#[cfg(test)]
mod tests;
