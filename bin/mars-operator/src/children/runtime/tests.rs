#![allow(clippy::unwrap_used)]

use super::*;
use crate::children::test_support;

#[test]
fn build_sets_replicas_and_selector() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc123",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let spec = sts.spec.unwrap();
    assert_eq!(spec.replicas, Some(2));
    let match_labels = spec.selector.match_labels.unwrap();
    assert_eq!(
        match_labels.get("app.kubernetes.io/component").map(String::as_str),
        Some(COMPONENT_RUNTIME)
    );
    assert_eq!(
        match_labels.get("app.kubernetes.io/instance").map(String::as_str),
        Some("demo")
    );
    assert_eq!(sts.metadata.name.as_deref(), Some("demo-runtime"));
    assert_eq!(sts.metadata.namespace.as_deref(), Some("svc-ns"));
}

#[test]
fn build_targets_headless_governing_service() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc123",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let spec = sts.spec.unwrap();
    assert_eq!(spec.service_name.as_deref(), Some("demo-runtime-headless"));
}

#[test]
fn build_emits_cache_volume_claim_template() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.cache.size_limit = "20Gi".into();
    cr.spec.runtime.cache.storage_class = "ssd".into();
    let sts = build(
        &cr,
        "abc123",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let spec = sts.spec.unwrap();
    let templates = spec.volume_claim_templates.as_ref().unwrap();
    assert_eq!(templates.len(), 1);
    let cache = &templates[0];
    assert_eq!(cache.metadata.name.as_deref(), Some("cache"));
    let pvc_spec = cache.spec.as_ref().unwrap();
    assert_eq!(
        pvc_spec.access_modes.as_ref().unwrap().as_slice(),
        &["ReadWriteOnce".to_string()]
    );
    assert_eq!(pvc_spec.storage_class_name.as_deref(), Some("ssd"));
    let req = pvc_spec
        .resources
        .as_ref()
        .unwrap()
        .requests
        .as_ref()
        .unwrap()
        .get("storage")
        .unwrap();
    assert_eq!(req.0, "20Gi");
}

#[test]
fn build_pvc_retention_policy_retains_on_scale_and_delete() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc123",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let policy = sts.spec.unwrap().persistent_volume_claim_retention_policy.unwrap();
    assert_eq!(policy.when_deleted.as_deref(), Some("Retain"));
    assert_eq!(policy.when_scaled.as_deref(), Some("Retain"));
}

#[test]
fn build_propagates_config_checksum_to_pod_template_annotation() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let template = &sts.spec.as_ref().unwrap().template;
    let annotations = template.metadata.as_ref().unwrap().annotations.as_ref().unwrap();
    assert_eq!(
        annotations.get(CONFIG_CHECKSUM_ANNOTATION).map(String::as_str),
        Some("deadbeef")
    );
}

#[test]
fn build_appends_extra_volumes_and_mounts_after_managed_entries() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.extra_volumes.push(serde_json::json!({
        "name": "fonts",
        "configMap": { "name": "custom-fonts" }
    }));
    cr.spec.runtime.extra_volume_mounts.push(serde_json::json!({
        "name": "fonts",
        "mountPath": "/var/lib/mars/fonts",
        "readOnly": true
    }));
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec_statefulset(&sts);
    // managed pod volumes: config, tmp (cache lives in volumeClaimTemplates).
    let volumes = pod.volumes.as_ref().unwrap();
    assert_eq!(volumes.len(), 3);
    assert_eq!(volumes[0].name, "config");
    assert_eq!(volumes[1].name, "tmp");
    assert_eq!(volumes[2].name, "fonts");
    assert_eq!(volumes[2].config_map.as_ref().unwrap().name, "custom-fonts");

    let mounts = pod.containers[0].volume_mounts.as_ref().unwrap();
    assert_eq!(mounts.len(), 4);
    assert_eq!(mounts[0].name, "config");
    assert_eq!(mounts[1].name, "cache");
    assert_eq!(mounts[2].name, "tmp");
    assert_eq!(mounts[3].name, "fonts");
    assert_eq!(mounts[3].mount_path, "/var/lib/mars/fonts");
    assert_eq!(mounts[3].read_only, Some(true));
}

#[test]
fn build_projects_runtime_password_env_for_single_source() {
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![test_support::runtime_credential(
        "pg",
        "demo-cluster-pg-runtime-credentials",
    )];
    let sts = build(
        &cr,
        "abc",
        false,
        true,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let env = test_support::pod_spec_statefulset(&sts).containers[0]
        .env
        .as_ref()
        .unwrap();
    let names: Vec<&str> = env.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD"), "got {names:?}");
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD_PG"), "got {names:?}");
    let entry = env.iter().find(|e| e.name == "MARS_RUNTIME_PASSWORD").unwrap();
    let secret_ref = entry.value_from.as_ref().unwrap().secret_key_ref.as_ref().unwrap();
    assert_eq!(secret_ref.name, "demo-cluster-pg-runtime-credentials");
    assert_eq!(secret_ref.key, "password");
}

#[test]
fn build_projects_only_suffixed_env_for_multiple_sources() {
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![
        test_support::runtime_credential("pg-main", "demo-cluster-pg-main-runtime-credentials"),
        test_support::runtime_credential("pg-warm", "demo-cluster-pg-warm-runtime-credentials"),
    ];
    let sts = build(
        &cr,
        "abc",
        false,
        true,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let env = test_support::pod_spec_statefulset(&sts).containers[0]
        .env
        .as_ref()
        .unwrap();
    let names: Vec<&str> = env.iter().map(|e| e.name.as_str()).collect();
    assert!(
        !names.contains(&"MARS_RUNTIME_PASSWORD"),
        "ambiguous unsuffixed env must be omitted: {names:?}"
    );
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD_PG_MAIN"), "got {names:?}");
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD_PG_WARM"), "got {names:?}");
}

#[test]
fn build_projects_artifact_store_credentials_envfrom_when_set() {
    use crate::crd::k8s::LocalObjectReferenceSpec;
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.artifact_store_credentials_ref = Some(LocalObjectReferenceSpec {
        name: "demo-writer".into(),
        optional: None,
    });
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let env_from = test_support::pod_spec_statefulset(&sts).containers[0]
        .env_from
        .as_ref()
        .unwrap();
    assert_eq!(env_from.len(), 1);
    let secret_ref = env_from[0].secret_ref.as_ref().unwrap();
    assert_eq!(secret_ref.name, "demo-writer");
    assert!(env_from[0].config_map_ref.is_none());
}

#[test]
fn build_omits_artifact_store_credentials_envfrom_when_unset() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let env_from = test_support::pod_spec_statefulset(&sts).containers[0]
        .env_from
        .as_ref()
        .unwrap();
    assert!(env_from.is_empty());
}

#[test]
fn build_artifact_store_credentials_envfrom_precedes_user_envfrom() {
    use crate::crd::k8s::{EnvFromSourceSpec, LocalObjectReferenceSpec};
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.artifact_store_credentials_ref = Some(LocalObjectReferenceSpec {
        name: "demo-writer".into(),
        optional: None,
    });
    cr.spec.runtime.env_from.push(EnvFromSourceSpec {
        prefix: Some("USER_".into()),
        secret_ref: Some(LocalObjectReferenceSpec {
            name: "user-extras".into(),
            optional: None,
        }),
        config_map_ref: None,
    });
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let env_from = test_support::pod_spec_statefulset(&sts).containers[0]
        .env_from
        .as_ref()
        .unwrap();
    assert_eq!(env_from.len(), 2);
    assert_eq!(env_from[0].secret_ref.as_ref().unwrap().name, "demo-writer");
    assert_eq!(env_from[1].secret_ref.as_ref().unwrap().name, "user-extras");
    assert_eq!(env_from[1].prefix.as_deref(), Some("USER_"));
}

#[test]
fn build_propagates_scheduling_fields_into_pod_spec() {
    use crate::crd::k8s::TolerationSpec;
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.node_selector.insert("zone".into(), "eu-west-1a".into());
    cr.spec.runtime.tolerations.push(TolerationSpec {
        key: Some("dedicated".into()),
        operator: Some("Equal".into()),
        value: Some("runtime".into()),
        effect: Some("NoSchedule".into()),
        toleration_seconds: None,
    });
    cr.spec.runtime.affinity = Some(serde_json::json!({
        "podAntiAffinity": {
            "preferredDuringSchedulingIgnoredDuringExecution": [{
                "weight": 100,
                "podAffinityTerm": {
                    "labelSelector": {
                        "matchLabels": { "app.kubernetes.io/component": "runtime" }
                    },
                    "topologyKey": "kubernetes.io/hostname"
                }
            }]
        }
    }));
    let sts = build(
        &cr,
        "deadbeef",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec_statefulset(&sts);
    assert_eq!(
        pod.node_selector.as_ref().unwrap().get("zone").map(String::as_str),
        Some("eu-west-1a")
    );
    assert_eq!(pod.tolerations.as_ref().unwrap()[0].key.as_deref(), Some("dedicated"));
    let pref = pod
        .affinity
        .as_ref()
        .unwrap()
        .pod_anti_affinity
        .as_ref()
        .unwrap()
        .preferred_during_scheduling_ignored_during_execution
        .as_ref()
        .unwrap();
    assert_eq!(pref.len(), 1);
    assert_eq!(pref[0].weight, 100);
}

#[test]
fn build_omits_dsn_env_when_runtime_is_artifact_only() {
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![test_support::runtime_credential(
        "pg",
        "demo-cluster-pg-runtime-credentials",
    )];
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let env = test_support::pod_spec_statefulset(&sts).containers[0]
        .env
        .as_ref()
        .unwrap();
    let names: Vec<&str> = env.iter().map(|e| e.name.as_str()).collect();
    assert!(
        !names.contains(&"MARS_RUNTIME_PASSWORD"),
        "runtime without wfs/ogc_features must not project DSN env: {names:?}"
    );
    assert!(
        !names.contains(&"MARS_RUNTIME_PASSWORD_PG"),
        "runtime without wfs/ogc_features must not project DSN env: {names:?}"
    );
}

#[test]
fn build_projects_dsn_env_when_live_db_needed() {
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![test_support::runtime_credential(
        "pg",
        "demo-cluster-pg-runtime-credentials",
    )];
    let sts = build(
        &cr,
        "abc",
        false,
        true,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let env = test_support::pod_spec_statefulset(&sts).containers[0]
        .env
        .as_ref()
        .unwrap();
    let names: Vec<&str> = env.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD"), "got {names:?}");
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD_PG"), "got {names:?}");
    let entry = env.iter().find(|e| e.name == "MARS_RUNTIME_PASSWORD").unwrap();
    let secret_ref = entry.value_from.as_ref().unwrap().secret_key_ref.as_ref().unwrap();
    assert_eq!(secret_ref.name, "demo-cluster-pg-runtime-credentials");
    assert_eq!(secret_ref.key, "password");
}

#[test]
fn build_sets_read_only_root_fs_and_mounts_tmp_emptydir() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec_statefulset(&sts);
    let container = &pod.containers[0];
    let sc = container.security_context.as_ref().unwrap();
    assert_eq!(sc.read_only_root_filesystem, Some(true));
    let tmp = pod.volumes.as_ref().unwrap().iter().find(|v| v.name == "tmp").unwrap();
    assert!(tmp.empty_dir.is_some());
    let mount = container
        .volume_mounts
        .as_ref()
        .unwrap()
        .iter()
        .find(|m| m.name == "tmp")
        .unwrap();
    assert_eq!(mount.mount_path, "/tmp");
}

#[test]
fn build_emits_startup_probe_with_default_budget() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec_statefulset(&sts).containers[0];
    let probe = container.startup_probe.as_ref().unwrap();
    let http_get = probe.http_get.as_ref().unwrap();
    assert_eq!(http_get.path.as_deref(), Some("/readyz"));
    assert_eq!(probe.period_seconds, Some(5));
    assert_eq!(probe.failure_threshold, Some(60));
}

#[test]
fn build_readiness_probe_uses_tight_failure_threshold() {
    // startup absorbs cold-fetch so readiness must page quickly when a
    // running pod stops being ready.
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec_statefulset(&sts).containers[0];
    let probe = container.readiness_probe.as_ref().unwrap();
    assert_eq!(probe.period_seconds, Some(5));
    assert_eq!(probe.failure_threshold, Some(3));
}

#[test]
fn build_emits_prestop_sleep_and_termination_grace() {
    let cr = test_support::cr("demo", "svc-ns");
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec_statefulset(&sts);
    assert_eq!(pod.termination_grace_period_seconds, Some(60));
    let lifecycle = pod.containers[0].lifecycle.as_ref().unwrap();
    let pre_stop = lifecycle.pre_stop.as_ref().unwrap();
    let sleep = pre_stop.sleep.as_ref().unwrap();
    assert_eq!(sleep.seconds, 10);
    assert!(pre_stop.exec.is_none());
}

#[test]
fn build_omits_lifecycle_when_pre_stop_sleep_zero() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.lifecycle.pre_stop_sleep_seconds = 0;
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec_statefulset(&sts).containers[0];
    assert!(container.lifecycle.is_none());
}

#[test]
fn build_honours_overridden_startup_and_lifecycle_knobs() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.startup_probe.period_seconds = 2;
    cr.spec.runtime.startup_probe.failure_threshold = 150;
    cr.spec.runtime.lifecycle.pre_stop_sleep_seconds = 25;
    cr.spec.runtime.lifecycle.termination_grace_period_seconds = 120;
    let sts = build(
        &cr,
        "abc",
        false,
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec_statefulset(&sts);
    let container = &pod.containers[0];
    let probe = container.startup_probe.as_ref().unwrap();
    assert_eq!(probe.period_seconds, Some(2));
    assert_eq!(probe.failure_threshold, Some(150));
    assert_eq!(pod.termination_grace_period_seconds, Some(120));
    let sleep = container
        .lifecycle
        .as_ref()
        .unwrap()
        .pre_stop
        .as_ref()
        .unwrap()
        .sleep
        .as_ref()
        .unwrap();
    assert_eq!(sleep.seconds, 25);
}

#[test]
fn build_dsn_env_matches_compiler_when_both_serve_live_db() {
    use crate::children::compiler;
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![
        test_support::runtime_credential("pg-main", "demo-cluster-pg-main-runtime-credentials"),
        test_support::runtime_credential("pg-warm", "demo-cluster-pg-warm-runtime-credentials"),
    ];
    let runtime_sts = build(
        &cr,
        "abc",
        false,
        true,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let compiler_kids = compiler::build(
        &cr,
        "abc",
        false,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let runtime_env = test_support::pod_spec_statefulset(&runtime_sts).containers[0]
        .env
        .as_ref()
        .unwrap();
    let compiler_env = test_support::pod_spec(&compiler_kids.deployment).containers[0]
        .env
        .as_ref()
        .unwrap();
    let dsn_names = |env: &[k8s_openapi::api::core::v1::EnvVar]| -> Vec<String> {
        env.iter()
            .filter(|e| e.name.starts_with("MARS_RUNTIME_PASSWORD"))
            .map(|e| e.name.clone())
            .collect()
    };
    assert_eq!(dsn_names(runtime_env), dsn_names(compiler_env));
}
