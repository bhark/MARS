//! Per-MarsService mirror of cluster-owned runtime password Secrets.
//!
//! The cluster reconciler keeps each source's runtime password in a Secret
//! living in the operator's own namespace (cluster-scoped CR can only own
//! namespaced objects there). MarsService pods cannot read across namespaces,
//! so this module reads the upstream Secret and server-side-applies a child
//! Secret owned by the MarsService into the service's namespace. The compiler
//! and runtime children then project `MARS_RUNTIME_PASSWORD` env from the
//! mirror via `secretKeyRef`.
//!
//! The mirror is the only safe way to satisfy `MARS_RUNTIME_PASSWORD` envsubst
//! in DSN templates without forcing every operator to hand-author a
//! reflector / SealedSecret per cluster.

use std::collections::BTreeMap;

use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{Api, Patch, PatchParams};
use tracing::warn;

use crate::children::labels;
use crate::cluster_reconcile::plan::{CatalogBootstrapPlan, cluster_runtime_credentials_secret_name, plan_jobs};
use crate::controller::FIELD_MANAGER;
use crate::crd::cluster::{MarsServiceCluster, SecretKeyRef};
use crate::error::{OperatorError, Result};

/// One projected runtime credential after the mirror has been applied.
/// `source_id` identifies which catalog entry it backs; `secret_ref` points
/// at the per-service mirrored Secret.
#[derive(Debug, Clone)]
pub(crate) struct RuntimeCredential {
    pub(crate) source_id: String,
    pub(crate) secret_ref: SecretKeyRef,
}

/// Mirror cluster-owned runtime password Secrets into the MarsService's
/// namespace and return one binding per bootstrap-enabled source. Catalog
/// entries without a bootstrap block are skipped silently; entries whose
/// upstream Secret is missing yield a warning and are excluded from the
/// returned vec so the per-service reconcile does not crash on a half-set-up
/// cluster.
pub(crate) async fn ensure(
    client: &kube::Client,
    cluster: &MarsServiceCluster,
    operator_namespace: &str,
    service_namespace: &str,
    owner: OwnerReference,
) -> Result<Vec<RuntimeCredential>> {
    let plans = plan_jobs(cluster).unwrap_or_default();
    let cluster_name = cluster
        .metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("MarsServiceCluster.metadata.name".into()))?;

    let upstream: Api<Secret> = Api::namespaced(client.clone(), operator_namespace);
    let downstream: Api<Secret> = Api::namespaced(client.clone(), service_namespace);

    let mut out = Vec::new();
    for plan in plans {
        let upstream_ref = upstream_secret_ref(&plan, &cluster_name);
        let password = match read_password(&upstream, &upstream_ref).await? {
            Some(p) => p,
            None => {
                warn!(
                    cluster = %cluster_name,
                    source = %plan.source_id,
                    upstream_secret = %upstream_ref.name,
                    upstream_key = %upstream_ref.key,
                    upstream_namespace = %operator_namespace,
                    "runtime password Secret not yet present; skipping mirror (cluster reconcile pending)"
                );
                continue;
            }
        };
        let mirrored = apply_mirror(
            &downstream,
            service_namespace,
            &cluster_name,
            &plan.source_id,
            &password,
            owner.clone(),
        )
        .await?;
        out.push(RuntimeCredential {
            source_id: plan.source_id,
            secret_ref: mirrored,
        });
    }
    Ok(out)
}

/// Where the upstream Secret lives. Honours the BYO `runtimePasswordSecretRef`
/// override; otherwise falls back to the operator-managed name + standard key.
fn upstream_secret_ref(plan: &CatalogBootstrapPlan, cluster_name: &str) -> SecretKeyRef {
    if let Some(byo) = &plan.bootstrap.runtime_password_secret_ref {
        return byo.clone();
    }
    SecretKeyRef {
        name: cluster_runtime_credentials_secret_name(cluster_name, &plan.source_id),
        key: labels::RUNTIME_PASSWORD_KEY.to_string(),
    }
}

async fn read_password(api: &Api<Secret>, r: &SecretKeyRef) -> Result<Option<Vec<u8>>> {
    let Some(secret) = api.get_opt(&r.name).await? else {
        return Ok(None);
    };
    let data = secret.data.unwrap_or_default();
    Ok(data.get(&r.key).map(|bs| bs.0.clone()))
}

async fn apply_mirror(
    api: &Api<Secret>,
    namespace: &str,
    cluster_name: &str,
    source_id: &str,
    password: &[u8],
    owner: OwnerReference,
) -> Result<SecretKeyRef> {
    let name = service_runtime_credentials_secret_name(cluster_name, source_id);
    let mut data = BTreeMap::new();
    data.insert(labels::RUNTIME_PASSWORD_KEY.to_string(), ByteString(password.to_vec()));
    let mut labels_map = labels::labels(cluster_name, "runtime-credentials");
    labels_map.insert("mars.forn.dk/cluster".into(), cluster_name.into());
    labels_map.insert("mars.forn.dk/source".into(), source_id.into());

    let secret = Secret {
        metadata: ObjectMeta {
            name: Some(name.clone()),
            namespace: Some(namespace.into()),
            labels: Some(labels_map),
            owner_references: Some(vec![owner]),
            ..Default::default()
        },
        data: Some(data),
        type_: Some("Opaque".into()),
        ..Default::default()
    };
    api.patch(
        &name,
        &PatchParams::apply(FIELD_MANAGER).force(),
        &Patch::Apply(&secret),
    )
    .await?;
    Ok(SecretKeyRef {
        name,
        key: labels::RUNTIME_PASSWORD_KEY.to_string(),
    })
}

/// Per-MarsService mirror name. Distinct from the upstream cluster-scoped name
/// so namespaces can co-host MarsServices that point at different clusters
/// without colliding.
fn service_runtime_credentials_secret_name(cluster_name: &str, source_id: &str) -> String {
    format!("{cluster_name}-{source_id}-runtime-credentials")
}
