//! End-to-end proof that filter-aware binding identity is consistent across
//! the compile/serve boundary.
//!
//! Two layers reference the same physical table with different `filter:`
//! expressions (the MapServer "one table, N category-filtered layers" idiom),
//! plus a third `sql:` layer whose class predicate reads a derived column.
//! The compiler must give the two filtered table bindings distinct ids (so
//! they no longer collide in the shared-shape dedup check) while keeping the
//! same bare `source_table`, and materialise each binding's own filtered
//! subset. The runtime must resolve those same hash-derived ids from config so
//! every layer routes to its compiled artifact and renders; a transparent
//! render would mean the runtime derived a different id than the compiler wrote.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Context, Result};
use mars_bin_shared::build_stylesheet;
use mars_compiler::{Compiler, Deps as CompilerDeps, SourceRegistry};
use mars_config::{Config, SourceId, config_dir};
use mars_render::{TinySkiaEncoder, TinySkiaRenderer};
use mars_render_plan::{PerRequestOverrides, RenderPlan};
use mars_runtime::{Deps as RuntimeDeps, Fonts, RasterSourceRegistry, Runtime, RuntimeState};
use mars_source::{LeaderLock, LeaderLockGuard, SourceError};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store::ManifestStore;
use mars_store_fs::{FsCache, FsPublisher, FsStore};
use mars_test_support::postgis::boot_postgis;
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId};
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

const CAT1_ROWS: i64 = 40;
const CAT2_ROWS: i64 = 25;

#[tokio::test(flavor = "multi_thread")]
async fn same_table_distinct_filters_route_and_render_end_to_end() -> Result<()> {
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
    let v = compiler.run_snapshot_once(cancel.clone()).await.context("compile")?;
    assert_eq!(v, 1);

    let manifest = publisher
        .current()
        .await
        .context("publisher.current")?
        .expect("manifest after snapshot");

    // three distinct binding ids: two filtered table bindings (same
    // source_table, different filter) plus the sql binding.
    let ids: BTreeSet<&str> = manifest.bindings.iter().map(|b| b.binding_id.as_str()).collect();
    assert_eq!(ids.len(), 3, "expected 3 distinct binding ids, got {ids:?}");
    let table_bindings: Vec<_> = manifest
        .bindings
        .iter()
        .filter(|b| b.source_table == "public.t")
        .collect();
    assert_eq!(
        table_bindings.len(),
        2,
        "two filtered bindings must share source_table but stay distinct"
    );
    assert_ne!(
        table_bindings[0].binding_id, table_bindings[1].binding_id,
        "different filters must not dedupe to one binding id"
    );
    // each filtered binding materialised only its own category.
    let counts: BTreeSet<u64> = table_bindings.iter().map(|b| b.feature_count_total).collect();
    assert_eq!(
        counts,
        BTreeSet::from([CAT1_ROWS as u64, CAT2_ROWS as u64]),
        "filtered bindings must materialise their own filtered subset"
    );

    // build the runtime over the same store and render both a filtered table
    // layer and the sql layer. non-transparent output proves the runtime
    // re-derived the exact ids the compiler wrote.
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
        encode_pool: mars_runtime::new_encode_pool(0).context("encode pool")?,
    }));
    let stylesheet = build_stylesheet(&cfg);
    let state = RuntimeState::from_config_and_manifest(&cfg, stylesheet, manifest).context("build runtime state")?;
    runtime.swap_state(Arc::new(state));

    for layer in ["cat1", "derived"] {
        let opaque = render_opaque_count(&runtime, &cfg, layer).await?;
        assert!(
            opaque > 0,
            "layer '{layer}' rendered fully transparent: runtime failed to route the compiled binding"
        );
    }

    Ok(())
}

async fn render_opaque_count(runtime: &Runtime, cfg: &Config, layer: &str) -> Result<usize> {
    let plan = RenderPlan {
        layers: vec![LayerId::new(layer)],
        bbox: Bbox::new(0.0, 0.0, 1_000.0, 1_000.0),
        width: 256,
        height: 256,
        crs: CrsCode::new("EPSG:25832"),
        format: ImageFormat::Png,
        scale_pixel_size_m: cfg.service.scale_pixel_size_m(),
        overrides: PerRequestOverrides::default(),
    };
    let bytes = runtime.render(&plan).await.context("render")?;
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = decoder.read_info().context("png header")?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf).context("png frame")?;
    buf.truncate(frame.buffer_size());
    Ok(buf.chunks_exact(4).filter(|px| px[3] > 0).count())
}

async fn seed_database(dsn: &str) -> Result<()> {
    let (client, conn) = tokio_postgres::connect(dsn, NoTls).await.context("pg connect")?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
        .batch_execute(
            "CREATE EXTENSION IF NOT EXISTS postgis;\
             CREATE TABLE public.t (\
                gid INT8 PRIMARY KEY,\
                name TEXT NOT NULL,\
                cat INT4 NOT NULL,\
                geom geometry(Point, 25832) NOT NULL\
             );",
        )
        .await
        .context("schema")?;
    // both categories cluster in the same render window; the filter, not
    // geography, is what separates them.
    for i in 0..CAT1_ROWS {
        let x = f64::from(i as i32) * 10.0;
        let y = f64::from(i as i32) * 10.0;
        client
            .execute(
                "INSERT INTO public.t (gid, name, cat, geom) \
                 VALUES ($1, 'keep', 1, ST_SetSRID(ST_MakePoint($2, $3), 25832))",
                &[&i, &x, &y],
            )
            .await
            .context("insert cat1")?;
    }
    for i in 0..CAT2_ROWS {
        let id = i + CAT1_ROWS;
        let x = f64::from(i as i32) * 12.0;
        let y = f64::from(i as i32) * 8.0;
        client
            .execute(
                "INSERT INTO public.t (gid, name, cat, geom) \
                 VALUES ($1, 'other', 2, ST_SetSRID(ST_MakePoint($2, $3), 25832))",
                &[&id, &x, &y],
            )
            .await
            .context("insert cat2")?;
    }
    Ok(())
}

fn fixture_json(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    let point_style = serde_json::json!({
        "type": "point",
        "fill": "#dc322f",
        "stroke": "#000000",
        "stroke_width": 0.5,
        "marker": { "kind": "circle", "size": 6.0 }
    });
    let table_layer = |name: &str, filter: &str| {
        serde_json::json!({
            "name": name,
            "title": name,
            "type": "point",
            "sources": [{
                "kind": "postgis_table",
                "band": "hi",
                "from": "public.t",
                "geometry_column": "geom",
                "id_column": "gid",
                "attributes": ["name", "cat"],
                "filter": filter,
                "page_size_target_bytes": 65_536
            }],
            "classes": [{ "name": "c", "title": "C", "style": { "type": "ref", "name": "pt" } }]
        })
    };
    serde_json::json!({
        "service": {
            "name": "filter-identity",
            "title": "Filter identity",
            "abstract": "same-table distinct-filter binding identity",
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
            "extent": { "min_x": 0, "min_y": 0, "max_x": 1_000_000, "max_y": 1_000_000 }
        },
        "interfaces": {
            "wms": { "enabled": true, "versions": ["1.3.0"], "formats": ["image/png"] }
        },
        "reprojection": { "allowlist": ["EPSG:25832"] },
        "styles": { "pt": point_style },
        "layers": [
            table_layer("cat1", "cat = 1"),
            table_layer("cat2", "cat = 2"),
            {
                "name": "derived",
                "title": "Derived",
                "type": "point",
                "sources": [{
                    "kind": "postgis_sql",
                    "band": "hi",
                    "sql": "SELECT gid, geom, name, upper(name) AS name_upper FROM public.t WHERE cat = 1",
                    "geometry_column": "geom",
                    "id_column": "gid",
                    "attributes": ["name", "name_upper"],
                    "page_size_target_bytes": 65_536
                }],
                "classes": [{
                    "name": "keep",
                    "title": "Keep",
                    "when": "name_upper = 'KEEP'",
                    "style": { "type": "ref", "name": "pt" }
                }]
            }
        ],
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
