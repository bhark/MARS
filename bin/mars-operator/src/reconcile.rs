//! Reconcile loop: validate spec, render children, server-side apply,
//! refresh status. Pure of side-effects beyond the kube client and the
//! metrics facade.

use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::api::apps::v1::Deployment;
use kube::api::Api;
use kube::runtime::controller::Action;
use serde_json::Value as JsonValue;
use tracing::{error, info, warn};

use crate::apply;
use crate::bootstrap_gate::{self, Gate, PendingReason};
use crate::children::labels::{self, artifact_store_pvc_name};
use crate::children::pvc::{self, PvcSpec};
use crate::children::runtime_credentials;
use crate::children::{compiler, compiler_service, configmap, pdb, runtime, service, service_monitor};
use crate::compose::ComposeError;
use crate::crd::spec::{MarsService, SpecValidationError, validate_spec};
use crate::effective_config::{self, ResolvedDefinition};
use crate::error::{OperatorError, Result};
use crate::metrics::Metrics;
use crate::owner::owner_reference;
use crate::poller::PollerManager;
use crate::status::{self, ObservedDefinition, Resolution, ResolutionReason, StatusInputs};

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
            degraded: Some(&reason),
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

    let (cm, checksum) = configmap::build(&cr, &resolved.config, owner_ref.clone())?;
    apply::configmap(&ctx, &ns, &cm).await?;

    if fs_store {
        let access_modes = [ARTIFACT_STORE_PVC_ACCESS_MODE.to_string()];
        let art_pvc = pvc::build(
            PvcSpec {
                name: &artifact_store_pvc_name(&svc_name),
                namespace: Some(&ns),
                labels: labels::labels(&svc_name, "artifact-store"),
                size: ARTIFACT_STORE_PVC_SIZE,
                storage_class: "",
                access_modes: &access_modes,
            },
            owner_ref.clone(),
        );
        apply::pvc(&ctx, &ns, &art_pvc).await?;
    }

    let compiler_children = compiler::build(
        &cr,
        &checksum,
        fs_store,
        &ctx.runtime_image,
        &credentials,
        owner_ref.clone(),
    )?;
    apply::pvc(&ctx, &ns, &compiler_children.cache_pvc).await?;
    apply::pvc(&ctx, &ns, &compiler_children.work_pvc).await?;
    apply::deployment(&ctx, &ns, &compiler_children.deployment).await?;

    let compiler_svc = compiler_service::build(&cr, owner_ref.clone())?;
    apply::service(&ctx, &ns, &compiler_svc).await?;

    let compiler_sm = service_monitor::build_compiler(&cr, owner_ref.clone())?;
    apply::service_monitor(
        &ctx,
        &ns,
        &labels::compiler_service_name(&svc_name),
        compiler_sm.as_ref(),
    )
    .await?;

    let runtime_deployment = runtime::build(
        &cr,
        &checksum,
        fs_store,
        &ctx.runtime_image,
        &credentials,
        owner_ref.clone(),
    )?;
    apply::deployment(&ctx, &ns, &runtime_deployment).await?;

    let runtime_service = service::build(&cr, owner_ref.clone())?;
    apply::service(&ctx, &ns, &runtime_service).await?;

    let runtime_sm = service_monitor::build_runtime(&cr, owner_ref.clone())?;
    apply::service_monitor(&ctx, &ns, &labels::runtime_service_name(&svc_name), runtime_sm.as_ref()).await?;

    let runtime_pdb = pdb::build(&cr, owner_ref)?;
    apply::runtime_pdb(&ctx, &ns, &svc_name, runtime_pdb.as_ref()).await?;

    let dep_api: Api<Deployment> = Api::namespaced(ctx.client.clone(), &ns);
    let compiler_dep = dep_api.get_opt(&labels::compiler_deployment_name(&svc_name)).await?;
    let runtime_dep = dep_api.get_opt(&labels::runtime_deployment_name(&svc_name)).await?;

    let compiler_ready = compiler_dep.as_ref().map(status::deployment_ready).unwrap_or(false);
    let runtime_ready = runtime_dep.as_ref().map(status::deployment_ready).unwrap_or(false);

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
        degraded: None,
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

/// PVC defaults for the fs-store artifact volume. Per-service overrides
/// belong on the cluster catalog when the need surfaces; until then the
/// operator picks one shape that works for single-replica deployments and
/// surfaces a Degraded condition for multi-replica + RWO.
const ARTIFACT_STORE_PVC_SIZE: &str = "5Gi";
const ARTIFACT_STORE_PVC_ACCESS_MODE: &str = "ReadWriteOnce";

fn detect_fs_store(effective_cfg: &JsonValue) -> bool {
    effective_cfg
        .get("artifacts")
        .and_then(|a| a.get("store"))
        .and_then(|s| s.get("type"))
        .and_then(|v| v.as_str())
        == Some("fs")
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
        | OperatorError::Compose(ComposeError::InvalidCatalogEntry { .. })
        | OperatorError::Compose(ComposeError::InvalidClusterField { .. }) => (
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
