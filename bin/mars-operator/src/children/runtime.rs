//! Runtime StatefulSet. Uses `volumeClaimTemplates` for the per-pod local
//! cache so the SSD cache (`/cache`) survives pod restart on the same node.
//! Pairs with a headless governing Service (`runtime_governing_service_name`)
//! providing per-pod DNS identity; client traffic still flows through the
//! regular ClusterIP runtime Service.

use std::collections::BTreeMap;

use k8s_openapi::api::apps::v1::{
    StatefulSet, StatefulSetPersistentVolumeClaimRetentionPolicy, StatefulSetSpec, StatefulSetUpdateStrategy,
};
use k8s_openapi::api::core::v1::{
    ConfigMapVolumeSource, Container, ContainerPort, HTTPGetAction, Lifecycle, LifecycleHandler, PersistentVolumeClaim,
    PersistentVolumeClaimSpec, PersistentVolumeClaimVolumeSource, PodSpec, PodTemplateSpec, Probe, SleepAction, Volume,
    VolumeMount, VolumeResourceRequirements,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

use crate::children::labels::{
    self, COMPONENT_RUNTIME, CONFIG_CHECKSUM_ANNOTATION, artifact_store_pvc_name, config_map_name,
    runtime_deployment_name, runtime_governing_service_name,
};
use crate::children::pod::{
    container_security_context, env_vars, extra_volume_mounts, extra_volumes, merge_env_from, optional_affinity,
    optional_btree_map, optional_tolerations, pod_security_context, resource_requirements, runtime_password_env_vars,
    tmp_volume,
};
use crate::children::runtime_credentials::RuntimeCredential;
use crate::crd::spec::MarsService;
use crate::error::Result;

/// Cache volume name. Stable across reconciles - changing it would orphan
/// the in-cluster PVCs created by previous reconciles.
const CACHE_VOLUME: &str = "cache";

pub(crate) fn build(
    cr: &MarsService,
    config_checksum: &str,
    fs_store: bool,
    needs_live_db: bool,
    image: &str,
    runtime_credentials: &[RuntimeCredential],
    owner_ref: OwnerReference,
) -> Result<StatefulSet> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();
    let labels_map = labels::labels(&svc, COMPONENT_RUNTIME);

    let mut volumes = vec![Volume {
        name: "config".into(),
        config_map: Some(ConfigMapVolumeSource {
            name: config_map_name(&svc),
            ..Default::default()
        }),
        ..Default::default()
    }];

    let mut mounts = vec![
        VolumeMount {
            name: "config".into(),
            mount_path: "/etc/mars/mars.json".into(),
            sub_path: Some("mars.json".into()),
            read_only: Some(true),
            ..Default::default()
        },
        VolumeMount {
            name: CACHE_VOLUME.into(),
            mount_path: "/cache".into(),
            ..Default::default()
        },
    ];

    // /tmp emptyDir paired with `readOnlyRootFilesystem: true` on the container.
    let (tmp_vol, tmp_mount) = tmp_volume();
    volumes.push(tmp_vol);
    mounts.push(tmp_mount);

    if fs_store {
        volumes.push(Volume {
            name: "artifact-store".into(),
            persistent_volume_claim: Some(PersistentVolumeClaimVolumeSource {
                claim_name: artifact_store_pvc_name(&svc),
                read_only: Some(true),
            }),
            ..Default::default()
        });
        mounts.push(VolumeMount {
            name: "artifact-store".into(),
            mount_path: "/var/lib/mars/store".into(),
            read_only: Some(true),
            ..Default::default()
        });
    }

    // user-supplied entries appended after the managed ones so reserved
    // names (`config`, `cache`, `tmp`, `artifact-store`) stay deterministic.
    volumes.extend(extra_volumes(&cr.spec.runtime.extra_volumes)?);
    mounts.extend(extra_volume_mounts(&cr.spec.runtime.extra_volume_mounts)?);

    // startup gates cold-fetch (first manifest pull + cache warm). once it
    // succeeds, readiness uses tight thresholds so a wedged pod is yanked
    // from Service endpoints quickly.
    let probe_startup = Probe {
        http_get: Some(HTTPGetAction {
            path: Some("/readyz".into()),
            port: IntOrString::String("http".into()),
            ..Default::default()
        }),
        period_seconds: Some(cr.spec.runtime.startup_probe.period_seconds),
        failure_threshold: Some(cr.spec.runtime.startup_probe.failure_threshold),
        ..Default::default()
    };
    let probe_readiness = Probe {
        http_get: Some(HTTPGetAction {
            path: Some("/readyz".into()),
            port: IntOrString::String("http".into()),
            ..Default::default()
        }),
        period_seconds: Some(5),
        failure_threshold: Some(3),
        ..Default::default()
    };
    let probe_liveness = Probe {
        http_get: Some(HTTPGetAction {
            path: Some("/healthz".into()),
            port: IntOrString::String("http".into()),
            ..Default::default()
        }),
        period_seconds: Some(10),
        failure_threshold: Some(6),
        ..Default::default()
    };

    // preStop sleeps before SIGTERM so kube-proxy / ingress controllers
    // have time to drop the pod from Service endpoints. native SleepAction
    // is required because the runtime image is distroless (no /bin/sh).
    // requires kube 1.30+ for the PodLifecycleSleepAction feature gate.
    let pre_stop_sleep = cr.spec.runtime.lifecycle.pre_stop_sleep_seconds;
    let lifecycle = (pre_stop_sleep > 0).then(|| Lifecycle {
        pre_stop: Some(LifecycleHandler {
            sleep: Some(SleepAction {
                seconds: pre_stop_sleep,
            }),
            ..Default::default()
        }),
        ..Default::default()
    });

    let container = Container {
        name: "runtime".into(),
        image: Some(image.to_string()),
        args: Some(vec![
            "--mode".into(),
            "runtime".into(),
            "--config".into(),
            "/etc/mars/mars.json".into(),
        ]),
        env: Some(merge_env(needs_live_db, runtime_credentials, &cr.spec.runtime.env)),
        env_from: Some(merge_env_from(
            cr.spec.artifact_store_credentials_ref.as_ref(),
            &cr.spec.runtime.env_from,
        )),
        ports: Some(vec![ContainerPort {
            name: Some("http".into()),
            container_port: cr.spec.runtime.service.port,
            protocol: Some("TCP".into()),
            ..Default::default()
        }]),
        startup_probe: Some(probe_startup),
        readiness_probe: Some(probe_readiness),
        liveness_probe: Some(probe_liveness),
        lifecycle,
        resources: cr.spec.runtime.resources.as_ref().map(resource_requirements),
        security_context: Some(container_security_context()),
        volume_mounts: Some(mounts),
        ..Default::default()
    };

    let mut annotations = BTreeMap::new();
    annotations.insert(CONFIG_CHECKSUM_ANNOTATION.into(), config_checksum.to_string());

    let cache_pvc_template = PersistentVolumeClaim {
        metadata: ObjectMeta {
            name: Some(CACHE_VOLUME.into()),
            labels: Some(labels_map.clone()),
            ..Default::default()
        },
        spec: Some(PersistentVolumeClaimSpec {
            access_modes: Some(vec!["ReadWriteOnce".into()]),
            storage_class_name: if cr.spec.runtime.cache.storage_class.is_empty() {
                None
            } else {
                Some(cr.spec.runtime.cache.storage_class.clone())
            },
            resources: Some(VolumeResourceRequirements {
                requests: Some({
                    let mut m: BTreeMap<String, Quantity> = BTreeMap::new();
                    m.insert("storage".into(), Quantity(cr.spec.runtime.cache.size_limit.clone()));
                    m
                }),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };

    let statefulset = StatefulSet {
        metadata: ObjectMeta {
            name: Some(runtime_deployment_name(&svc)),
            namespace: ns,
            labels: Some(labels_map.clone()),
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec: Some(StatefulSetSpec {
            replicas: Some(cr.spec.runtime.replicas),
            service_name: Some(runtime_governing_service_name(&svc)),
            selector: LabelSelector {
                match_labels: Some(labels::selector(&svc, COMPONENT_RUNTIME)),
                ..Default::default()
            },
            update_strategy: Some(StatefulSetUpdateStrategy {
                type_: Some("RollingUpdate".into()),
                ..Default::default()
            }),
            // Retain on scale-down keeps the cache PVC around so a subsequent
            // scale-up reuses the warm cache. Retain on delete leaves PVCs
            // for explicit cleanup; the operator's own owner-reference on the
            // StatefulSet itself still cascades on MarsService delete since
            // the StatefulSet (not the PVCs) holds the owner ref.
            persistent_volume_claim_retention_policy: Some(StatefulSetPersistentVolumeClaimRetentionPolicy {
                when_deleted: Some("Retain".into()),
                when_scaled: Some("Retain".into()),
            }),
            volume_claim_templates: Some(vec![cache_pvc_template]),
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels_map),
                    annotations: Some(annotations),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    security_context: Some(pod_security_context()),
                    containers: vec![container],
                    volumes: Some(volumes),
                    node_selector: optional_btree_map(&cr.spec.runtime.node_selector),
                    tolerations: optional_tolerations(&cr.spec.runtime.tolerations),
                    affinity: optional_affinity(cr.spec.runtime.affinity.as_ref())?,
                    termination_grace_period_seconds: Some(cr.spec.runtime.lifecycle.termination_grace_period_seconds),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    };

    Ok(statefulset)
}

/// runtime gets DSN secrets only when it serves live-PG endpoints (wfs / ogc
/// features). otherwise runtime is artifact-only and never touches a source
/// password, so we elide the projection entirely. compiler always needs them.
/// user-supplied env appended last so it wins on name collision per
/// kubernetes' last-entry semantics.
fn merge_env(
    needs_live_db: bool,
    runtime_credentials: &[RuntimeCredential],
    user: &[crate::crd::k8s::EnvVarSpec],
) -> Vec<k8s_openapi::api::core::v1::EnvVar> {
    let mut out = if needs_live_db {
        runtime_password_env_vars(runtime_credentials)
    } else {
        Vec::new()
    };
    out.extend(env_vars(user));
    out
}

#[cfg(test)]
mod tests;
