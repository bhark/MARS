//! Reconcile loop: validate spec, render children, server-side apply,
//! refresh status. Pure of side-effects beyond the kube client and the
//! metrics facade.

mod children_plan;

use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use kube::api::Api;
use kube::runtime::controller::Action;
use serde_json::Value as JsonValue;
use tracing::{error, info, warn};

use crate::apply;
use crate::bootstrap_gate::{self, Gate, PendingReason};
use crate::children::labels;
use crate::children::runtime_credentials;
use crate::compose::ComposeError;
use crate::crd::spec::{MarsService, SpecValidationError, validate_spec};
use crate::effective_config::{self, ResolvedDefinition};
use crate::error::{OperatorError, Result};
use crate::metrics::Metrics;
use crate::owner::owner_reference;
use crate::poller::PollerManager;
use crate::reconcile::children_plan::{ChildrenPlan, SecretRevision};
use crate::status::{self, Degraded, DegradedReason, ObservedDefinition, Resolution, ResolutionReason, StatusInputs};

pub(crate) struct Ctx {
    pub(crate) client: kube::Client,
    pub(crate) metrics: Metrics,
    /// `repo:version` for the runtime/compiler containers. Built once at
    /// startup from CLI/env + operator's own CARGO_PKG_VERSION; identical
    /// for every reconcile.
    pub(crate) runtime_image: String,
    /// Namespace the operator runs in. Cluster-owned bootstrap Secrets live
    /// here; the per-service reconcile mirrors them into the MarsService
    /// namespace so pods can project `MARS_RUNTIME_PASSWORD`.
    pub(crate) operator_namespace: String,
    /// Per-CR poller table for `gitRef` / `s3Ref` definition sources.
    /// Registered on every reconcile pass; unregistered on deletion.
    pub(crate) poller: Arc<PollerManager>,
}

pub(crate) async fn reconcile(cr: Arc<MarsService>, ctx: Arc<Ctx>) -> std::result::Result<Action, OperatorError> {
    let start = Instant::now();
    match reconcile_inner(cr, ctx.clone()).await {
        Ok(action) => {
            ctx.metrics.record("ok", start.elapsed());
            Ok(action)
        }
        Err(e) => {
            error!(error = %e, "reconcile failed");
            ctx.metrics.record("error", start.elapsed());
            ctx.metrics.record_error(e.kind());
            Err(e)
        }
    }
}

async fn reconcile_inner(cr: Arc<MarsService>, ctx: Arc<Ctx>) -> Result<Action> {
    let svc_name = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr
        .metadata
        .namespace
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.namespace".into()))?;
    let generation = cr.metadata.generation.unwrap_or(0);
    let uid = cr.metadata.uid.clone();

    info!(svc = %svc_name, ns = %ns, gen = generation, "reconciling MarsService");

    let owner_ref = owner_reference(cr.as_ref())?;

    // on delete, the cluster bootstrap reconciler owns lifecycle of any
    // postgres-side state; per-service teardown is handled by cascade GC on
    // the owned children. unregister the poller so it does not leak.
    if cr.metadata.deletion_timestamp.is_some() {
        if let Some(u) = uid.as_deref() {
            ctx.poller.unregister(u);
        }
        return Ok(Action::await_change());
    }

    // admission: exactly-one definition variant. typed error maps onto the
    // DefinitionResolved condition.
    if let Err(e) = validate_spec(&cr.spec) {
        let msg = e.to_string();
        warn!(svc = %svc_name, "spec admission failed: {msg}");
        let (catalog, definition) = classify_spec_validation(&e, &msg);
        return surface_resolution_failure(&ctx, &cr, catalog, definition, &msg).await;
    }

    // register the per-CR poller for credentialed definition sources. inline /
    // configMapRef variants are handled inline by the kube watch fan-in.
    if let Some(u) = uid.as_deref() {
        ctx.poller
            .register(u, &ns, &svc_name, &cr.spec.definition, &ctx.client)
            .await?;
    }

    let resolved = match effective_config::resolve(&cr, &ctx.client, &ns).await {
        Ok(out) => out,
        Err(e) => {
            let msg = e.to_string();
            warn!(svc = %svc_name, "effective config: {msg}");
            let (catalog, definition) = classify_resolve_error(&e, &msg);
            return surface_resolution_failure(&ctx, &cr, catalog, definition, &msg).await;
        }
    };

    let config_message = format!(
        "composed from cluster + {} definition (revision {})",
        resolved.definition.adapter, resolved.definition.revision
    );

    if let Err(e) = crate::config_json::validate(&resolved.config) {
        let msg = e.to_string();
        warn!(svc = %svc_name, "effective config invalid: {msg}");
        return surface_config_invalid(&ctx, &cr, &resolved.definition, &msg).await;
    }

    let observed = Some(observed_from(&resolved.definition));
    let fs_store = detect_fs_store(&resolved.config);

    // gate child-application on the cluster bootstrap signal. surfaces the
    // matched Pending reason on this service's BootstrapReady condition and
    // requeues without applying compiler/runtime Deployments. once the
    // cluster's status flips and the watch (controller.rs) wakes this
    // reconcile, we re-enter and proceed.
    let bootstrap = match bootstrap_gate::gate(&resolved.cluster, &cr.spec.sources) {
        Gate::Ready => Resolution::Resolved,
        Gate::Pending { reason, message } => {
            info!(svc = %svc_name, reason = ?reason, "bootstrap gate pending: {message}");
            ctx.metrics
                .inc_gate_blocked(&cr.spec.cluster_ref.name, &svc_name, pending_reason_label(reason));
            return surface_bootstrap_pending(&ctx, &cr, observed, &config_message, reason, &message).await;
        }
    };

    if let Some(reason) = artifact_store_guard(&cr, fs_store) {
        warn!(svc = %svc_name, "degraded: {reason}");
        let status_body = status::compute(StatusInputs {
            observed_generation: generation,
            catalog: Resolution::Resolved,
            definition: Resolution::Resolved,
            definition_observed: observed,
            config_valid: true,
            config_message: &config_message,
            bootstrap,
            children_applied: false,
            children_message: "skipped: degraded",
            compiler_ready: false,
            runtime_ready: false,
            degraded: Some(Degraded {
                reason: DegradedReason::ArtifactStoreAccessMode,
                message: &reason,
            }),
            prev_conditions: prior_conditions(&cr),
        });
        apply::patch_status(&ctx, &svc_name, &ns, status_body).await?;
        return Ok(Action::requeue(Duration::from_secs(30)));
    }

    // mirror cluster-owned runtime password Secrets into this MarsService's
    // namespace so the compiler / runtime can project them as env. precondition
    // is enforced by the bootstrap gate above: if a required source's upstream
    // Secret is missing here, it's a gate regression and we hard-error.
    let credentials = runtime_credentials::ensure(
        &ctx.client,
        &resolved.cluster,
        &cr.spec.sources,
        &ctx.operator_namespace,
        &ns,
        owner_ref.clone(),
    )
    .await?;

    // Collect resourceVersions for every Secret the pod templates project
    // from. Folded into the pod-checksum annotation so a rotation rolls the
    // StatefulSet without an external `reloader` operator. BYO refs that
    // resolve to a missing Secret simply contribute no revision; the missing
    // Secret manifests later as a pod-side projection failure with its own
    // surface.
    let secret_revisions = collect_secret_revisions(&ctx, &ns, &cr, &credentials).await?;

    let plan = ChildrenPlan::build(
        &cr,
        &resolved.config,
        fs_store,
        &ctx.runtime_image,
        &credentials,
        &secret_revisions,
        owner_ref,
    )?;
    plan.apply(&ctx, &ns, &svc_name).await?;

    let dep_api: Api<Deployment> = Api::namespaced(ctx.client.clone(), &ns);
    let sts_api: Api<StatefulSet> = Api::namespaced(ctx.client.clone(), &ns);
    let compiler_dep = dep_api.get_opt(&labels::compiler_deployment_name(&svc_name)).await?;
    let runtime_sts = sts_api.get_opt(&labels::runtime_deployment_name(&svc_name)).await?;

    let compiler_ready = compiler_dep.as_ref().map(status::deployment_ready).unwrap_or(false);
    let runtime_ready = runtime_sts.as_ref().map(status::stateful_set_ready).unwrap_or(false);

    let pvc_drift = detect_pvc_drift(&ctx, &ns, &svc_name, &cr).await?;
    let pvc_drift_msg = pvc_drift.as_deref();

    let status_body = status::compute(StatusInputs {
        observed_generation: generation,
        catalog: Resolution::Resolved,
        definition: Resolution::Resolved,
        definition_observed: observed,
        config_valid: true,
        config_message: &config_message,
        bootstrap,
        children_applied: true,
        children_message: "all children applied",
        compiler_ready,
        runtime_ready,
        degraded: pvc_drift_msg.map(|message| Degraded {
            reason: DegradedReason::PvcImmutable,
            message,
        }),
        prev_conditions: prior_conditions(&cr),
    });
    apply::patch_status(&ctx, &svc_name, &ns, status_body).await?;

    Ok(Action::requeue(Duration::from_secs(30)))
}

/// Live conditions from the CR's status subresource, or an empty slice when
/// status has not yet been written. Threaded into `StatusInputs.prev_conditions`
/// so `compute()` can preserve `last_transition_time` across reconciles that
/// re-assert the same status value.
fn prior_conditions(cr: &MarsService) -> &[crate::crd::spec::Condition] {
    cr.status.as_ref().map(|s| s.conditions.as_slice()).unwrap_or(&[])
}

fn pending_reason_label(r: PendingReason) -> &'static str {
    match r {
        PendingReason::WaitingForBootstrap => "WaitingForBootstrap",
        PendingReason::CatalogInvalid => "CatalogInvalid",
        PendingReason::StatusMissing => "StatusMissing",
    }
}

/// `(name, namespace, generation)` triple. Used by the surface helpers so
/// they don't redundantly enumerate the metadata params their callers already
/// pulled off `cr`.
fn cr_coords(cr: &MarsService) -> Result<(String, String, i64)> {
    let name = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr
        .metadata
        .namespace
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.namespace".into()))?;
    let generation = cr.metadata.generation.unwrap_or(0);
    Ok((name, ns, generation))
}

fn detect_fs_store(effective_cfg: &JsonValue) -> bool {
    effective_cfg
        .get("artifacts")
        .and_then(|a| a.get("store"))
        .and_then(|s| s.get("type"))
        .and_then(|v| v.as_str())
        == Some("fs")
}

/// Compare desired PVC storage requests against the live PVCs. PVCs are
/// `apply::pvc` create-only in v1 (and Kubernetes outright rejects shrinks),
/// so a `compiler.storage.cacheSize` / `workSize` bump otherwise silently
/// no-ops. Surface the drift on the Degraded condition with a remediation
/// hint instead.
async fn detect_pvc_drift(ctx: &Ctx, ns: &str, svc_name: &str, cr: &MarsService) -> Result<Option<String>> {
    use k8s_openapi::api::core::v1::PersistentVolumeClaim;
    let api: Api<PersistentVolumeClaim> = Api::namespaced(ctx.client.clone(), ns);
    let cache_observed = api.get_opt(&labels::compiler_cache_pvc_name(svc_name)).await?;
    let work_observed = api.get_opt(&labels::compiler_work_pvc_name(svc_name)).await?;
    Ok(pvc_drift_message(&[
        (
            "cacheSize",
            &cr.spec.compiler.storage.cache_size,
            cache_observed.as_ref(),
        ),
        ("workSize", &cr.spec.compiler.storage.work_size, work_observed.as_ref()),
    ]))
}

/// Pure drift comparator. Returns a single combined message when any of the
/// (field, desired, live) tuples disagree, or `None` when every live PVC's
/// `spec.resources.requests.storage` matches the desired Quantity (or the
/// PVC does not yet exist - first reconcile).
pub(crate) fn pvc_drift_message(
    pvcs: &[(
        &str,
        &String,
        Option<&k8s_openapi::api::core::v1::PersistentVolumeClaim>,
    )],
) -> Option<String> {
    let mut drifts = Vec::new();
    for (field, desired, observed) in pvcs {
        let Some(live) = observed else { continue };
        let live_size = live
            .spec
            .as_ref()
            .and_then(|s| s.resources.as_ref())
            .and_then(|r| r.requests.as_ref())
            .and_then(|m| m.get("storage"))
            .map(|q| q.0.as_str())
            .unwrap_or("");
        if live_size != desired.as_str() {
            drifts.push(format!("{field}: current={live_size}, desired={desired}"));
        }
    }
    if drifts.is_empty() {
        None
    } else {
        Some(format!(
            "PVC storage is immutable in Kubernetes. To resize, delete the PVC (data loss) or recreate the MarsService. {}",
            drifts.join("; ")
        ))
    }
}

/// Snapshot resourceVersions of every Secret the pod templates project
/// from. The collected revisions feed `compose_pod_checksum`, which folds
/// them into the pod-template annotation so the StatefulSet rolls when any
/// referenced Secret rotates - no external `reloader` operator required.
///
/// Inputs:
/// - Per-source mirror Secrets in the service namespace (operator-owned,
///   keyed off `runtime_credentials::ensure` output).
/// - `spec.artifact_store_credentials_ref` BYO Secret in the service
///   namespace.
///
/// A Secret that does not (yet) exist contributes no entry rather than
/// erroring. The pod will fail projection at runtime with its own typed
/// surface, and once the user lands the Secret, the next reconcile picks up
/// its first resourceVersion and folds it in.
async fn collect_secret_revisions(
    ctx: &Ctx,
    ns: &str,
    cr: &MarsService,
    credentials: &[crate::children::runtime_credentials::RuntimeCredential],
) -> Result<Vec<SecretRevision>> {
    use k8s_openapi::api::core::v1::Secret;
    let api: Api<Secret> = Api::namespaced(ctx.client.clone(), ns);

    let mut names: Vec<String> = credentials.iter().map(|c| c.secret_ref.name.clone()).collect();
    if let Some(byo) = cr.spec.artifact_store_credentials_ref.as_ref() {
        names.push(byo.name.clone());
    }
    names.sort();
    names.dedup();

    let mut out = Vec::with_capacity(names.len());
    for name in names {
        if let Some(secret) = api.get_opt(&name).await? {
            let Some(rv) = secret.metadata.resource_version else {
                continue;
            };
            out.push(SecretRevision {
                name,
                resource_version: rv,
            });
        }
    }
    Ok(out)
}

/// fs store + multi-replica runtime requires RWX access. The operator owns
/// PVC sizing now (no service-side override), and the default access modes
/// are RWO; multi-replica with the default lands in a Degraded condition.
fn artifact_store_guard(cr: &MarsService, fs_store: bool) -> Option<String> {
    if fs_store && cr.spec.runtime.replicas > 1 {
        Some(format!(
            "artifacts.store.type=fs with runtime.replicas={} requires a ReadWriteMany volume; \
             current operator-managed PVC is ReadWriteOnce",
            cr.spec.runtime.replicas
        ))
    } else {
        None
    }
}

pub(crate) fn error_policy(_cr: Arc<MarsService>, error: &OperatorError, _ctx: Arc<Ctx>) -> Action {
    error!(error = %error, "reconcile error_policy fired");
    Action::requeue(Duration::from_secs(15))
}

async fn surface_resolution_failure(
    ctx: &Ctx,
    cr: &MarsService,
    catalog: Resolution<'_>,
    definition: Resolution<'_>,
    message: &str,
) -> Result<Action> {
    let (svc_name, ns, generation) = cr_coords(cr)?;
    let status_body = status::compute(StatusInputs {
        observed_generation: generation,
        catalog,
        definition,
        definition_observed: None,
        config_valid: false,
        config_message: message,
        bootstrap: Resolution::Skipped {
            blocked_by: "ConfigValid",
        },
        children_applied: false,
        children_message: "skipped: config invalid",
        compiler_ready: false,
        runtime_ready: false,
        degraded: None,
        prev_conditions: prior_conditions(cr),
    });
    apply::patch_status(ctx, &svc_name, &ns, status_body).await?;
    Ok(Action::requeue(Duration::from_secs(30)))
}

async fn surface_config_invalid(
    ctx: &Ctx,
    cr: &MarsService,
    resolved_def: &ResolvedDefinition,
    message: &str,
) -> Result<Action> {
    let (svc_name, ns, generation) = cr_coords(cr)?;
    let status_body = status::compute(StatusInputs {
        observed_generation: generation,
        catalog: Resolution::Resolved,
        definition: Resolution::Resolved,
        definition_observed: Some(observed_from(resolved_def)),
        config_valid: false,
        config_message: message,
        bootstrap: Resolution::Skipped {
            blocked_by: "ConfigValid",
        },
        children_applied: false,
        children_message: "skipped: config invalid",
        compiler_ready: false,
        runtime_ready: false,
        degraded: None,
        prev_conditions: prior_conditions(cr),
    });
    apply::patch_status(ctx, &svc_name, &ns, status_body).await?;
    Ok(Action::requeue(Duration::from_secs(30)))
}

async fn surface_bootstrap_pending(
    ctx: &Ctx,
    cr: &MarsService,
    observed: Option<ObservedDefinition<'_>>,
    config_message: &str,
    reason: PendingReason,
    message: &str,
) -> Result<Action> {
    let (svc_name, ns, generation) = cr_coords(cr)?;
    let bootstrap = match reason {
        PendingReason::StatusMissing => Resolution::Skipped {
            blocked_by: "ClusterBootstrap",
        },
        PendingReason::WaitingForBootstrap => Resolution::Failed {
            reason: ResolutionReason::WaitingForBootstrap,
            message,
        },
        PendingReason::CatalogInvalid => Resolution::Failed {
            reason: ResolutionReason::InvalidCatalog,
            message,
        },
    };
    let status_body = status::compute(StatusInputs {
        observed_generation: generation,
        catalog: Resolution::Resolved,
        definition: Resolution::Resolved,
        definition_observed: observed,
        config_valid: true,
        config_message,
        bootstrap,
        children_applied: false,
        children_message: "skipped: waiting for cluster bootstrap",
        compiler_ready: false,
        runtime_ready: false,
        degraded: None,
        prev_conditions: prior_conditions(cr),
    });
    apply::patch_status(ctx, &svc_name, &ns, status_body).await?;
    Ok(Action::requeue(Duration::from_secs(30)))
}

fn observed_from(rd: &ResolvedDefinition) -> ObservedDefinition<'_> {
    ObservedDefinition {
        adapter: rd.adapter,
        revision: rd.revision.as_str(),
    }
}

fn classify_spec_validation<'a>(e: &SpecValidationError, msg: &'a str) -> (Resolution<'a>, Resolution<'a>) {
    match e {
        SpecValidationError::DefinitionVariantCount(_) => (
            Resolution::Resolved,
            Resolution::Failed {
                reason: ResolutionReason::ExactlyOneViolated,
                message: msg,
            },
        ),
    }
}

fn classify_resolve_error<'a>(e: &OperatorError, msg: &'a str) -> (Resolution<'a>, Resolution<'a>) {
    match e {
        OperatorError::ClusterNotFound(_) => (
            Resolution::Failed {
                reason: ResolutionReason::ClusterNotFound,
                message: msg,
            },
            Resolution::Skipped {
                blocked_by: "CatalogResolved",
            },
        ),
        OperatorError::Compose(ComposeError::UnknownSourceId { .. }) => (
            Resolution::Failed {
                reason: ResolutionReason::UnknownSourceId,
                message: msg,
            },
            Resolution::Resolved,
        ),
        OperatorError::Compose(ComposeError::CatalogEntryMissingId { .. })
        | OperatorError::Compose(ComposeError::InvalidCatalogEntry { .. }) => (
            Resolution::Failed {
                reason: ResolutionReason::InvalidCatalog,
                message: msg,
            },
            Resolution::Resolved,
        ),
        OperatorError::DefinitionResolve(_) => (
            Resolution::Resolved,
            Resolution::Failed {
                reason: ResolutionReason::DefinitionResolveError,
                message: msg,
            },
        ),
        OperatorError::DefinitionFetch(_) => (
            Resolution::Resolved,
            Resolution::Failed {
                reason: ResolutionReason::DefinitionFetchError,
                message: msg,
            },
        ),
        OperatorError::DefinitionDecode(_) => (
            Resolution::Resolved,
            Resolution::Failed {
                reason: ResolutionReason::DefinitionDecodeError,
                message: msg,
            },
        ),
        _ => (
            Resolution::Failed {
                reason: ResolutionReason::Internal,
                message: msg,
            },
            Resolution::Failed {
                reason: ResolutionReason::Internal,
                message: msg,
            },
        ),
    }
}

#[cfg(test)]
mod tests;
