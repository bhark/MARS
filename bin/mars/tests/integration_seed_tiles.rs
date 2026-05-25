//! End-to-end smoke for `mars seed-tiles`: spin up postgis, compile a
//! snapshot, invoke the CLI subcommand against the produced store and assert
//! the slippy-map directory layout was emitted with decodable PNGs.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use anyhow::{Context, Result};
use futures_util::SinkExt;
use mars_compiler::{Compiler, Deps as CompilerDeps, SourceRegistry};
use mars_config::{Config, SourceId, config_dir};
use mars_source::{LeaderLock, LeaderLockGuard, SourceError};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store_fs::{FsPublisher, FsStore};
use mars_test_support::postgis::boot_postgis;
use rand::SeedableRng;
use rand::rngs::StdRng;
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

const FEATURE_COUNT: i64 = 200;
const PAGE_TARGET_BYTES: u64 = 64 * 1024;

fn mars_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mars")
}

#[tokio::test(flavor = "multi_thread")]
async fn seed_tiles_writes_slippy_layout() -> Result<()> {
    let pg = boot_postgis().await;
    seed_database(&pg.dsn).await.context("seed database")?;

    let store_dir = TempDir::new().context("store tempdir")?;
    let cache_dir = TempDir::new().context("cache tempdir")?;
    let out_dir = TempDir::new().context("output tempdir")?;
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
    let cfg_arc = Arc::new(cfg);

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
    let store_path = cfg_arc.artifacts.store.path.as_deref().unwrap();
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
        (*cfg_arc).clone(),
    );
    let v = compiler
        .run_snapshot_once(CancellationToken::new())
        .await
        .context("snapshot compile")?;
    assert_eq!(v, 1, "snapshot must publish manifest v1");

    let out = out_dir.path();
    // bbox covers the seeded extent; zoom 0..=1 walks 1 + 4 = 5 tiles total
    // (custom TMS declared in the fixture with a single tile at z0 and 2x2 at z1).
    let status = Command::new(mars_bin())
        .arg("seed-tiles")
        .arg("--config")
        .arg(&cfg_path)
        .arg("--layer")
        .arg("pts")
        .arg("--tms")
        .arg("local")
        .arg("--bbox")
        .arg("0,0,1000000,1000000")
        .arg("--zoom")
        .arg("0-1")
        .arg("--out")
        .arg(out)
        .arg("--concurrency")
        .arg("4")
        .status()
        .expect("spawn mars seed-tiles");
    assert!(status.success(), "seed-tiles exited non-zero: {status}");

    // z0 single tile must exist and decode as a 256x256 RGBA PNG.
    let z0 = out.join("0").join("0").join("0.png");
    assert!(z0.exists(), "missing tile: {}", z0.display());
    assert_png_dims(&z0, 256, 256);

    // z1 must have all four tiles in the 2x2 matrix.
    for x in 0..2u32 {
        for y in 0..2u32 {
            let path = out.join("1").join(x.to_string()).join(format!("{y}.png"));
            assert!(path.exists(), "missing tile: {}", path.display());
        }
    }
    assert_png_dims(&out.join("1").join("0").join("0.png"), 256, 256);

    Ok(())
}

fn assert_png_dims(path: &Path, w: u32, h: u32) {
    let bytes = std::fs::read(path).expect("read tile");
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let reader = decoder.read_info().expect("png header");
    let info = reader.info().clone();
    assert_eq!(info.width, w, "wrong width for {}", path.display());
    assert_eq!(info.height, h, "wrong height for {}", path.display());
}

async fn seed_database(dsn: &str) -> Result<()> {
    let (client, conn) = tokio_postgres::connect(dsn, NoTls).await.context("pg connect")?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
        .batch_execute(
            "CREATE EXTENSION IF NOT EXISTS postgis;\
             CREATE SCHEMA bootstrap;\
             CREATE TABLE bootstrap.points (\
                gid INT8 PRIMARY KEY,\
                name TEXT NOT NULL,\
                geom geometry(Point, 25832) NOT NULL\
             );",
        )
        .await
        .context("schema/seed")?;

    let copy_sql = "COPY bootstrap.points (gid, name, geom) FROM STDIN WITH (FORMAT csv)";
    let sink = client.copy_in(copy_sql).await.context("copy_in")?;
    futures_util::pin_mut!(sink);
    let mut buf = String::with_capacity(8 * 1024);
    let mut rng = StdRng::seed_from_u64(0xC1_5A_71_D5);
    use rand::RngExt;
    let mut sink_unpinned = sink;
    for i in 0..FEATURE_COUNT {
        let x: f64 = rng.random_range(0.0..1_000_000.0);
        let y: f64 = rng.random_range(0.0..1_000_000.0);
        let ewkb = ewkb_point_hex(25832, x, y);
        buf.push_str(&format!("{i},name-{i},{ewkb}\n"));
        if buf.len() > 8 * 1024 {
            sink_unpinned
                .send(bytes::Bytes::from(std::mem::take(&mut buf)))
                .await
                .context("copy send")?;
        }
    }
    if !buf.is_empty() {
        sink_unpinned
            .send(bytes::Bytes::from(std::mem::take(&mut buf)))
            .await
            .context("copy tail send")?;
    }
    let rows = sink_unpinned.finish().await.context("copy finish")?;
    assert_eq!(rows, FEATURE_COUNT as u64);
    Ok(())
}

fn ewkb_point_hex(srid: u32, x: f64, y: f64) -> String {
    let mut bytes = Vec::with_capacity(25);
    bytes.push(0x01);
    bytes.extend_from_slice(&(1u32 | 0x2000_0000).to_le_bytes());
    bytes.extend_from_slice(&srid.to_le_bytes());
    bytes.extend_from_slice(&x.to_le_bytes());
    bytes.extend_from_slice(&y.to_le_bytes());
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02X}"));
    }
    s
}

fn fixture_json(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    // synthetic TMS rooted at the seeded extent so the test's bbox math is
    // independent of the WMS web-mercator world layout. z0: single 256-px
    // tile spanning the full extent. z1: 2x2 matrix dividing it in half.
    let pixel_size_l0 = 1_000_000.0_f64 / 256.0;
    let scale_l0 = pixel_size_l0 / 0.000_28;
    let scale_l1 = scale_l0 / 2.0;
    serde_json::json!({
        "service": {
            "name": "seed-tiles-smoke",
            "title": "Seed tiles smoke",
            "abstract": "seed-tiles integration",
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
            "bands": [{ "name": "hi", "max_denom_exclusive": 50_000_000_000.0_f64 }],
            "extent": { "min_x": 0, "min_y": 0, "max_x": 1_000_000, "max_y": 1_000_000 }
        },
        "interfaces": {
            "wms": { "enabled": true, "versions": ["1.3.0"], "formats": ["image/png"] }
        },
        "reprojection": { "allowlist": ["EPSG:25832"] },
        "tile_matrix_sets": {
            "local": {
                "crs": "EPSG:25832",
                "top_left": [0, 1_000_000],
                "tile_size": [256, 256],
                "levels": [
                    { "id": 0, "scale_denominator": scale_l0, "matrix_width": 1, "matrix_height": 1 },
                    { "id": 1, "scale_denominator": scale_l1, "matrix_width": 2, "matrix_height": 2 }
                ]
            }
        },
        "styles": {
            "cls_a": {
                "type": "point",
                "fill": "#dc322f",
                "stroke": "#000000",
                "stroke_width": 0.5,
                "marker": { "kind": "circle", "size": 6.0 }
            }
        },
        "layers": [{
            "name": "pts",
            "title": "Points",
            "type": "point",
            "sources": [{
                "kind": "postgis_table",
                "band": "hi",
                "from": "bootstrap.points",
                "geometry_column": "geom",
                "id_column": "gid",
                "attributes": ["name"],
                "page_size_target_bytes": PAGE_TARGET_BYTES
            }],
            "classes": [{
                "name": "a",
                "title": "A",
                "style": { "type": "ref", "name": "cls_a" }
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
