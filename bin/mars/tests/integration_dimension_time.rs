//! end-to-end proof that the TIME dimension partitions and resolves through
//! the full pipeline: postgis source -> compiler -> FsStore artifacts ->
//! runtime -> render. two `GetMap` plans differing only in `TIME=` must
//! resolve to different bucket pages and produce visibly different pixels.
//!
//! complements `integration_compile_then_render.rs` (dimension-free path)
//! by exercising the dim-aware columns end-to-end against a real postgis
//! container.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use mars_bin_shared::build_stylesheet;
use mars_compiler::{Compiler, Deps as CompilerDeps, SourceRegistry};
use mars_config::{Config, SourceId, config_dir};
use mars_render::{TinySkiaEncoder, TinySkiaRenderer};
use mars_runtime::{
    Deps as RuntimeDeps, Fonts, PerRequestOverrides, RasterSourceRegistry, RenderPlan, Runtime, RuntimeState,
};
use mars_source::{LeaderLock, LeaderLockGuard, SourceError};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store::ManifestStore;
use mars_store_fs::{FsCache, FsPublisher, FsStore};
use mars_test_support::postgis::boot_postgis;
use mars_types::{Bbox, CrsCode, DimensionName, DimensionValue, ImageFormat, LayerId};
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

// two distinct hours; bucket=PT1H so each maps to its own page set.
const T1_ISO: &str = "2026-05-23T13:00:00Z";
const T2_ISO: &str = "2026-05-23T14:00:00Z";

// two distinct point locations - separated by ~200km so each lands well
// inside a different quadrant of the 512x512 viewport. that way, a render
// of bucket T1 vs T2 trivially differs in pixels.
const P1_X: f64 = 600_000.0;
const P1_Y: f64 = 6_100_000.0;
const P2_X: f64 = 700_000.0;
const P2_Y: f64 = 6_300_000.0;

#[tokio::test(flavor = "multi_thread")]
async fn time_dimension_distinct_hours_render_distinctly() -> Result<()> {
    let pg = boot_postgis().await;
    seed_database(&pg.dsn).await.context("seed database")?;

    let store_dir = TempDir::new().context("store tempdir")?;
    let cache_dir = TempDir::new().context("cache tempdir")?;
    let cfg_dir = TempDir::new().context("cfg tempdir")?;
    let cfg_path = cfg_dir.path().join("mars.json");
    std::fs::write(
        &cfg_path,
        fixture_json(
            &pg.dsn,
            store_dir.path().to_str().unwrap(),
            cache_dir.path().to_str().unwrap(),
        ),
    )
    .context("write fixture json")?;
    let mut cfg: Config = mars_config::load_json(&cfg_path).context("load fixture")?;
    mars_config::validate(&mut cfg, &config_dir(&cfg_path)).context("validate fixture")?;
    let cfg = Arc::new(cfg);

    let source = Arc::new(
        PgSource::connect(PgConfig {
            dsn: pg.dsn.clone(),
            publication: String::new(),
            slot: String::new(),
            ..Default::default()
        })
        .await
        .context("pg connect")?,
    );

    let store_path = cfg.artifacts.store.path.as_deref().unwrap();
    let store = Arc::new(FsStore::new(store_path).context("open store")?);
    let publisher = Arc::new(FsPublisher::new(store_path).context("open publisher")?);

    // compile
    let mut registry = SourceRegistry::new();
    registry.insert(SourceId::new("default"), source.clone());
    let compiler = Compiler::new(
        CompilerDeps {
            sources: Arc::new(registry),
            change_feed: source.clone(),
            leader_lock: Arc::new(AlwaysLeader),
            store: store.clone(),
            manifest: publisher.clone(),
            metrics: mars_observability::Metrics::new().context("metrics")?,
        },
        (*cfg).clone(),
    );
    let cancel = CancellationToken::new();
    let v = compiler
        .run_snapshot_once(cancel.clone())
        .await
        .context("snapshot compile")?;
    assert_eq!(v, 1, "snapshot must publish manifest v1");

    // runtime over the same store
    let manifest = publisher
        .current()
        .await
        .context("publisher.current")?
        .expect("manifest after snapshot");

    // sanity: compiler must have recorded TIME metadata with two buckets.
    let layer_id = LayerId::new("pts");
    let dim_meta = manifest
        .dimension_metadata
        .get(&layer_id)
        .expect("dimension_metadata for layer pts");
    assert_eq!(dim_meta.dimensions.len(), 1, "exactly one declared dim");
    let avail = dim_meta
        .available_buckets
        .get(&DimensionName::Time)
        .expect("available_buckets for time");
    assert_eq!(avail.len(), 2, "expected two distinct hour buckets; got {avail:?}");

    let cache: Arc<dyn mars_store::LocalCache> =
        Arc::new(FsCache::new(cache_dir.path(), 64 * 1024 * 1024).context("open cache")?);
    let fonts = Arc::new(Fonts::with_default());
    let images = Arc::new(mars_runtime::images::MutableImageRegistry::new());
    let runtime = Arc::new(Runtime::empty(RuntimeDeps {
        store: store.clone(),
        cache,
        renderer: Arc::new(TinySkiaRenderer::with_images(fonts.clone(), images.clone())),
        encoder: Arc::new(TinySkiaEncoder::default()),
        metrics: mars_observability::Metrics::new().context("runtime metrics")?,
        fonts,
        images,
        raster_sources: RasterSourceRegistry::new(),
        render_pool: mars_runtime::new_render_pool(0).context("render pool")?,
    }));
    let stylesheet = build_stylesheet(&cfg);
    let state = RuntimeState::from_config_and_manifest(&cfg, stylesheet, manifest).context("build runtime state")?;
    runtime.swap_state(Arc::new(state));

    // viewport covers both points; bucket A renders P1 only, bucket B renders P2 only.
    let bbox = Bbox::new(550_000.0, 6_050_000.0, 750_000.0, 6_350_000.0);

    let pixels_t1 = render_at(&runtime, &cfg, bbox, T1_ISO).await?;
    let pixels_t2 = render_at(&runtime, &cfg, bbox, T2_ISO).await?;

    assert_eq!(pixels_t1.len(), pixels_t2.len(), "same shape");
    let opaque_t1 = pixels_t1.chunks_exact(4).filter(|p| p[3] > 0).count();
    let opaque_t2 = pixels_t2.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert!(
        opaque_t1 > 0 && opaque_t2 > 0,
        "both buckets must render at least one opaque pixel; got t1={opaque_t1} t2={opaque_t2}"
    );

    // pixel-level difference is the load-bearing assertion: distinct buckets
    // must resolve to distinct page sets and therefore distinct images.
    let diff = pixels_t1
        .chunks_exact(4)
        .zip(pixels_t2.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        diff > 0,
        "TIME={T1_ISO} and TIME={T2_ISO} produced byte-identical renders - dimension routing did not engage"
    );

    Ok(())
}

async fn render_at(runtime: &Runtime, cfg: &Config, bbox: Bbox, iso: &str) -> Result<Vec<u8>> {
    let ms = mars_config::parse_iso8601_to_ms(iso).context("parse iso instant")?;
    let mut dims = BTreeMap::new();
    dims.insert(DimensionName::Time, DimensionValue::Instant(ms));
    let plan = RenderPlan {
        layers: vec![LayerId::new("pts")],
        bbox,
        width: 512,
        height: 512,
        crs: CrsCode::new("EPSG:25832"),
        format: ImageFormat::Png,
        scale_pixel_size_m: cfg.service.scale_pixel_size_m(),
        overrides: PerRequestOverrides {
            dimensions: dims,
            ..Default::default()
        },
    };
    let bytes = runtime.render(&plan).await.context("runtime render")?;
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = decoder.read_info().context("png header")?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf).context("png frame")?;
    buf.truncate(frame.buffer_size());
    Ok(buf)
}

async fn seed_database(dsn: &str) -> Result<()> {
    let (client, conn) = retry_connect(dsn).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
        .batch_execute(
            "CREATE EXTENSION IF NOT EXISTS postgis;\
             CREATE SCHEMA dimtest;\
             CREATE TABLE dimtest.points (\
                gid INT8 PRIMARY KEY,\
                geom geometry(Point, 25832) NOT NULL,\
                valid_at TIMESTAMPTZ NOT NULL\
             );",
        )
        .await
        .context("schema/seed")?;

    let rows = format!(
        "INSERT INTO dimtest.points (gid, geom, valid_at) VALUES \
         (1, ST_SetSRID(ST_MakePoint({p1x}, {p1y}), 25832), '{t1}'::timestamptz),\
         (2, ST_SetSRID(ST_MakePoint({p2x}, {p2y}), 25832), '{t2}'::timestamptz);",
        p1x = P1_X,
        p1y = P1_Y,
        p2x = P2_X,
        p2y = P2_Y,
        t1 = T1_ISO,
        t2 = T2_ISO,
    );
    client.batch_execute(&rows).await.context("insert rows")?;
    Ok(())
}

async fn retry_connect(
    dsn: &str,
) -> Result<(
    tokio_postgres::Client,
    tokio_postgres::Connection<tokio_postgres::Socket, tokio_postgres::tls::NoTlsStream>,
)> {
    for _ in 0..30 {
        match tokio_postgres::connect(dsn, NoTls).await {
            Ok(pair) => return Ok(pair),
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
    Err(anyhow::anyhow!("postgres connect timed out"))
}

fn fixture_json(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    serde_json::json!({
        "service": {
            "name": "dim-time",
            "title": "TIME dimension end-to-end",
            "abstract": "compile+render integration covering TIME",
            "contact_email": "ops@example.org"
        },
        "sources": [{
            "id": "default",
            "type": "postgis",
            "dsn": dsn_kv,
            "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": store_path },
            "cache": { "path": cache_path, "max_size": "64MiB" }
        },
        "scales": {
            "bands": [{ "name": "hi", "max_denom_exclusive": 50_000_000 }],
            "extent": { "min_x": 0, "min_y": 6_000_000, "max_x": 1_000_000, "max_y": 7_000_000 }
        },
        "interfaces": {
            "wms": { "enabled": true, "versions": ["1.3.0"], "formats": ["image/png"] }
        },
        "reprojection": { "allowlist": ["EPSG:25832"] },
        "styles": {
            "cls_a": {
                "type": "point",
                "fill": "#dc322f",
                "stroke": "#000000",
                "stroke_width": 0.5,
                "marker": { "kind": "circle", "size": 12.0 }
            }
        },
        "layers": [{
            "name": "pts",
            "title": "Time-bucketed points",
            "type": "point",
            "sources": [{
                "kind": "postgis_table",
                "band": "hi",
                "from": "dimtest.points",
                "geometry_column": "geom",
                "id_column": "gid",
                "attributes": [],
                "page_size_target_bytes": 65_536
            }],
            "classes": [{
                "name": "a",
                "title": "A",
                "style": { "type": "ref", "name": "cls_a" }
            }],
            "dimensions": [{
                "name": "time",
                "field": "valid_at",
                "bucket": { "kind": "iso8601", "duration": "PT1H" },
                "default": { "kind": "instant", "value": T1_ISO },
                "resolve": "floor"
            }]
        }],
        "compiler": { "window": "5min" },
        "observability": { "log_level": "info", "log_format": "text" }
    })
    .to_string()
}

struct AlwaysLeader;
#[async_trait::async_trait]
impl LeaderLock for AlwaysLeader {
    async fn try_acquire(&self, _key: i64) -> Result<Option<Box<dyn LeaderLockGuard>>, SourceError> {
        Ok(Some(Box::new(NopGuard)))
    }
}
#[derive(Debug)]
struct NopGuard;
impl LeaderLockGuard for NopGuard {}
