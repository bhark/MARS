//! Thin SSA wrappers around the kube API. Each function patches one resource
//! kind using the operator's shared field manager; `runtime_pdb` and
//! `service_monitor` additionally garbage-collect their sibling when the
//! spec field is absent or disabled.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use k8s_openapi::api::core::v1::{ConfigMap, PersistentVolumeClaim, Service};
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use kube::api::{Api, Patch, PatchParams};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::warn;

use crate::children::labels;
use crate::cluster_reconcile::ClusterCtx;
use crate::crd::cluster::{MarsServiceCluster, MarsServiceClusterStatus};
use crate::crd::external::service_monitor::ServiceMonitor;
use crate::crd::spec::MarsService;
use crate::error::Result;
use crate::reconcile::Ctx;

pub(crate) async fn configmap(ctx: &Ctx, ns: &str, cm: &ConfigMap) -> Result<()> {
    let api: Api<ConfigMap> = Api::namespaced(ctx.client.clone(), ns);
    let name = cm.metadata.name.as_deref().unwrap_or("");
    api.patch(
        name,
        &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
        &Patch::Apply(cm),
    )
    .await?;
    Ok(())
}

pub(crate) async fn pvc(ctx: &Ctx, ns: &str, pvc: &PersistentVolumeClaim) -> Result<()> {
    let api: Api<PersistentVolumeClaim> = Api::namespaced(ctx.client.clone(), ns);
    let name = pvc.metadata.name.as_deref().unwrap_or("");
    // create-only: PVC spec fields are largely immutable. if it exists we
    // leave it alone; mismatch surfaces via observed object events.
    if api.get_opt(name).await?.is_some() {
        return Ok(());
    }
    api.patch(
        name,
        &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
        &Patch::Apply(pvc),
    )
    .await?;
    Ok(())
}

pub(crate) async fn deployment(ctx: &Ctx, ns: &str, dep: &Deployment) -> Result<()> {
    let api: Api<Deployment> = Api::namespaced(ctx.client.clone(), ns);
    let name = dep.metadata.name.as_deref().unwrap_or("");
    api.patch(
        name,
        &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
        &Patch::Apply(dep),
    )
    .await?;
    Ok(())
}

pub(crate) async fn stateful_set(ctx: &Ctx, ns: &str, sts: &StatefulSet) -> Result<()> {
    let api: Api<StatefulSet> = Api::namespaced(ctx.client.clone(), ns);
    let name = sts.metadata.name.as_deref().unwrap_or("");
    api.patch(
        name,
        &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
        &Patch::Apply(sts),
    )
    .await?;
    Ok(())
}

/// Upgrade-path GC: prior versions managed the runtime as a Deployment under
/// the same name (`<svc>-runtime`). Once the operator switches it to a
/// StatefulSet the old Deployment is orphaned (different kind, same name).
/// We delete it explicitly so pods rendered by the stale ReplicaSet don't
/// race the StatefulSet for the runtime Service's endpoints. Idempotent:
/// 404 is the steady-state.
pub(crate) async fn delete_legacy_runtime_deployment(ctx: &Ctx, ns: &str, name: &str) -> Result<()> {
    let api: Api<Deployment> = Api::namespaced(ctx.client.clone(), ns);
    match api.delete(name, &Default::default()).await {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(e)) if e.code == 404 => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub(crate) async fn service(ctx: &Ctx, ns: &str, svc: &Service) -> Result<()> {
    let api: Api<Service> = Api::namespaced(ctx.client.clone(), ns);
    let name = svc.metadata.name.as_deref().unwrap_or("");
    api.patch(
        name,
        &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
        &Patch::Apply(svc),
    )
    .await?;
    Ok(())
}

/// Apply when present, garbage-collect when absent. Toggling the
/// CR's `runtime.podDisruptionBudget` off removes the sibling.
pub(crate) async fn runtime_pdb(ctx: &Ctx, ns: &str, svc_name: &str, pdb: Option<&PodDisruptionBudget>) -> Result<()> {
    pdb_apply_or_delete(ctx, ns, &labels::runtime_pdb_name(svc_name), pdb).await
}

/// Apply when present, garbage-collect when absent. Mirrors `runtime_pdb`;
/// the compiler PDB defaults to `maxUnavailable: 0` but can be disabled via
/// `compiler.podDisruptionBudget.enabled: false`, at which point the sibling
/// is collected.
pub(crate) async fn compiler_pdb(ctx: &Ctx, ns: &str, svc_name: &str, pdb: Option<&PodDisruptionBudget>) -> Result<()> {
    pdb_apply_or_delete(ctx, ns, &labels::compiler_pdb_name(svc_name), pdb).await
}

async fn pdb_apply_or_delete(ctx: &Ctx, ns: &str, name: &str, pdb: Option<&PodDisruptionBudget>) -> Result<()> {
    let api: Api<PodDisruptionBudget> = Api::namespaced(ctx.client.clone(), ns);
    match pdb {
        Some(obj) => {
            api.patch(
                name,
                &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
                &Patch::Apply(obj),
            )
            .await?;
        }
        None => match api.delete(name, &Default::default()).await {
            Ok(_) => {}
            Err(kube::Error::Api(e)) if e.code == 404 => {}
            Err(e) => return Err(e.into()),
        },
    }
    Ok(())
}

/// Apply when present, garbage-collect when absent. Gated by a cached
/// discovery probe so a misconfigured `serviceMonitor: enabled: true` on a
/// cluster without the `monitoring.coreos.com` CRD logs a warn and skips
/// instead of spamming reconcile errors. The probe re-runs once per TTL so
/// installing the CRD post-startup heals automatically. Keyed on the SM's
/// own name so the same lane services both runtime and compiler siblings.
pub(crate) async fn service_monitor(ctx: &Ctx, ns: &str, name: &str, sm: Option<&ServiceMonitor>) -> Result<()> {
    if !service_monitor_crd_present(&ctx.client).await {
        if sm.is_some() {
            warn!(
                ns = %ns, name = %name,
                "monitoring.coreos.com/v1/ServiceMonitor CRD not registered; skipping ServiceMonitor apply"
            );
        }
        // no apply, and no delete - touching the API would just 404.
        return Ok(());
    }

    let api: Api<ServiceMonitor> = Api::namespaced(ctx.client.clone(), ns);
    match sm {
        Some(obj) => {
            api.patch(
                name,
                &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
                &Patch::Apply(obj),
            )
            .await?;
        }
        None => match api.delete(name, &Default::default()).await {
            Ok(_) => {}
            Err(kube::Error::Api(e)) if e.code == 404 => {}
            Err(e) => return Err(e.into()),
        },
    }
    Ok(())
}

/// 5-min TTL discovery cache for the prometheus-operator CRD. Installing the
/// CRD post-startup is picked up on the next reconcile cycle that crosses the
/// TTL boundary, without bouncing the operator.
const SERVICE_MONITOR_CRD_TTL: Duration = Duration::from_secs(300);

async fn service_monitor_crd_present(client: &kube::Client) -> bool {
    static CACHE: OnceLock<Mutex<Option<(bool, Instant)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache.lock().await;
    if let Some((v, at)) = *guard
        && at.elapsed() < SERVICE_MONITOR_CRD_TTL
    {
        return v;
    }
    let present = probe_service_monitor_crd(client).await;
    *guard = Some((present, Instant::now()));
    present
}

async fn probe_service_monitor_crd(client: &kube::Client) -> bool {
    match client.list_api_group_resources("monitoring.coreos.com/v1").await {
        Ok(list) => list.resources.iter().any(|r| r.kind == "ServiceMonitor"),
        Err(_) => false,
    }
}

pub(crate) async fn patch_status(
    ctx: &Ctx,
    name: &str,
    ns: &str,
    status_body: crate::crd::spec::MarsServiceStatus,
) -> Result<()> {
    let api: Api<MarsService> = Api::namespaced(ctx.client.clone(), ns);
    let body = json!({ "status": status_body });
    api.patch_status(name, &PatchParams::default(), &Patch::Merge(&body))
        .await?;
    Ok(())
}

pub(crate) async fn patch_cluster_status(
    ctx: &ClusterCtx,
    name: &str,
    status_body: MarsServiceClusterStatus,
) -> Result<()> {
    let api: Api<MarsServiceCluster> = Api::all(ctx.client.clone());
    let body = json!({ "status": status_body });
    api.patch_status(name, &PatchParams::default(), &Patch::Merge(&body))
        .await?;
    Ok(())
}
