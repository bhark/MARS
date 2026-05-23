//! end-to-end proof that `fill: categorize(...)` substitutes per-feature
//! colours through the full pipeline: postgis source -> compiler bakes a
//! ComputedAttrs sidecar -> runtime decode substitutes FillPaint::Solid ->
//! tiny-skia renders distinct rgba per feature.
//!
//! mirrors `integration_dimension_*.rs` for the boot/build/render shape.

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
use mars_runtime::{Deps as RuntimeDeps, Fonts, RasterSourceRegistry, RenderPlan, Runtime, RuntimeState};
use mars_source::{LeaderLock, LeaderLockGuard, SourceError};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store::ManifestStore;
use mars_store_fs::{FsCache, FsPublisher, FsStore};
use mars_test_support::postgis::boot_postgis;
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId};
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

// three points, spread across a 300x300 bbox so each lands at a known pixel
// in a 512x512 viewport with no overlap. coordinates in EPSG:25832.
const ORIGIN_X: f64 = 600_000.0;
const ORIGIN_Y: f64 = 6_100_000.0;
const SPAN: f64 = 300.0;

const P_RED_X: f64 = ORIGIN_X + 50.0;
const P_RED_Y: f64 = ORIGIN_Y + 150.0;
const P_GREEN_X: f64 = ORIGIN_X + 150.0;
const P_GREEN_Y: f64 = ORIGIN_Y + 150.0;
const P_BLUE_X: f64 = ORIGIN_X + 250.0;
const P_BLUE_Y: f64 = ORIGIN_Y + 150.0;

const WIDTH: u32 = 512;
const HEIGHT: u32 = 512;

// categorize(population, 1000, "#ff0000", 10000, "#00ff00", "#0000ff"):
//   500   < 1000  -> red
//   5000  < 10000 -> green
//   50000 default -> blue
// (semantics: first output whose threshold satisfies value < t_i)
const POP_RED: i32 = 500;
const POP_GREEN: i32 = 5_000;
const POP_BLUE: i32 = 50_000;

const LAYER: &str = "pts";

#[tokio::test(flavor = "multi_thread")]
async fn categorize_fill_paints_per_feature_colours() -> Result<()> {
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
    let state = RuntimeState::from_config_and_manifest(&cfg, stylesheet, manifest).context("build runtime state")?;
    runtime.swap_state(Arc::new(state));

    let bbox = Bbox::new(ORIGIN_X, ORIGIN_Y, ORIGIN_X + SPAN, ORIGIN_Y + SPAN);
    let pixels = render(&runtime, &cfg, bbox).await?;
    assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize, "rgba shape");

    // each point's centre must carry the categorize-resolved colour. tolerance
    // covers tiny-skia anti-alias rounding at the marker centre.
    let (rx, ry) = world_to_pixel(P_RED_X, P_RED_Y, bbox);
    let (gx, gy) = world_to_pixel(P_GREEN_X, P_GREEN_Y, bbox);
    let (bx, by) = world_to_pixel(P_BLUE_X, P_BLUE_Y, bbox);

    assert_near_colour(&pixels, rx, ry, [0xff, 0x00, 0x00], "red feature (population=500)");
    assert_near_colour(&pixels, gx, gy, [0x00, 0xff, 0x00], "green feature (population=5000)");
    assert_near_colour(&pixels, bx, by, [0x00, 0x00, 0xff], "blue feature (population=50000)");

    Ok(())
}

fn world_to_pixel(x: f64, y: f64, bbox: Bbox) -> (u32, u32) {
    let span_x = bbox.max_x - bbox.min_x;
    let span_y = bbox.max_y - bbox.min_y;
    let px = ((x - bbox.min_x) / span_x * f64::from(WIDTH)).round() as u32;
    // image y axis flips vs world y
    let py = ((bbox.max_y - y) / span_y * f64::from(HEIGHT)).round() as u32;
    (px.min(WIDTH - 1), py.min(HEIGHT - 1))
}

fn assert_near_colour(pixels: &[u8], px: u32, py: u32, want_rgb: [u8; 3], label: &str) {
    let idx = ((py * WIDTH + px) * 4) as usize;
    let got = &pixels[idx..idx + 4];
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 24;
    assert!(
        got[3] > 200 && near(got[0], want_rgb[0]) && near(got[1], want_rgb[1]) && near(got[2], want_rgb[2]),
        "{label}: centre pixel ({px},{py}) = rgba{got:?}, expected ~rgb({},{},{})",
        want_rgb[0],
        want_rgb[1],
        want_rgb[2]
    );
}

async fn render(runtime: &Runtime, cfg: &Config, bbox: Bbox) -> Result<Vec<u8>> {
    let plan = RenderPlan {
        layers: vec![LayerId::new(LAYER)],
        bbox,
        width: WIDTH,
        height: HEIGHT,
        crs: CrsCode::new("EPSG:25832"),
        format: ImageFormat::Png,
        scale_pixel_size_m: cfg.service.scale_pixel_size_m(),
        background: None,
        filter: None,
        buffer_px: 0,
        styles: Vec::new(),
        dimensions: BTreeMap::new(),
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
             CREATE SCHEMA fixt;\
             CREATE TABLE fixt.cities (\
                gid INT8 PRIMARY KEY,\
                geom geometry(Point, 25832) NOT NULL,\
                population INT4 NOT NULL\
             );",
        )
        .await
        .context("schema")?;
    let rows = format!(
        "INSERT INTO fixt.cities (gid, geom, population) VALUES \
         (1, ST_SetSRID(ST_MakePoint({rx}, {ry}), 25832), {pr}),\
         (2, ST_SetSRID(ST_MakePoint({gx}, {gy}), 25832), {pg}),\
         (3, ST_SetSRID(ST_MakePoint({bx}, {by}), 25832), {pb});",
        rx = P_RED_X,
        ry = P_RED_Y,
        gx = P_GREEN_X,
        gy = P_GREEN_Y,
        bx = P_BLUE_X,
        by = P_BLUE_Y,
        pr = POP_RED,
        pg = POP_GREEN,
        pb = POP_BLUE,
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

// computed fill expressed as untagged FillSpec::Computed -> ValueExpr
// serde wire form. matches the rust-level shape used in mars-compiler
// flush tests so wire and in-memory paths agree on the same ast.
fn fixture_json(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    serde_json::json!({
        "service": {
            "name": "computed-fill",
            "title": "Categorize fill end-to-end",
            "abstract": "compile+render integration covering computed fill",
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
            "cls_categorize": {
                "type": "point",
                "fill": {
                    "Categorize": {
                        "value": { "Ident": "population" },
                        "breaks": [
                            [{ "Int": 1000 },  { "String": "#ff0000" }],
                            [{ "Int": 10000 }, { "String": "#00ff00" }]
                        ],
                        "default": { "String": "#0000ff" }
                    }
                },
                "marker": { "kind": "circle", "size": 16.0 }
            }
        },
        "layers": [{
            "name": LAYER,
            "title": "Population-coloured cities",
            "type": "point",
            "sources": [{
                "kind": "postgis_table",
                "band": "hi",
                "from": "fixt.cities",
                "geometry_column": "geom",
                "id_column": "gid",
                "attributes": ["population"],
                "page_size_target_bytes": 65_536
            }],
            "classes": [{
                "name": "a",
                "title": "A",
                "style": { "type": "ref", "name": "cls_categorize" }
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
