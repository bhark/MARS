//! Cluster-scoped reconciler for `MarsServiceCluster`. Owns one bootstrap Job
//! per (cluster, source) pair whose catalog entry declares a `bootstrap`
//! block, and on CR delete spawns one teardown Job per provisioned source
//! that drops the slot / publication / role per `TeardownPolicy` before the
//! finalizer is released and cascade GC sweeps the owned children.

use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::Secret;
use kube::api::{Api, Patch, PatchParams};
use kube::core::ObjectMeta;
use kube::runtime::controller::Action;
use kube::runtime::finalizer::{Event as FinalizerEvent, finalizer};
use serde_json::json;
use tracing::{error, info, warn};

use crate::apply;
use crate::cluster_status::{self, CatalogOutcome, StatusInputs, TeardownInputs, TeardownSourceStatus};
use crate::conditions::now_rfc3339;
use crate::crd::cluster::{MarsServiceCluster, SecretKeyRef, SourceStatus};
use crate::error::{OperatorError, Result};
use crate::metrics::Metrics;
use crate::owner::owner_reference;

mod jobs;
pub(crate) mod plan;
mod secrets;

use jobs::{SourceApplyOutcome, TeardownOutcome, TeardownState};
use plan::plan_jobs;

/// Operator-owned finalizer that gates `MarsServiceCluster` deletion on
/// successful postgres-side teardown of every provisioned source.
pub(crate) const CLUSTER_FINALIZER: &str = "mars.forn.dk/cluster-teardown";

/// Escape hatch: set `mars.forn.dk/force-teardown: "true"` on a
/// `MarsServiceCluster` to skip the postgres-side teardown Job and release the
/// finalizer immediately. Used when the source is unreachable and the
/// teardown Job can never succeed, which would otherwise wedge the CR in
/// `Terminating` forever. The slot / publication / role may be left behind on
/// the source.
pub(crate) const FORCE_TEARDOWN_ANNOTATION: &str = "mars.forn.dk/force-teardown";

fn force_teardown_requested(cr: &MarsServiceCluster) -> bool {
    cr.metadata
        .annotations
        .as_ref()
        .and_then(|a| a.get(FORCE_TEARDOWN_ANNOTATION))
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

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
    let api: Api<MarsServiceCluster> = Api::all(ctx.client.clone());

    // install the finalizer ourselves before delegating to the kube helper.
    // the helper's add-path issues a json-patch `test /metadata/finalizers ==
    // null` precondition that fails with 422 when the stored CR carries
    // `finalizers: []` (a shape SSA / apiserver round-trips routinely),
    // silently leaving the CR with no finalizer and no teardown gate. a merge
    // patch is idempotent and tolerant of both `null` and `[]`, so it lands on
    // first reconcile regardless. the helper still owns removal on cleanup.
    if let Err(e) = ensure_finalizer(&api, &cr).await {
        error!(error = %e, "cluster finalizer install failed");
        ctx.metrics.record("cluster_error", start.elapsed());
        ctx.metrics.record_error(e.kind());
        return Err(e);
    }

    let result = finalizer(&api, CLUSTER_FINALIZER, cr, |event| async {
        match event {
            FinalizerEvent::Apply(cr) => reconcile_apply(cr, ctx.clone()).await,
            FinalizerEvent::Cleanup(cr) => reconcile_cleanup(cr, ctx.clone()).await,
        }
    })
    .await
    .map_err(OperatorError::from);

    match result {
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

/// Idempotently ensure `CLUSTER_FINALIZER` is present on a live (non-deleting)
/// CR via a merge patch. No-op once installed or when the CR is being deleted
/// (the kube helper drives removal in that case). Robust to a stored
/// `finalizers: []` that breaks the helper's own `test == null` add precondition.
async fn ensure_finalizer(api: &Api<MarsServiceCluster>, cr: &MarsServiceCluster) -> Result<()> {
    if !needs_finalizer(&cr.metadata, CLUSTER_FINALIZER) {
        return Ok(());
    }
    let name = cr
        .metadata
        .name
        .as_deref()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))?;

    let mut finalizers = cr.metadata.finalizers.clone().unwrap_or_default();
    finalizers.push(CLUSTER_FINALIZER.to_string());
    let body = json!({ "metadata": { "finalizers": finalizers } });
    api.patch(name, &PatchParams::default(), &Patch::Merge(&body)).await?;
    Ok(())
}

/// Pure decision: a finalizer must be installed only when it is absent and the
/// object is not already being deleted. Once deletion has begun, finalizer
/// removal is the kube helper's job; re-adding here would wedge the delete.
fn needs_finalizer(meta: &ObjectMeta, finalizer_name: &str) -> bool {
    if meta.deletion_timestamp.is_some() {
        return false;
    }
    !meta
        .finalizers
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .any(|f| f == finalizer_name)
}

async fn reconcile_apply(cr: Arc<MarsServiceCluster>, ctx: Arc<ClusterCtx>) -> Result<Action> {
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

/// Drive postgres-side teardown for every provisioned source. Returns
/// `Action::await_change` once all teardowns succeed (kube-rs finalizer
/// helper then removes the finalizer; cascade GC drops the owned Jobs +
/// Secrets + ConfigMap). Pending teardowns produce a short requeue; failed
/// teardowns produce a longer requeue and leave the finalizer in place so
/// operators see `Teardown=False / TeardownFailed` indefinitely until
/// resolved.
async fn reconcile_cleanup(cr: Arc<MarsServiceCluster>, ctx: Arc<ClusterCtx>) -> Result<Action> {
    let cluster_name = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))?;
    info!(cluster = %cluster_name, "tearing down MarsServiceCluster");

    // escape hatch for a wedged source: skip the teardown Job entirely and let
    // the finalizer helper drop the finalizer so the CR can be GC'd. the
    // postgres-side slot/publication/role may remain and must be cleaned up by
    // hand.
    if force_teardown_requested(&cr) {
        warn!(
            cluster = %cluster_name,
            annotation = FORCE_TEARDOWN_ANNOTATION,
            "force-teardown requested; skipping source teardown Job and releasing finalizer. \
             replication slot / publication / role may remain on the source and must be dropped manually"
        );
        return Ok(Action::await_change());
    }

    let owner = owner_reference(cr.as_ref())?;
    let ns = ctx.operator_namespace.as_str();
    let generation = cr.metadata.generation.unwrap_or(0);
    let prev_conditions = prior_conditions(&cr);

    let plans = match plan_jobs(&cr) {
        Ok(p) => p,
        Err(e) => {
            // catalog has degraded to unparseable since provisioning; there
            // is nothing actionable left, so log + release the finalizer to
            // let GC proceed. Operators can still review owned Secrets to
            // discover what was provisioned.
            warn!(cluster = %cluster_name, "catalog parse during teardown: {e}; releasing finalizer");
            return Ok(Action::await_change());
        }
    };

    let active: Vec<_> = plans.iter().filter(|p| p.bootstrap.enabled).collect();
    if active.is_empty() {
        info!(cluster = %cluster_name, "no provisioned sources; releasing finalizer");
        return Ok(Action::await_change());
    }

    let mut outcomes: Vec<TeardownOutcome> = Vec::with_capacity(active.len());
    let mut had_error = false;
    for plan in &active {
        match jobs::apply_teardown_one(&ctx, &cluster_name, ns, plan, owner.clone()).await {
            Ok(Some(outcome)) => outcomes.push(outcome),
            Ok(None) => {}
            Err(e) => {
                error!(cluster = %cluster_name, source = %plan.source_id, "teardown apply: {e}");
                outcomes.push(TeardownOutcome {
                    source_id: plan.source_id.clone(),
                    job_name: String::new(),
                    state: TeardownState::Pending,
                });
                had_error = true;
            }
        }
    }

    let any_failed = outcomes.iter().any(|o| o.state == TeardownState::Failed);
    let all_done = outcomes.iter().all(|o| o.state == TeardownState::Succeeded);

    patch_teardown_status(
        &ctx,
        &cluster_name,
        TeardownInputs {
            observed_generation: generation,
            prev_conditions,
            sources: outcomes
                .iter()
                .map(|o| TeardownSourceStatus {
                    id: o.source_id.clone(),
                    job_name: o.job_name.clone(),
                    succeeded: o.state == TeardownState::Succeeded,
                    failed: o.state == TeardownState::Failed,
                })
                .collect(),
        },
    )
    .await;

    if all_done && !had_error {
        info!(cluster = %cluster_name, "all sources torn down; releasing finalizer");
        return Ok(Action::await_change());
    }
    if any_failed {
        return Ok(Action::requeue(Duration::from_secs(60)));
    }
    Ok(Action::requeue(Duration::from_secs(15)))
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

/// Same contract as `patch_status` but for the cleanup branch. Does not flip
/// `bootstrap_ready{cluster}` - that gauge tracks last-known provisioning
/// truth and stays whatever it was before deletion started.
async fn patch_teardown_status(ctx: &ClusterCtx, cluster_name: &str, inputs: TeardownInputs<'_>) {
    let body = cluster_status::compute_teardown(inputs);
    if let Err(e) = apply::patch_cluster_status(ctx, cluster_name, body).await {
        warn!(cluster = %cluster_name, "patch cluster teardown status: {e}");
    }
}

#[cfg(test)]
mod tests;
