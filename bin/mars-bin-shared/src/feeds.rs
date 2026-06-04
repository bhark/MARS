//! Live `FeatureSource` (read) + `FeatureWriteSource` (Part 4 write) wiring
//! for WFS / OGC API Features.
//!
//! Reuses the postgis adapter built by `sources::build_pg_source` but without
//! a replication topology, giving a pool that only serves bounded reads (and,
//! when at least one collection opts into a write op, transactional writes).
//! Returns empty handles when no protocol is enabled so the bin avoids opening
//! a Postgres pool it would not use.

use std::sync::Arc;

use anyhow::{Context, Result};
use mars_config::{Config, Layer};
use mars_features::{FeatureSource, FeatureWriteSource};

use crate::sources::build_pg_source;

/// Read + write feature handles. The write handle is `None` unless OGC API
/// Features is enabled *and* at least one collection permits a Part 4 write
/// op, so a read-only deployment never exposes a writable adapter.
#[derive(Default)]
pub struct FeatureHandles {
    /// Query-mode read adapter (WFS + OGC API Features GET).
    pub read: Option<Arc<dyn FeatureSource>>,
    /// Part 4 write adapter (OGC API Features POST/PUT/PATCH/DELETE).
    pub write: Option<Arc<dyn FeatureWriteSource>>,
}

/// Build the query-mode feature handles from the unique postgis source when
/// WFS or OGC API Features is enabled.
///
/// "Query mode" means: no replication topology, no leader-lock subscription.
/// The same `PgSource::connect` path is reused; the change-feed / topology
/// wiring stays opt-in via `with_topology`, so omitting it here gives a pool
/// that only serves bounded reads. The one `Arc<PgSource>` is cast to both the
/// read and write port traits, so writes share the read pool.
pub async fn build_feature_handles(cfg: &Config) -> Result<FeatureHandles> {
    if !cfg.interfaces.wfs.enabled && !cfg.interfaces.ogc_features.enabled {
        return Ok(FeatureHandles::default());
    }
    let pg = build_pg_source(cfg, None).await.context("connect feature source")?;
    let write = (cfg.interfaces.ogc_features.enabled && any_collection_writable(cfg))
        .then(|| pg.clone() as Arc<dyn FeatureWriteSource>);
    Ok(FeatureHandles {
        read: Some(pg as Arc<dyn FeatureSource>),
        write,
    })
}

fn any_collection_writable(cfg: &Config) -> bool {
    cfg.layers.iter().any(Layer::permits_any_features_write)
}
