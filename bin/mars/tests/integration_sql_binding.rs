//! End-to-end proof that a postgis `sql:` (inline-SELECT) binding compiles
//! through the full snapshot pipeline: introspection, temp-table
//! materialisation, and pass-1/pass-2 with no `tableoid`/`ctid` available on
//! an inline view. The inline SELECT projects `upper(name) AS name_upper` and
//! carries an inline `WHERE cat = 1`; a sibling `postgis_table` binding on the
//! same table proves the physical path still compiles alongside it.
//!
//! Runtime routing of the compiled sql binding (and the derived-column class
//! predicate render) is exercised separately in
//! `integration_filter_binding_identity.rs`, which lands with the shared
//! filter-aware binding-id derivation the runtime needs to route hash ids.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use anyhow::{Context, Result};
use mars_compiler::{Compiler, Deps as CompilerDeps, SourceRegistry};
use mars_config::{Config, SourceId, config_dir};
use mars_source::{LeaderLock, LeaderLockGuard, SourceError};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store::ManifestStore;
use mars_store_fs::{FsPublisher, FsStore};
use mars_test_support::postgis::boot_postgis;
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

// keep rows clustered so a modest render window covers them.
const KEEP_ROWS: i64 = 60;
const DROP_ROWS: i64 = 20;

#[tokio::test(flavor = "multi_thread")]
async fn sql_binding_with_derived_column_compiles_through_full_pipeline() -> Result<()> {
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

    // both a sql: and a postgis_table binding compiled; the sql one carries a
    // `sql_`-prefixed id, the physical one the table locator.
    let sql_binding = manifest
        .bindings
        .iter()
        .find(|b| b.binding_id.as_str().starts_with("sql_"))
        .expect("manifest carries the sql: binding");
    let table_binding = manifest
        .bindings
        .iter()
        .find(|b| b.binding_id.as_str() == "public.t")
        .expect("manifest carries the physical table binding (no regression)");
    // sql binding sees only cat=1 rows (inline WHERE pruned the rest); the
    // physical binding has no filter and sees every row. equal counts would
    // never distinguish the WHERE from a no-op, so the asymmetry is the point.
    assert_eq!(
        sql_binding.feature_count_total, KEEP_ROWS as u64,
        "sql binding must materialise exactly the cat=1 rows"
    );
    assert_eq!(
        table_binding.feature_count_total,
        (KEEP_ROWS + DROP_ROWS) as u64,
        "physical binding must materialise every row"
    );

    Ok(())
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
    // cat=1 'keep' rows cluster inside the render window; cat=2 'drop' rows sit
    // outside and are pruned by the inline WHERE anyway.
    for i in 0..KEEP_ROWS {
        let x = f64::from(i as i32) * 10.0;
        let y = f64::from(i as i32) * 10.0;
        client
            .execute(
                "INSERT INTO public.t (gid, name, cat, geom) \
                 VALUES ($1, 'keep', 1, ST_SetSRID(ST_MakePoint($2, $3), 25832))",
                &[&i, &x, &y],
            )
            .await
            .context("insert keep")?;
    }
    for i in 0..DROP_ROWS {
        let id = i + KEEP_ROWS;
        let x = 500_000.0 + f64::from(i as i32);
        let y = 500_000.0 + f64::from(i as i32);
        client
            .execute(
                "INSERT INTO public.t (gid, name, cat, geom) \
                 VALUES ($1, 'drop', 2, ST_SetSRID(ST_MakePoint($2, $3), 25832))",
                &[&id, &x, &y],
            )
            .await
            .context("insert drop")?;
    }
    Ok(())
}

fn fixture_json(dsn_kv: &str, store_path: &str, cache_path: &str) -> String {
    serde_json::json!({
        "service": {
            "name": "sql-binding",
            "title": "SQL binding",
            "abstract": "sql: binding derived-column class predicate",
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
        "styles": {
            "cls_keep": {
                "type": "point",
                "fill": "#dc322f",
                "stroke": "#000000",
                "stroke_width": 0.5,
                "marker": { "kind": "circle", "size": 6.0 }
            }
        },
        "layers": [
            {
                "name": "keepers",
                "title": "Keepers",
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
                    "style": { "type": "ref", "name": "cls_keep" }
                }]
            },
            {
                "name": "all_pts",
                "title": "All points",
                "type": "point",
                "sources": [{
                    "kind": "postgis_table",
                    "band": "hi",
                    "from": "public.t",
                    "geometry_column": "geom",
                    "id_column": "gid",
                    "attributes": ["name"],
                    "page_size_target_bytes": 65_536
                }],
                "classes": [{
                    "name": "a",
                    "title": "A",
                    "style": { "type": "ref", "name": "cls_keep" }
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
