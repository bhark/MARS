//! Compose a runnable `mars_config::Config` from a slim `MarsService`, the
//! cluster-scoped `MarsServiceCluster` catalog, and the resolved
//! `RenderDefinition`. Pure function: no kube I/O, no Secret reads. Secret
//! refs (DSN, S3 creds, bootstrap admin) are resolved upstream by the
//! reconcile wiring and injected into the cluster `sources_catalog` payload
//! before this function is called.
//!
//! Algorithm: filter the catalog by `spec.sources`, deserialise each
//! `sources_catalog[]` entry into a `mars_config::Source` (the catalog stays
//! opaque on the wire because each entry carries operator-only `bootstrap`
//! extras), pull typed cluster defaults straight off the CR, build a
//! `Deployment`, and call `mars_config::compose` to merge with the render
//! definition. Cross-cutting validation runs separately via
//! `mars_config::validate` on the composed `Config`.

use std::collections::HashSet;

use mars_config::{Artifacts, Config, Deployment, Render, RenderDefinition, Source, SourceId, compose};
use serde_json::Value as JsonValue;

use crate::crd::cluster::MarsServiceCluster;
use crate::crd::spec::MarsService;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ComposeError {
    #[error("MarsService references source id '{id}' which is not in the cluster catalog (known ids: [{known}])")]
    UnknownSourceId { id: String, known: String },

    #[error("MarsService.spec.sources is empty but the render definition has {count} layer(s) referencing sources")]
    EmptySourcesWithLayerRefs { count: usize },

    #[error("cluster catalog entry at index {index} does not deserialise into mars_config::Source: {source}")]
    InvalidCatalogEntry {
        index: usize,
        #[source]
        source: serde_json::Error,
    },

    #[error("cluster catalog entry at index {index} is missing the required 'id' field")]
    CatalogEntryMissingId { index: usize },
}

pub(crate) type Result<T> = std::result::Result<T, ComposeError>;

/// Compose the runtime `Config` for `svc` from `cluster` and the resolved
/// `def`. Pure — no I/O. Cross-cutting validation runs separately via
/// `mars_config::validate` on the returned `Config`.
pub(crate) fn compose_config(
    svc: &MarsService,
    cluster: &MarsServiceCluster,
    mut def: RenderDefinition,
) -> Result<Config> {
    let spec_sources = &svc.spec.sources;

    // empty spec.sources is only valid when no layer references any source
    if spec_sources.is_empty() {
        let layer_source_refs = count_layer_source_refs(&def);
        if layer_source_refs > 0 {
            return Err(ComposeError::EmptySourcesWithLayerRefs {
                count: layer_source_refs,
            });
        }
    }

    let sources = select_sources(&cluster.spec.sources_catalog, spec_sources)?;
    let mut artifacts: Artifacts = cluster.spec.artifact_store.clone();
    // collapse compatibility profile (e.g. `garage`) to the individual flags so
    // downstream consumers see one consistent shape.
    artifacts.store.apply_compatibility_profile();
    let cluster_reprojection = cluster.spec.reprojection.clone().unwrap_or_default();
    let observability = cluster.spec.observability.clone().unwrap_or_default();
    let mut render: Render = cluster.spec.defaults.render.clone().unwrap_or_default();
    let compiler = cluster.spec.defaults.compiler.clone().unwrap_or_default();

    // service-side reprojection narrowing on MarsService.spec wins over the
    // render definition's own allowlist; intersection with the cluster
    // default happens inside mars_config::compose.
    if let Some(spec_repro) = svc.spec.reprojection.as_ref() {
        def.reprojection = spec_repro.clone();
    }

    // interfaces overlay: per-service overrides cluster default; either
    // replaces the render-definition's interfaces wholesale. compose() then
    // forwards def.interfaces verbatim into the runnable Config.
    if let Some(overlay) = svc
        .spec
        .interfaces
        .as_ref()
        .or(cluster.spec.defaults.interfaces.as_ref())
    {
        def.interfaces = overlay.clone();
    }

    // service-level compression preset wins over cluster default.
    if let Some(comp) = svc.spec.compression {
        render.compression = comp;
    }

    let deployment = Deployment {
        sources,
        artifacts,
        observability,
        render,
        compiler,
        reprojection: cluster_reprojection,
        tile_export: vec![],
    };

    Ok(compose(def, deployment))
}

/// Filter the cluster catalog down to the entries named in `wanted`, preserving
/// the order in `wanted` so authors control the resulting `sources` order.
/// Errors on unknown ids and on payloads that fail to deserialise as a
/// `mars_config::Source`.
fn select_sources(catalog: &[JsonValue], wanted: &[String]) -> Result<Vec<Source>> {
    let mut indexed: Vec<(SourceId, &JsonValue, usize)> = Vec::with_capacity(catalog.len());
    for (i, entry) in catalog.iter().enumerate() {
        let id = entry
            .get("id")
            .and_then(JsonValue::as_str)
            .ok_or(ComposeError::CatalogEntryMissingId { index: i })?;
        indexed.push((SourceId::new(id), entry, i));
    }

    let known: HashSet<&SourceId> = indexed.iter().map(|(id, _, _)| id).collect();
    let mut out: Vec<Source> = Vec::with_capacity(wanted.len());
    for want in wanted {
        let want_id = SourceId::new(want.as_str());
        if !known.contains(&want_id) {
            let known_ids = indexed
                .iter()
                .map(|(id, _, _)| id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ComposeError::UnknownSourceId {
                id: want.clone(),
                known: known_ids,
            });
        }
        // safe: known.contains(&want_id) implies a match exists
        let Some((_, value, index)) = indexed.iter().find(|(id, _, _)| id == &want_id) else {
            continue;
        };
        let parsed: Source =
            serde_json::from_value((*value).clone()).map_err(|e| ComposeError::InvalidCatalogEntry {
                index: *index,
                source: e,
            })?;
        out.push(parsed);
    }
    Ok(out)
}

/// Count layer bindings (vector + raster ignored — raster uses a separate
/// `SourceCollectionId`). Used only to decide whether an empty `spec.sources`
/// is consistent with the render definition.
fn count_layer_source_refs(def: &RenderDefinition) -> usize {
    def.layers.iter().map(|l| l.sources.len()).sum()
}

#[cfg(test)]
mod tests;
