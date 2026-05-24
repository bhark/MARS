//! Query-side `FeatureSource` wiring for WFS / OGC API Features.
//!
//! Reuses the postgis adapter built by `sources::build_pg_source` but
//! without a replication topology, giving a pool that only serves bounded
//! reads. Returns `None` when neither protocol is enabled so the bin
//! avoids opening a Postgres pool it would not use.

use std::sync::Arc;

use anyhow::{Context, Result};
use mars_config::Config;
use mars_features::FeatureSource;

use crate::sources::build_pg_source;

/// Build a query-mode `FeatureSource` from the unique postgis source when
/// WFS or OGC API Features is enabled.
///
/// "Query mode" means: no replication topology, no leader-lock subscription.
/// The same `PgSource::connect` path is reused; the change-feed / topology
/// wiring stays opt-in via `with_topology`, so omitting it here gives us a
/// pool that only serves bounded reads.
pub async fn build_feature_source(cfg: &Config) -> Result<Option<Arc<dyn FeatureSource>>> {
    if !cfg.interfaces.wfs.enabled && !cfg.interfaces.ogc_features.enabled {
        return Ok(None);
    }
    let pg = build_pg_source(cfg, None).await.context("connect feature source")?;
    Ok(Some(pg as Arc<dyn FeatureSource>))
}
