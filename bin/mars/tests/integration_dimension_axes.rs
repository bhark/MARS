//! end-to-end proof that the dimension foundation is axis-agnostic. mirrors
//! `integration_dimension_time.rs` but covers `ELEVATION` (numeric step
//! bucket) and a custom `DIM_band` (no bucket, text values). two `GetMap`
//! plans differing only in the dimension value must resolve to different
//! bucket pages and produce visibly different pixels.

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

// two distinct points; one for each bucket. ~200 km apart so each occupies
// a different quadrant of the 512x512 viewport.
const P1_X: f64 = 600_000.0;
const P1_Y: f64 = 6_100_000.0;
const P2_X: f64 = 700_000.0;
const P2_Y: f64 = 6_300_000.0;

const BBOX: Bbox = Bbox {
    min_x: 550_000.0,
    min_y: 6_050_000.0,
    max_x: 750_000.0,
    max_y: 6_350_000.0,
};

const LAYER: &str = "pts";

#[tokio::test(flavor = "multi_thread")]
async fn elevation_distinct_depths_render_distinctly() -> Result<()> {
    let pg = boot_postgis().await;
    seed_elevation(&pg.dsn).await.context("seed elevation table")?;

    let env = build_env(&pg.dsn, elevation_fixture).await?;

    // sanity: compiler must have recorded ELEVATION metadata with two buckets.
    let dim_meta = env
        .manifest
        .dimension_metadata
        .get(&LayerId::new(LAYER))
        .expect("dimension_metadata for layer pts");
    assert_eq!(dim_meta.dimensions.len(), 1, "exactly one declared dim");
    let avail = dim_meta
        .available_buckets
        .get(&DimensionName::Elevation)
        .expect("available_buckets for elevation");
    assert_eq!(avail.len(), 2, "expected two distinct depth buckets; got {avail:?}");

    let v0 = DimensionValue::number(0.0).context("dim value 0")?;
    let v200 = DimensionValue::number(200.0).context("dim value 200")?;
    let pixels_0 = render_with(&env.runtime, &env.cfg, DimensionName::Elevation, v0).await?;
    let pixels_200 = render_with(&env.runtime, &env.cfg, DimensionName::Elevation, v200).await?;

    assert_pixel_difference(&pixels_0, &pixels_200, "ELEVATION=0", "ELEVATION=200");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_dim_band_distinct_values_render_distinctly() -> Result<()> {
    let pg = boot_postgis().await;
    seed_band(&pg.dsn).await.context("seed band table")?;

    let env = build_env(&pg.dsn, band_fixture).await?;

    let band_name = DimensionName::Custom("band".to_string());
    let dim_meta = env
        .manifest
        .dimension_metadata
        .get(&LayerId::new(LAYER))
        .expect("dimension_metadata for layer pts");
    assert_eq!(dim_meta.dimensions.len(), 1, "exactly one declared dim");
    let avail = dim_meta
        .available_buckets
        .get(&band_name)
        .expect("available_buckets for DIM_band");
    assert_eq!(avail.len(), 2, "expected two distinct band buckets; got {avail:?}");

    let red = DimensionValue::Text("red".to_string());
    let green = DimensionValue::Text("green".to_string());
    let pixels_red = render_with(&env.runtime, &env.cfg, band_name.clone(), red).await?;
    let pixels_green = render_with(&env.runtime, &env.cfg, band_name, green).await?;

    assert_pixel_difference(&pixels_red, &pixels_green, "DIM_band=red", "DIM_band=green");
    Ok(())
}

// scaffolding

struct CompiledEnv {
    cfg: Arc<Config>,
    runtime: Arc<Runtime>,
    manifest: mars_types::Manifest,
    // keep tempdirs alive for the duration of the test
    _store_dir: TempDir,
    _cache_dir: TempDir,
    _cfg_dir: TempDir,
}

async fn build_env(dsn: &str, fixture: fn(&str, &str, &str) -> String) -> Result<CompiledEnv> {
    let store_dir = TempDir::new().context("store tempdir")?;
    let cache_dir = TempDir::new().context("cache tempdir")?;
    let cfg_dir = TempDir::new().context("cfg tempdir")?;
    let cfg_path = cfg_dir.path().join("mars.json");
    std::fs::write(
        &cfg_path,
        fixture(
            dsn,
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
            dsn: dsn.to_string(),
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

    let manifest = publisher
        .current()
        .await
        .context("publisher.current")?
        .expect("manifest after snapshot");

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
    let state =
        RuntimeState::from_config_and_manifest(&cfg, stylesheet, manifest.clone()).context("build runtime state")?;
    runtime.swap_state(Arc::new(state));

    Ok(CompiledEnv {
        cfg,
        runtime,
        manifest,
        _store_dir: store_dir,
        _cache_dir: cache_dir,
        _cfg_dir: cfg_dir,
    })
}

async fn render_with(runtime: &Runtime, cfg: &Config, name: DimensionName, value: DimensionValue) -> Result<Vec<u8>> {
    let mut dims = BTreeMap::new();
    dims.insert(name, value);
    let plan = RenderPlan {
        layers: vec![LayerId::new(LAYER)],
        bbox: BBOX,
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

fn assert_pixel_difference(a: &[u8], b: &[u8], label_a: &str, label_b: &str) {
    assert_eq!(a.len(), b.len(), "same shape");
    let opaque_a = a.chunks_exact(4).filter(|p| p[3] > 0).count();
    let opaque_b = b.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert!(
        opaque_a > 0 && opaque_b > 0,
        "both buckets must render at least one opaque pixel; got {label_a}={opaque_a} {label_b}={opaque_b}"
    );
    let diff = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| x != y).count();
    assert!(
        diff > 0,
        "{label_a} and {label_b} produced byte-identical renders - dimension routing did not engage"
    );
}

async fn seed_elevation(dsn: &str) -> Result<()> {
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
                depth_m FLOAT8 NOT NULL\
             );",
        )
        .await
        .context("schema")?;
    let rows = format!(
        "INSERT INTO dimtest.points (gid, geom, depth_m) VALUES \
         (1, ST_SetSRID(ST_MakePoint({p1x}, {p1y}), 25832), 0.0),\
         (2, ST_SetSRID(ST_MakePoint({p2x}, {p2y}), 25832), 200.0);",
        p1x = P1_X,
        p1y = P1_Y,
        p2x = P2_X,
        p2y = P2_Y,
    );
    client.batch_execute(&rows).await.context("insert rows")?;
    Ok(())
}

async fn seed_band(dsn: &str) -> Result<()> {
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
                band TEXT NOT NULL\
             );",
        )
        .await
        .context("schema")?;
    let rows = format!(
        "INSERT INTO dimtest.points (gid, geom, band) VALUES \
         (1, ST_SetSRID(ST_MakePoint({p1x}, {p1y}), 25832), 'red'),\
         (2, ST_SetSRID(ST_MakePoint({p2x}, {p2y}), 25832), 'green');",
        p1x = P1_X,
        p1y = P1_Y,
        p2x = P2_X,
        p2y = P2_Y,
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

fn elevation_fixture(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    serde_json::json!({
        "service": {
            "name": "dim-elevation",
            "title": "ELEVATION dimension end-to-end",
            "abstract": "compile+render integration covering ELEVATION",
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
                "fill": "#268bd2",
                "stroke": "#000000",
                "stroke_width": 0.5,
                "marker": { "kind": "circle", "size": 12.0 }
            }
        },
        "layers": [{
            "name": LAYER,
            "title": "Depth-bucketed points",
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
                "name": "elevation",
                "field": "depth_m",
                "bucket": { "kind": "step", "step": 100.0 },
                "default": { "kind": "number", "value": 0 },
                "resolve": "floor"
            }]
        }],
        "compiler": { "window": "5min" },
        "observability": { "log_level": "info", "log_format": "text" }
    })
    .to_string()
}

fn band_fixture(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    serde_json::json!({
        "service": {
            "name": "dim-band",
            "title": "DIM_band dimension end-to-end",
            "abstract": "compile+render integration covering a custom DIM_*",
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
                "fill": "#859900",
                "stroke": "#000000",
                "stroke_width": 0.5,
                "marker": { "kind": "circle", "size": 12.0 }
            }
        },
        "layers": [{
            "name": LAYER,
            "title": "Band-bucketed points",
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
                "name": { "custom": "band" },
                "field": "band",
                "bucket": { "kind": "none" },
                "default": { "kind": "text", "value": "red" },
                "resolve": "exact"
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
