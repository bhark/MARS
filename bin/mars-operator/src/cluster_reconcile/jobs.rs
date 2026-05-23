//! Cluster-side Job + ConfigMap synthesis and apply. Both bootstrap (`mars
//! setup`) and teardown (`mars teardown`) Jobs flow through here; the
//! `JobKind` enum picks the container args + label component + name segment.

use std::collections::BTreeMap;

use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{ConfigMap, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{Api, Patch, PatchParams};
use serde_json::Value as JsonValue;
use tracing::{info, warn};

use super::plan::{
    CatalogBootstrapPlan, cluster_bootstrap_configmap_name, cluster_bootstrap_job_name, cluster_labels,
    cluster_teardown_job_name, plan_hash, teardown_plan_hash,
};
use super::secrets::{ensure_runtime_password_secret, resolve_admin_dsn};
use super::{ClusterCtx, SecretKeyRef};
use crate::children::labels;
use crate::crd::cluster::TeardownPolicy;
use crate::error::Result;

/// Which side of the bootstrap lifecycle a Job runs. Bootstrap creates
/// postgres-side state via `mars setup`; teardown drops it via `mars teardown`
/// honouring the per-source `TeardownPolicy`.
#[derive(Clone, Copy, Debug)]
pub(super) enum JobKind<'a> {
    Bootstrap,
    Teardown(&'a TeardownPolicy),
}

impl JobKind<'_> {
    fn component(&self) -> &'static str {
        match self {
            JobKind::Bootstrap => labels::COMPONENT_BOOTSTRAP,
            JobKind::Teardown(_) => labels::COMPONENT_TEARDOWN,
        }
    }

    fn container_args(&self) -> Vec<String> {
        match self {
            JobKind::Bootstrap => vec!["setup".into(), "--config".into(), "/etc/mars/mars.json".into()],
            JobKind::Teardown(policy) => {
                let mut args = vec!["teardown".into(), "--config".into(), "/etc/mars/mars.json".into()];
                if policy.slot {
                    args.push("--drop-slot".into());
                }
                if policy.publication {
                    args.push("--drop-publication".into());
                }
                if policy.role {
                    args.push("--drop-role".into());
                }
                args
            }
        }
    }
}

/// Outcome of `apply_one` for one source: what the cluster reconciler needs
/// to project status. `None` from `apply_one` means the catalog entry was
/// skipped (e.g. `bootstrap.enabled=false`).
pub(super) struct SourceApplyOutcome {
    pub(super) source_id: String,
    /// The runtime-password Secret the Job + downstream MarsService pods
    /// consume. Operator-managed name for managed sources, BYO ref for BYO.
    pub(super) runtime_secret_ref: SecretKeyRef,
    /// Current-plan-hash bootstrap Job name. Always present when this
    /// outcome is returned (apply_one is past the secret-resolve + Job-apply
    /// steps).
    pub(super) job_name: String,
}

/// Terminal-or-pending state of a teardown Job for one source. Drives
/// finalizer removal: only when every source reports `Succeeded` does the
/// cluster reconcile cleanup branch let go of the finalizer.
#[derive(Clone, Debug)]
pub(crate) struct TeardownOutcome {
    pub(crate) source_id: String,
    pub(crate) job_name: String,
    pub(crate) state: TeardownState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TeardownState {
    Pending,
    Succeeded,
    Failed,
}

pub(super) async fn apply_one(
    ctx: &ClusterCtx,
    cluster_name: &str,
    ns: &str,
    plan: &CatalogBootstrapPlan,
    owner: OwnerReference,
) -> Result<Option<SourceApplyOutcome>> {
    if !plan.bootstrap.enabled {
        info!(
            cluster = %cluster_name, source = %plan.source_id,
            "bootstrap.enabled=false; skipping Job creation"
        );
        return Ok(None);
    }

    // resolve admin DSN + runtime password (mirrors per-service flow). the
    // runtime password Secret lives in the operator namespace so cluster Jobs
    // can mount it; the cluster owns it for cascade GC.
    let secret_api: Api<Secret> = Api::namespaced(ctx.client.clone(), ns);
    let resolved_admin = resolve_admin_dsn(ctx, &secret_api, cluster_name, ns, plan, owner.clone()).await?;
    let runtime_password_ref =
        ensure_runtime_password_secret(ctx, cluster_name, &plan.source_id, ns, &plan.bootstrap, owner.clone()).await?;
    let runtime_rv = secret_api
        .get_opt(&runtime_password_ref.name)
        .await?
        .and_then(|s| s.metadata.resource_version.clone())
        .unwrap_or_default();

    // synthesise the mini-Config the Job mounts; ConfigMap name embeds the
    // source id so two catalog entries cannot collide.
    let synthetic_cfg = synthesise_config(plan)?;
    let cm = build_configmap(cluster_name, &plan.source_id, ns, &synthetic_cfg, owner.clone())?;
    let cm_api: Api<ConfigMap> = Api::namespaced(ctx.client.clone(), ns);
    cm_api
        .patch(
            cm.metadata.name.as_deref().unwrap_or(""),
            &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
            &Patch::Apply(&cm),
        )
        .await?;

    // build + apply the Job. Idempotent: existing Complete Jobs are left alone.
    let hash = plan_hash(
        plan,
        &resolved_admin.admin_dsn_ref,
        &resolved_admin.resolved_secret_resource_version,
        &runtime_password_ref,
        &runtime_rv,
    );
    let job_name = cluster_bootstrap_job_name(cluster_name, &plan.source_id, &hash);
    let job_api: Api<Job> = Api::namespaced(ctx.client.clone(), ns);

    if let Some(existing) = job_api.get_opt(&job_name).await? {
        let succeeded = existing.status.as_ref().and_then(|s| s.succeeded).unwrap_or(0);
        if succeeded >= 1 {
            info!(cluster = %cluster_name, source = %plan.source_id, job = %job_name, "bootstrap Job already Complete");
        }
        // either complete, still running, or in retry-backoff; let it be.
        return Ok(Some(SourceApplyOutcome {
            source_id: plan.source_id.clone(),
            runtime_secret_ref: runtime_password_ref,
            job_name,
        }));
    }

    let job = build_job(
        cluster_name,
        &plan.source_id,
        ns,
        &job_name,
        &cm.metadata.name.clone().unwrap_or_default(),
        &ctx.runtime_image,
        &resolved_admin.admin_dsn_ref,
        Some(&runtime_password_ref),
        owner,
        JobKind::Bootstrap,
    );
    job_api
        .patch(
            &job_name,
            &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
            &Patch::Apply(&job),
        )
        .await?;
    info!(cluster = %cluster_name, source = %plan.source_id, job = %job_name, "bootstrap Job created");
    Ok(Some(SourceApplyOutcome {
        source_id: plan.source_id.clone(),
        runtime_secret_ref: runtime_password_ref,
        job_name,
    }))
}

/// Apply (or observe) the teardown Job for one source. Skips sources whose
/// `bootstrap.enabled=false` - the operator never provisioned anything for
/// them, so there is nothing to tear down. Reuses the bootstrap ConfigMap
/// (still owned by the CR at this point) and re-resolves the admin DSN; does
/// not touch the runtime-password Secret.
pub(super) async fn apply_teardown_one(
    ctx: &ClusterCtx,
    cluster_name: &str,
    ns: &str,
    plan: &CatalogBootstrapPlan,
    owner: OwnerReference,
) -> Result<Option<TeardownOutcome>> {
    if !plan.bootstrap.enabled {
        return Ok(None);
    }

    let secret_api: Api<Secret> = Api::namespaced(ctx.client.clone(), ns);
    let resolved_admin = resolve_admin_dsn(ctx, &secret_api, cluster_name, ns, plan, owner.clone()).await?;

    // ensure the ConfigMap is in place. on a fresh delete it usually is, but
    // a hand-deleted CM (or a teardown after a partial GC) heals here.
    let synthetic_cfg = synthesise_config(plan)?;
    let cm = build_configmap(cluster_name, &plan.source_id, ns, &synthetic_cfg, owner.clone())?;
    let cm_api: Api<ConfigMap> = Api::namespaced(ctx.client.clone(), ns);
    cm_api
        .patch(
            cm.metadata.name.as_deref().unwrap_or(""),
            &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
            &Patch::Apply(&cm),
        )
        .await?;

    let hash = teardown_plan_hash(
        plan,
        &resolved_admin.admin_dsn_ref,
        &resolved_admin.resolved_secret_resource_version,
    );
    let job_name = cluster_teardown_job_name(cluster_name, &plan.source_id, &hash);
    let job_api: Api<Job> = Api::namespaced(ctx.client.clone(), ns);

    if let Some(existing) = job_api.get_opt(&job_name).await? {
        let state = job_state(&existing);
        if state == TeardownState::Succeeded {
            info!(cluster = %cluster_name, source = %plan.source_id, job = %job_name, "teardown Job already Complete");
        } else if state == TeardownState::Failed {
            warn!(cluster = %cluster_name, source = %plan.source_id, job = %job_name, "teardown Job terminally Failed");
        }
        return Ok(Some(TeardownOutcome {
            source_id: plan.source_id.clone(),
            job_name,
            state,
        }));
    }

    let job = build_job(
        cluster_name,
        &plan.source_id,
        ns,
        &job_name,
        &cm.metadata.name.clone().unwrap_or_default(),
        &ctx.runtime_image,
        &resolved_admin.admin_dsn_ref,
        None,
        owner,
        JobKind::Teardown(&plan.bootstrap.teardown_on_delete),
    );
    job_api
        .patch(
            &job_name,
            &PatchParams::apply(crate::controller::FIELD_MANAGER).force(),
            &Patch::Apply(&job),
        )
        .await?;
    info!(cluster = %cluster_name, source = %plan.source_id, job = %job_name, "teardown Job created");
    Ok(Some(TeardownOutcome {
        source_id: plan.source_id.clone(),
        job_name,
        state: TeardownState::Pending,
    }))
}

fn job_state(job: &Job) -> TeardownState {
    let Some(status) = job.status.as_ref() else {
        return TeardownState::Pending;
    };
    if status.succeeded.unwrap_or(0) >= 1 {
        return TeardownState::Succeeded;
    }
    // a terminal Failed condition wins over the failed-pod counter, which
    // may equal backoffLimit only momentarily before the controller writes
    // the Complete/Failed condition.
    if let Some(conds) = &status.conditions
        && conds
            .iter()
            .any(|c| c.type_ == "Failed" && c.status.eq_ignore_ascii_case("true"))
    {
        return TeardownState::Failed;
    }
    TeardownState::Pending
}

/// Build a one-source `mars_config::Config` payload as a JSON value so the
/// existing config canonicaliser / validator can verify it without bespoke
/// machinery. Bands carry a single throwaway entry; layers stay empty; the
/// service block is named after `<cluster>-<source>` so the Job's logs make
/// the origin obvious.
pub(crate) fn synthesise_config(plan: &CatalogBootstrapPlan) -> Result<JsonValue> {
    let source_value = serde_json::to_value(&plan.source)?;
    let cfg = serde_json::json!({
        "service": { "name": format!("{}-{}-bootstrap", plan.cluster_name, plan.source_id) },
        "scales": {
            "bands": [
                { "name": "bootstrap", "max_denom_exclusive": u32::MAX }
            ]
        },
        "interfaces": {},
        "sources": [source_value],
        "artifacts": plan.artifact_store,
    });
    // structural validation: keeps a malformed catalog from rolling a
    // crashlooping Job. mirrors the per-service validate flow.
    crate::config_json::validate(&cfg)?;
    Ok(cfg)
}

fn build_configmap(
    cluster_name: &str,
    source_id: &str,
    ns: &str,
    config: &JsonValue,
    owner: OwnerReference,
) -> Result<ConfigMap> {
    let json = crate::config_json::canonicalize_json(config)?;
    let mut data: BTreeMap<String, String> = BTreeMap::new();
    data.insert("mars.json".into(), json);
    Ok(ConfigMap {
        metadata: ObjectMeta {
            name: Some(cluster_bootstrap_configmap_name(cluster_name, source_id)),
            namespace: Some(ns.into()),
            labels: Some(cluster_labels(cluster_name, source_id, "config")),
            owner_references: Some(vec![owner]),
            ..Default::default()
        },
        data: Some(data),
        ..Default::default()
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_job(
    cluster_name: &str,
    source_id: &str,
    ns: &str,
    job_name: &str,
    config_map_name: &str,
    image: &str,
    admin_dsn_ref: &SecretKeyRef,
    runtime_password_ref: Option<&SecretKeyRef>,
    owner: OwnerReference,
    kind: JobKind<'_>,
) -> Job {
    use k8s_openapi::api::batch::v1::JobSpec;
    use k8s_openapi::api::core::v1::{
        ConfigMapVolumeSource, Container, EnvVar, EnvVarSource, PodSpec, PodTemplateSpec, SecretKeySelector, Volume,
        VolumeMount,
    };

    let labels_map = cluster_labels(cluster_name, source_id, kind.component());

    let mut env = vec![EnvVar {
        name: "MARS_ADMIN_DSN".into(),
        value_from: Some(EnvVarSource {
            secret_key_ref: Some(SecretKeySelector {
                name: admin_dsn_ref.name.clone(),
                key: admin_dsn_ref.key.clone(),
                optional: Some(false),
            }),
            ..Default::default()
        }),
        ..Default::default()
    }];
    if let Some(rp) = runtime_password_ref {
        env.push(EnvVar {
            name: "MARS_RUNTIME_PASSWORD".into(),
            value_from: Some(EnvVarSource {
                secret_key_ref: Some(SecretKeySelector {
                    name: rp.name.clone(),
                    key: rp.key.clone(),
                    optional: Some(false),
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    let container = Container {
        name: kind.component().into(),
        image: Some(image.into()),
        args: Some(kind.container_args()),
        env: Some(env),
        volume_mounts: Some(vec![VolumeMount {
            name: "config".into(),
            mount_path: "/etc/mars/mars.json".into(),
            sub_path: Some("mars.json".into()),
            read_only: Some(true),
            ..Default::default()
        }]),
        security_context: Some(crate::children::pod::container_security_context()),
        ..Default::default()
    };

    Job {
        metadata: ObjectMeta {
            name: Some(job_name.into()),
            namespace: Some(ns.into()),
            labels: Some(labels_map.clone()),
            owner_references: Some(vec![owner]),
            ..Default::default()
        },
        spec: Some(JobSpec {
            backoff_limit: Some(3),
            ttl_seconds_after_finished: Some(86_400),
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels_map),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    restart_policy: Some("Never".into()),
                    security_context: Some(crate::children::pod::pod_security_context()),
                    containers: vec![container],
                    volumes: Some(vec![Volume {
                        name: "config".into(),
                        config_map: Some(ConfigMapVolumeSource {
                            name: config_map_name.into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        status: None,
    }
}
