//! Per-CR child-object plan: builds every owned resource in one pure pass
//! and applies them in one async pass. The reconcile loop only sees
//! `build` + `apply`; the per-toggle decisions (fs-store artifact PVC,
//! optional ServiceMonitor siblings, optional PDB) live here as data on
//! the plan struct.

use k8s_openapi::api::apps::v1::StatefulSet;
use k8s_openapi::api::core::v1::{ConfigMap, PersistentVolumeClaim, Service};
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
use serde_json::Value as JsonValue;

use crate::apply;
use crate::children::compiler::{self, CompilerChildren};
use crate::children::labels::{self, artifact_store_pvc_name};
use crate::children::pvc::{self, PvcSpec};
use crate::children::runtime_credentials::RuntimeCredential;
use crate::children::{compiler_service, configmap, pdb, runtime, service, service_monitor};
use crate::crd::external::service_monitor::ServiceMonitor;
use crate::crd::spec::MarsService;
use crate::error::Result;
use crate::reconcile::Ctx;

/// PVC defaults for the fs-store artifact volume. Per-service overrides
/// belong on the cluster catalog when the need surfaces; until then the
/// operator picks one shape that works for single-replica deployments and
/// surfaces a Degraded condition for multi-replica + RWO.
const ARTIFACT_STORE_PVC_SIZE: &str = "5Gi";
const ARTIFACT_STORE_PVC_ACCESS_MODE: &str = "ReadWriteOnce";

/// One (Secret name, resourceVersion) pair. The pod-checksum stirs every
/// referenced Secret's revision into the rollout annotation so rotation
/// triggers a rolling update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecretRevision {
    pub(crate) name: String,
    pub(crate) resource_version: String,
}

/// Combine the canonical config checksum with sorted Secret revisions into
/// a single hex digest. Sort by name to keep the digest stable regardless of
/// the order the reconcile loop discovers Secrets in. Pure function so unit
/// tests can pin its output without standing up the kube client.
pub(crate) fn compose_pod_checksum(config_checksum: &str, secret_revisions: &[SecretRevision]) -> String {
    let mut sorted: Vec<&SecretRevision> = secret_revisions.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut hasher = blake3::Hasher::new();
    hasher.update(config_checksum.as_bytes());
    for rev in sorted {
        hasher.update(b"\0");
        hasher.update(rev.name.as_bytes());
        hasher.update(b"=");
        hasher.update(rev.resource_version.as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

pub(crate) struct ChildrenPlan {
    configmap: ConfigMap,
    artifact_store_pvc: Option<PersistentVolumeClaim>,
    compiler: CompilerChildren,
    compiler_service: Service,
    compiler_service_monitor: Option<ServiceMonitor>,
    compiler_pdb: Option<PodDisruptionBudget>,
    runtime_statefulset: StatefulSet,
    runtime_service: Service,
    runtime_governing_service: Service,
    runtime_service_monitor: Option<ServiceMonitor>,
    runtime_pdb: Option<PodDisruptionBudget>,
}

impl ChildrenPlan {
    pub(crate) fn build(
        cr: &MarsService,
        config: &JsonValue,
        fs_store: bool,
        runtime_image: &str,
        credentials: &[RuntimeCredential],
        secret_revisions: &[SecretRevision],
        owner_ref: OwnerReference,
    ) -> Result<Self> {
        let svc_name = cr
            .metadata
            .name
            .as_deref()
            .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
        let ns = cr.metadata.namespace.as_deref();

        let (configmap, config_checksum) = configmap::build(cr, config, owner_ref.clone())?;
        // pod checksum mixes the canonical config checksum with the
        // resourceVersions of every Secret the pod templates project. A
        // rotation of any referenced Secret (BYO artifact-store creds, BYO
        // runtime password, or the operator-managed mirror itself) thus
        // changes the annotation and triggers a rolling update without
        // requiring a separate `reloader` operator.
        let checksum = compose_pod_checksum(&config_checksum, secret_revisions);

        let artifact_store_pvc = fs_store.then(|| build_artifact_store_pvc(svc_name, ns, owner_ref.clone()));

        let runtime_needs_live_db = runtime_needs_live_db(config);

        let compiler = compiler::build(cr, &checksum, fs_store, runtime_image, credentials, owner_ref.clone())?;
        let compiler_service = compiler_service::build(cr, owner_ref.clone())?;
        let compiler_service_monitor = service_monitor::build_compiler(cr, owner_ref.clone())?;
        let compiler_pdb = pdb::build_compiler(cr, owner_ref.clone())?;

        let runtime_statefulset = runtime::build(
            cr,
            &checksum,
            fs_store,
            runtime_needs_live_db,
            runtime_image,
            credentials,
            owner_ref.clone(),
        )?;
        let runtime_service = service::build(cr, owner_ref.clone())?;
        let runtime_governing_service = service::build_governing(cr, owner_ref.clone())?;
        let runtime_service_monitor = service_monitor::build_runtime(cr, owner_ref.clone())?;
        let runtime_pdb = pdb::build(cr, owner_ref)?;

        Ok(Self {
            configmap,
            artifact_store_pvc,
            compiler,
            compiler_service,
            compiler_service_monitor,
            compiler_pdb,
            runtime_statefulset,
            runtime_service,
            runtime_governing_service,
            runtime_service_monitor,
            runtime_pdb,
        })
    }

    pub(crate) async fn apply(&self, ctx: &Ctx, ns: &str, svc_name: &str) -> Result<()> {
        apply::configmap(ctx, ns, &self.configmap).await?;

        if let Some(art_pvc) = self.artifact_store_pvc.as_ref() {
            apply::pvc(ctx, ns, art_pvc).await?;
        }

        apply::pvc(ctx, ns, &self.compiler.cache_pvc).await?;
        apply::pvc(ctx, ns, &self.compiler.work_pvc).await?;
        apply::deployment(ctx, ns, &self.compiler.deployment).await?;
        apply::service(ctx, ns, &self.compiler_service).await?;
        apply::service_monitor(
            ctx,
            ns,
            &labels::compiler_service_name(svc_name),
            self.compiler_service_monitor.as_ref(),
        )
        .await?;
        apply::compiler_pdb(ctx, ns, svc_name, self.compiler_pdb.as_ref()).await?;

        // legacy runtime was a Deployment under the same name. apply the
        // governing headless Service first (StatefulSet `serviceName` must
        // resolve before pods schedule), GC the stale Deployment, then SSA
        // the StatefulSet. order matters - applying the StatefulSet before
        // the governing Service exists is valid but logs warnings, and GC
        // before apply prevents the old ReplicaSet from racing for endpoints.
        apply::service(ctx, ns, &self.runtime_governing_service).await?;
        apply::delete_legacy_runtime_deployment(ctx, ns, &labels::runtime_deployment_name(svc_name)).await?;
        apply::stateful_set(ctx, ns, &self.runtime_statefulset).await?;
        apply::service(ctx, ns, &self.runtime_service).await?;
        apply::service_monitor(
            ctx,
            ns,
            &labels::runtime_service_name(svc_name),
            self.runtime_service_monitor.as_ref(),
        )
        .await?;

        apply::runtime_pdb(ctx, ns, svc_name, self.runtime_pdb.as_ref()).await?;

        Ok(())
    }
}

fn build_artifact_store_pvc(svc_name: &str, ns: Option<&str>, owner_ref: OwnerReference) -> PersistentVolumeClaim {
    let access_modes = [ARTIFACT_STORE_PVC_ACCESS_MODE.to_string()];
    pvc::build(
        PvcSpec {
            name: &artifact_store_pvc_name(svc_name),
            namespace: ns,
            labels: labels::labels(svc_name, "artifact-store"),
            size: ARTIFACT_STORE_PVC_SIZE,
            storage_class: "",
            access_modes: &access_modes,
        },
        owner_ref,
    )
}

/// runtime is artifact-only by default; wfs / ogc-features promote it to also
/// query live postgres, which requires the same DSN secrets the compiler gets.
/// inspecting the composed `Config` (already serialised to JSON for the
/// ConfigMap) keeps the decision in one place without re-parsing typed config.
fn runtime_needs_live_db(config: &JsonValue) -> bool {
    let interfaces = match config.get("interfaces") {
        Some(v) => v,
        None => return false,
    };
    interface_enabled(interfaces, "wfs") || interface_enabled(interfaces, "ogc_features")
}

fn interface_enabled(interfaces: &JsonValue, key: &str) -> bool {
    interfaces
        .get(key)
        .and_then(|v| v.get("enabled"))
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
