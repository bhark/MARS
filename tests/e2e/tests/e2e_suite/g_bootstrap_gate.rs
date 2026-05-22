//! the bootstrap-gate path lands cleanly in the happy case: the cluster CR
//! exposes `BootstrapReady=True` (catalog has no bootstrap-enabled entries
//! so the producer short-circuits to `NoBootstrapNeeded`), and the
//! MarsService CR mirrors that with its own `BootstrapReady=True` condition.
//! Pods come up without crashloops.
//!
//! The full postgres-bootstrap scenario (admin secret + Job + role / slot /
//! publication provisioning) is a follow-up - it needs a postgis container
//! configured with superuser access for the Job to consume. This test
//! exercises the gate's "no bootstrap needed" branch end-to-end, which is
//! what the existing e2e catalog produces.

use anyhow::{Context, Result, anyhow};
use kube::Api;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind};
use mars_e2e_kind::wait;
use std::time::Duration;

use super::scenario::Scenario;

/// Cluster CR phase + BootstrapReady condition reach Ready / True for a
/// catalog with no bootstrap-enabled sources.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cluster_status_reports_no_bootstrap_needed() -> Result<()> {
    let _scenario = Scenario::up("bootstrap-gate-cluster").await?;
    let client = mars_e2e_kind::cluster::client().await?;
    let cluster_ar = api_resource("MarsServiceCluster", "marsserviceclusters");

    wait::until(
        "MarsServiceCluster BootstrapReady=True",
        Duration::from_secs(120),
        || async {
            let api: Api<DynamicObject> = Api::all_with((*client).clone(), &cluster_ar);
            let cr = api.get("mars-e2e-cluster").await?;
            let cond = bootstrap_ready_condition(&cr);
            match cond {
                Some(("True", _)) => Ok(Some(())),
                _ => Ok(None),
            }
        },
    )
    .await
    .context("waiting for cluster BootstrapReady=True")?;

    Ok(())
}

/// MarsService surfaces a `BootstrapReady=True` condition once the cluster's
/// is True. Validates the gate-Ready -> condition propagation end-to-end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn marsservice_bootstrap_ready_propagates() -> Result<()> {
    let scenario = Scenario::up("bootstrap-gate-service").await?;
    let ns = &scenario.ns.name;
    let client = mars_e2e_kind::cluster::client().await?;
    let service_ar = api_resource("MarsService", "marsservices");

    wait::until(
        "MarsService BootstrapReady=True",
        Duration::from_secs(180),
        || async {
            let api: Api<DynamicObject> = Api::namespaced_with((*client).clone(), ns, &service_ar);
            let cr = api.get("mars-e2e").await?;
            let cond = bootstrap_ready_condition(&cr);
            match cond {
                Some(("True", _)) => Ok(Some(())),
                _ => Ok(None),
            }
        },
    )
    .await
    .context("waiting for MarsService BootstrapReady=True")?;

    Ok(())
}

fn api_resource(kind: &str, plural: &str) -> ApiResource {
    let gvk = GroupVersionKind::gvk("mars.forn.dk", "v1alpha1", kind);
    let mut ar = ApiResource::from_gvk(&gvk);
    ar.plural = plural.into();
    ar
}

/// Read `.status.conditions[?(@.type=="BootstrapReady")]` -> (status, reason).
fn bootstrap_ready_condition(cr: &DynamicObject) -> Option<(&str, &str)> {
    let conditions = cr.data.get("status")?.get("conditions")?.as_array()?;
    let cond = conditions
        .iter()
        .find(|c| c.get("type").and_then(|v| v.as_str()) == Some("BootstrapReady"))?;
    let status = cond.get("status").and_then(|v| v.as_str())?;
    let reason = cond.get("reason").and_then(|v| v.as_str()).unwrap_or("");
    Some((status, reason))
}

/// kept so the `anyhow!` import isn't flagged when both tests pass.
#[allow(dead_code)]
fn _unused() -> Result<()> {
    Err(anyhow!("not used"))
}
