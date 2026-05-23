#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;
use crate::children::test_support;

#[test]
fn build_projects_runtime_password_env_for_single_source() {
    let cr = test_support::cr("demo", "svc-ns");
    let creds = vec![test_support::runtime_credential(
        "pg",
        "demo-cluster-pg-runtime-credentials",
    )];
    let kids = build(
        &cr,
        "abc",
        false,
        test_support::TEST_IMAGE,
        &creds,
        test_support::owner_ref(),
    )
    .unwrap();
    let env = test_support::pod_spec(&kids.deployment).containers[0]
        .env
        .as_ref()
        .unwrap();
    let names: Vec<&str> = env.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD"), "got {names:?}");
    assert!(names.contains(&"MARS_RUNTIME_PASSWORD_PG"), "got {names:?}");
    let entry = env.iter().find(|e| e.name == "MARS_RUNTIME_PASSWORD").unwrap();
    let secret_ref = entry.value_from.as_ref().unwrap().secret_key_ref.as_ref().unwrap();
    assert_eq!(secret_ref.name, "demo-cluster-pg-runtime-credentials");
}

#[test]
fn build_yields_three_children_named_per_instance() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    assert_eq!(kids.deployment.metadata.name.as_deref(), Some("demo-compiler"));
    assert_eq!(kids.cache_pvc.metadata.name.as_deref(), Some("demo-compiler-cache"));
    assert_eq!(kids.work_pvc.metadata.name.as_deref(), Some("demo-compiler-work"));
    for ns in [
        kids.deployment.metadata.namespace.as_deref(),
        kids.cache_pvc.metadata.namespace.as_deref(),
        kids.work_pvc.metadata.namespace.as_deref(),
    ] {
        assert_eq!(ns, Some("svc-ns"));
    }
}

#[test]
fn build_propagates_config_checksum_to_pod_template_annotation() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "abc123",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let template = &kids.deployment.spec.as_ref().unwrap().template;
    let annotations = template.metadata.as_ref().unwrap().annotations.as_ref().unwrap();
    assert_eq!(
        annotations.get(CONFIG_CHECKSUM_ANNOTATION).map(String::as_str),
        Some("abc123")
    );
}

#[test]
fn build_missing_metadata_name_errors() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.metadata.name = None;
    match build(
        &cr,
        "abc123",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    ) {
        Err(crate::error::OperatorError::MissingField(f)) => assert_eq!(f, "metadata.name"),
        Err(other) => panic!("expected MissingField, got {other:?}"),
        Ok(_) => panic!("expected error, got Ok"),
    }
}

#[test]
fn build_without_images_config_map_omits_images_volume() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec(&kids.deployment);
    assert!(pod.volumes.as_ref().unwrap().iter().all(|v| v.name != "images"));
    let mounts = pod.containers[0].volume_mounts.as_ref().unwrap();
    assert!(mounts.iter().all(|m| m.name != "images"));
}

#[test]
fn build_with_images_config_map_mounts_read_only() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.images_config_map = Some("mars-images".into());
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec(&kids.deployment);
    let vol = pod
        .volumes
        .as_ref()
        .unwrap()
        .iter()
        .find(|v| v.name == "images")
        .unwrap();
    let cm = vol.config_map.as_ref().unwrap();
    assert_eq!(cm.name, "mars-images");
    let mount = pod.containers[0]
        .volume_mounts
        .as_ref()
        .unwrap()
        .iter()
        .find(|m| m.name == "images")
        .unwrap();
    assert_eq!(mount.mount_path, "/var/lib/mars/images");
    assert_eq!(mount.read_only, Some(true));
}

#[test]
fn build_omits_scheduling_fields_when_unset() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec(&kids.deployment);
    assert!(pod.node_selector.is_none());
    assert!(pod.tolerations.is_none());
    assert!(pod.affinity.is_none());
}

#[test]
fn build_propagates_node_selector_tolerations_and_affinity() {
    use crate::crd::k8s::TolerationSpec;
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.node_selector.insert("disktype".into(), "ssd".into());
    cr.spec.compiler.tolerations.push(TolerationSpec {
        key: Some("dedicated".into()),
        operator: Some("Equal".into()),
        value: Some("compiler".into()),
        effect: Some("NoSchedule".into()),
        toleration_seconds: None,
    });
    cr.spec.compiler.affinity = Some(serde_json::json!({
        "nodeAffinity": {
            "requiredDuringSchedulingIgnoredDuringExecution": {
                "nodeSelectorTerms": [{
                    "matchExpressions": [{
                        "key": "kubernetes.io/arch",
                        "operator": "In",
                        "values": ["amd64"],
                    }],
                }],
            },
        },
    }));
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec(&kids.deployment);
    let ns = pod.node_selector.as_ref().unwrap();
    assert_eq!(ns.get("disktype").map(String::as_str), Some("ssd"));
    let tol = pod.tolerations.as_ref().unwrap();
    assert_eq!(tol.len(), 1);
    assert_eq!(tol[0].key.as_deref(), Some("dedicated"));
    assert_eq!(tol[0].effect.as_deref(), Some("NoSchedule"));
    let aff = pod.affinity.as_ref().unwrap();
    let terms = aff
        .node_affinity
        .as_ref()
        .unwrap()
        .required_during_scheduling_ignored_during_execution
        .as_ref()
        .unwrap();
    assert_eq!(terms.node_selector_terms.len(), 1);
}

#[test]
fn build_projects_artifact_store_credentials_envfrom_when_set() {
    use crate::crd::k8s::LocalObjectReferenceSpec;
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.artifact_store_credentials_ref = Some(LocalObjectReferenceSpec {
        name: "demo-writer".into(),
        optional: None,
    });
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let env_from = test_support::pod_spec(&kids.deployment).containers[0]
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
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let env_from = test_support::pod_spec(&kids.deployment).containers[0]
        .env_from
        .as_ref()
        .unwrap();
    assert!(env_from.is_empty());
}

#[test]
fn build_exposes_metrics_container_port_and_healthz_probe() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec(&kids.deployment).containers[0];
    let ports = container.ports.as_ref().unwrap();
    assert_eq!(ports.len(), 1);
    assert_eq!(ports[0].name.as_deref(), Some("metrics"));
    assert_eq!(ports[0].container_port, 9090);
    let probe = container.liveness_probe.as_ref().unwrap();
    let http_get = probe.http_get.as_ref().unwrap();
    assert_eq!(http_get.path.as_deref(), Some("/healthz"));
    let port_name = match &http_get.port {
        k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::String(s) => s.as_str(),
        _ => panic!("expected named port"),
    };
    assert_eq!(port_name, "metrics");
    assert_eq!(probe.period_seconds, Some(10));
    assert_eq!(probe.failure_threshold, Some(6));
}

#[test]
fn build_sets_read_only_root_fs_and_mounts_tmp_emptydir() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let pod = test_support::pod_spec(&kids.deployment);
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
fn build_exposes_readiness_probe_against_metrics_port() {
    let cr = test_support::cr("demo", "svc-ns");
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec(&kids.deployment).containers[0];
    let probe = container.readiness_probe.as_ref().unwrap();
    let http_get = probe.http_get.as_ref().unwrap();
    assert_eq!(http_get.path.as_deref(), Some("/readyz"));
    let port_name = match &http_get.port {
        k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::String(s) => s.as_str(),
        _ => panic!("expected named port"),
    };
    assert_eq!(port_name, "metrics");
    assert_eq!(probe.period_seconds, Some(10));
    assert_eq!(probe.failure_threshold, Some(3));
}

#[test]
fn build_respects_user_overridden_metrics_port() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.service.port = 9100;
    let kids = build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    )
    .unwrap();
    let container = &test_support::pod_spec(&kids.deployment).containers[0];
    let ports = container.ports.as_ref().unwrap();
    assert_eq!(ports[0].container_port, 9100);
}

#[test]
fn build_surfaces_malformed_affinity_as_json_error() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.affinity = Some(serde_json::json!({ "nodeAffinity": 42 }));
    match build(
        &cr,
        "deadbeef",
        false,
        test_support::TEST_IMAGE,
        &[],
        test_support::owner_ref(),
    ) {
        Err(crate::error::OperatorError::Json(_)) => {}
        Err(other) => panic!("expected Json error, got {other:?}"),
        Ok(_) => panic!("expected error, got Ok"),
    }
}
