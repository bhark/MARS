//! Cluster-scoped reconciler for `MarsServiceCluster`. Owns one bootstrap Job
//! per (cluster, source) pair whose catalog entry declares a `bootstrap` block.
//! Services no longer carry `spec.bootstrap`; the cluster owns the postgres
//! catalog provisioning entirely, so Jobs run here and per-service delete
//! leaves the catalog (and its schemas) untouched.
//!
//! TODO: cluster-CR delete cascade. Owner references on the Jobs cover
//! garbage-collection, but rolling a proper teardown Job that drops the
//! provisioned slot/publication/role is a follow-up task.

use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::Secret;
use kube::api::Api;
use kube::runtime::controller::Action;
use tracing::{error, info, warn};

use crate::apply;
use crate::cluster_status::{self, CatalogOutcome, StatusInputs};
use crate::conditions::now_rfc3339;
use crate::crd::cluster::{MarsServiceCluster, SecretKeyRef, SourceStatus};
use crate::error::{OperatorError, Result};
use crate::metrics::Metrics;
use crate::owner::owner_reference;

mod jobs;
pub(crate) mod plan;
mod secrets;

use jobs::SourceApplyOutcome;
use plan::plan_jobs;

/// Shared state for the cluster reconciler. Distinct from
/// `reconcile::Ctx` so cluster reconciles cannot accidentally reach for
/// MarsService-only fields (`poller`).
pub(crate) struct ClusterCtx {
    pub(crate) client: kube::Client,
    pub(crate) metrics: Metrics,
    /// `repo:version` for the bootstrap Job container.
    pub(crate) runtime_image: String,
    /// Namespace where cluster-owned Jobs + ConfigMaps live. Cluster-scoped
    /// resources cannot directly own namespaced ones across namespaces, so we
    /// pin them to the operator's namespace. Future task: surface this on the
    /// cluster CR for explicit isolation.
    pub(crate) operator_namespace: String,
}

pub(crate) async fn reconcile(
    cr: Arc<MarsServiceCluster>,
    ctx: Arc<ClusterCtx>,
) -> std::result::Result<Action, OperatorError> {
    let start = Instant::now();
    match reconcile_inner(cr, ctx.clone()).await {
        Ok(action) => {
            ctx.metrics.record("cluster_ok", start.elapsed());
            Ok(action)
        }
        Err(e) => {
            error!(error = %e, "cluster reconcile failed");
            ctx.metrics.record("cluster_error", start.elapsed());
            ctx.metrics.record_error(e.kind());
            Err(e)
        }
    }
}

pub(crate) fn error_policy(_cr: Arc<MarsServiceCluster>, error: &OperatorError, _ctx: Arc<ClusterCtx>) -> Action {
    error!(error = %error, "cluster reconcile error_policy fired");
    Action::requeue(Duration::from_secs(15))
}

async fn reconcile_inner(cr: Arc<MarsServiceCluster>, ctx: Arc<ClusterCtx>) -> Result<Action> {
    let cluster_name = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))?;
    info!(cluster = %cluster_name, "reconciling MarsServiceCluster");

    // cluster CR is cluster-scoped: it can only own namespaced objects in the
    // operator's own namespace (cross-namespace owner refs are rejected by
    // the apiserver). delete-cascade handles GC for those Jobs / ConfigMaps.
    let owner = owner_reference(cr.as_ref())?;
    let ns = ctx.operator_namespace.as_str();
    let generation = cr.metadata.generation.unwrap_or(0);
    let prev_conditions = prior_conditions(&cr);

    let plans = match plan_jobs(&cr) {
        Ok(p) => p,
        Err(e) => {
            let msg = format!("catalog parse: {e}");
            warn!(cluster = %cluster_name, "{msg}");
            patch_status(
                &ctx,
                &cluster_name,
                StatusInputs {
                    observed_generation: generation,
                    catalog: CatalogOutcome::Failed { message: &msg },
                    sources: Vec::new(),
                    prev_conditions,
                },
            )
            .await;
            return Ok(Action::requeue(Duration::from_secs(60)));
        }
    };

    if plans.is_empty() {
        info!(cluster = %cluster_name, "no sourcesCatalog[].bootstrap entries; nothing to do");
        patch_status(
            &ctx,
            &cluster_name,
            StatusInputs {
                observed_generation: generation,
                catalog: CatalogOutcome::Resolved,
                sources: Vec::new(),
                prev_conditions,
            },
        )
        .await;
        return Ok(Action::requeue(Duration::from_secs(60)));
    }

    let mut sources = Vec::with_capacity(plans.len());
    let secret_api: Api<Secret> = Api::namespaced(ctx.client.clone(), ns);
    let job_api: Api<Job> = Api::namespaced(ctx.client.clone(), ns);

    for plan in &plans {
        if !plan.bootstrap.enabled {
            continue;
        }
        match jobs::apply_one(&ctx, &cluster_name, ns, plan, owner.clone()).await {
            Ok(Some(outcome)) => {
                let source = observe_source(&secret_api, &job_api, outcome).await;
                sources.push(source);
            }
            Ok(None) => {
                // bootstrap.enabled was checked above; this branch is unreachable.
            }
            Err(e) => {
                error!(cluster = %cluster_name, source = %plan.source_id, "bootstrap apply: {e}");
                sources.push(SourceStatus {
                    id: plan.source_id.clone(),
                    secret_ready: false,
                    job_succeeded: false,
                    job_name: None,
                    last_transition_time: now_rfc3339(),
                });
            }
        }
    }

    patch_status(
        &ctx,
        &cluster_name,
        StatusInputs {
            observed_generation: generation,
            catalog: CatalogOutcome::Resolved,
            sources,
            prev_conditions,
        },
    )
    .await;

    Ok(Action::requeue(Duration::from_secs(30)))
}

/// Project the current state of one source into a `SourceStatus`. Reads the
/// runtime-password Secret (BYO or managed) and the current-plan-hash Job
/// straight off the API and snapshots the result. The `last_transition_time`
/// here is provisional; `cluster_status::compute` does not re-merge per-source
/// timestamps so this field is a "now" stamp on every reconcile - acceptable
/// because the source array is detail not contract.
async fn observe_source(secret_api: &Api<Secret>, job_api: &Api<Job>, outcome: SourceApplyOutcome) -> SourceStatus {
    let secret_ready = secret_exists(secret_api, &outcome.runtime_secret_ref).await;
    let job_succeeded = job_succeeded(job_api, &outcome.job_name).await;
    SourceStatus {
        id: outcome.source_id,
        secret_ready,
        job_succeeded,
        job_name: Some(outcome.job_name),
        last_transition_time: now_rfc3339(),
    }
}

async fn secret_exists(api: &Api<Secret>, r: &SecretKeyRef) -> bool {
    match api.get_opt(&r.name).await {
        Ok(Some(secret)) => secret.data.as_ref().map(|d| d.contains_key(&r.key)).unwrap_or(false),
        Ok(None) => false,
        Err(e) => {
            warn!(secret = %r.name, "secret_exists lookup failed: {e}");
            false
        }
    }
}

async fn job_succeeded(api: &Api<Job>, name: &str) -> bool {
    match api.get_opt(name).await {
        Ok(Some(j)) => j.status.and_then(|s| s.succeeded).unwrap_or(0) >= 1,
        Ok(None) => false,
        Err(e) => {
            warn!(job = %name, "job_succeeded lookup failed: {e}");
            false
        }
    }
}

fn prior_conditions(cr: &MarsServiceCluster) -> &[crate::crd::spec::Condition] {
    cr.status.as_ref().map(|s| s.conditions.as_slice()).unwrap_or(&[])
}

/// Status patches are best-effort: a status write that races a CR update can
/// 409, and we don't want that to fail the reconcile. log + carry on. Also
/// updates `bootstrap_ready{cluster}` to mirror the freshly-computed condition.
async fn patch_status(ctx: &ClusterCtx, cluster_name: &str, inputs: StatusInputs<'_>) {
    let body = cluster_status::compute(inputs);
    let ready = body
        .conditions
        .iter()
        .any(|c| c.type_ == "BootstrapReady" && c.status == "True");
    ctx.metrics.set_bootstrap_ready(cluster_name, ready);
    if let Err(e) = apply::patch_cluster_status(ctx, cluster_name, body).await {
        warn!(cluster = %cluster_name, "patch cluster status: {e}");
    }
}

#[cfg(test)]
mod tests;
