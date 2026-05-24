//! Produce the effective `mars_config::Config` payload for one reconcile.
//!
//! Resolves the `MarsServiceCluster` catalog + the CUE-module
//! `RenderDefinition` source, evaluates it via `mars-config-cue`, composes
//! the result against the cluster catalog into a `Config`, and returns a
//! `serde_json::Value` so the ConfigMap builder and downstream validators
//! consume one shape.

use std::collections::BTreeMap;

use kube::api::Api;
use mars_config::RenderDefinition;
use mars_config_cue::{ConfigCueError, CueEntry};
use mars_definition_source::DefinitionSource;
use serde_json::Value as JsonValue;
use tracing::info;

use crate::compose::compose_config;
use crate::crd::cluster::MarsServiceCluster;
use crate::crd::definition::DefinitionSpec;
use crate::crd::spec::MarsService;
use crate::definition;
use crate::error::{OperatorError, Result};

/// Identity of the resolved render definition; surfaced via status conditions.
/// The variant label keeps the message human-readable; revision is the
/// adapter-stable identity (sha, etag, ...).
#[derive(Debug, Clone)]
pub(crate) struct ResolvedDefinition {
    pub(crate) adapter: &'static str,
    pub(crate) revision: String,
}

/// Outcome of effective-config resolution.
#[derive(Debug)]
pub(crate) struct EffectiveConfig {
    pub(crate) config: JsonValue,
    pub(crate) definition: ResolvedDefinition,
    /// The cluster CR that backed this resolve. Surfaced so the per-service
    /// reconcile can mirror cluster-owned bootstrap credentials into the
    /// service namespace without re-fetching.
    pub(crate) cluster: MarsServiceCluster,
}

/// Fetch cluster CR, resolve the definition source, fetch the payload, parse,
/// and compose into a `Config`.
pub(crate) async fn resolve(cr: &MarsService, kube: &kube::Client, ns: &str) -> Result<EffectiveConfig> {
    let clusters: Api<MarsServiceCluster> = Api::all(kube.clone());
    let cluster = clusters
        .get_opt(&cr.spec.cluster_ref.name)
        .await?
        .ok_or_else(|| OperatorError::ClusterNotFound(cr.spec.cluster_ref.name.clone()))?;

    let source = definition::resolve(&cr.spec.definition, ns, kube).await?;
    compose_from_source(cr, &cluster, &cr.spec.definition, source.as_ref()).await
}

/// Fetch, parse, and compose given pre-resolved cluster and definition source.
/// Pure of kube I/O: the cluster CR is passed by ref and the adapter is the
/// only async surface, so tests can inject `FakeDefinitionSource` without a
/// live API server.
pub(crate) async fn compose_from_source(
    cr: &MarsService,
    cluster: &MarsServiceCluster,
    definition_spec: &DefinitionSpec,
    source: &dyn DefinitionSource,
) -> Result<EffectiveConfig> {
    let module = source.fetch().await?;
    let revision = module.revision.clone();

    // every file in the module must be utf-8: cue source is text. decode up
    // front so the cue adapter sees a clean `BTreeMap<String, String>`.
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for (name, bytes) in &module.files {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| OperatorError::DefinitionDecode(format!("module file {name:?} is not utf-8: {e}")))?;
        files.insert(name.clone(), text.to_string());
    }
    let entry = module.entry.clone();

    let value = mars_config_cue::evaluate(CueEntry::MultiFile { files, entry }).map_err(map_cue_error)?;

    let render_value = value.get("render").cloned().ok_or_else(|| {
        OperatorError::DefinitionDecode("CUE evaluation produced no top-level `render:` field".into())
    })?;
    let def: RenderDefinition = serde_json::from_value(render_value)
        .map_err(|e| OperatorError::DefinitionDecode(format!("deserialize RenderDefinition: {e}")))?;

    let adapter = definition_adapter_label(definition_spec);
    info!(adapter = adapter, revision = %revision, "resolved RenderDefinition");

    let config = compose_config(cr, cluster, def)?;
    let composed = serde_json::to_value(&config)?;

    Ok(EffectiveConfig {
        config: composed,
        definition: ResolvedDefinition { adapter, revision },
        cluster: cluster.clone(),
    })
}

fn map_cue_error(err: ConfigCueError) -> OperatorError {
    match err {
        ConfigCueError::Eval { diagnostics } => OperatorError::DefinitionEval { diagnostics },
        other => OperatorError::DefinitionDecode(format!("cue evaluate: {other}")),
    }
}

fn definition_adapter_label(spec: &DefinitionSpec) -> &'static str {
    if spec.inline.is_some() {
        "inline"
    } else if spec.config_map_ref.is_some() {
        "configMapRef"
    } else if spec.git_ref.is_some() {
        "gitRef"
    } else if spec.s3_ref.is_some() {
        "s3Ref"
    } else if spec.http_ref.is_some() {
        "httpRef"
    } else if spec.gcs_ref.is_some() {
        "gcsRef"
    } else if spec.azure_ref.is_some() {
        "azureRef"
    } else if spec.oci_ref.is_some() {
        "ociRef"
    } else {
        "unknown"
    }
}

#[cfg(test)]
mod tests;
