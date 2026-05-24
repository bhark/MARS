#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::compose::ComposeError;
use crate::crd::spec::SpecValidationError;

fn assert_resolved(r: Resolution<'_>) {
    match r {
        Resolution::Resolved => {}
        _ => panic!("expected Resolved"),
    }
}

fn assert_failed_with(r: Resolution<'_>, want: &str) {
    match r {
        Resolution::Failed { reason, .. } => assert_eq!(reason.as_str(), want),
        _ => panic!("expected Failed({want})"),
    }
}

fn assert_skipped(r: Resolution<'_>) {
    match r {
        Resolution::Skipped { .. } => {}
        _ => panic!("expected Skipped"),
    }
}

#[test]
fn spec_validation_exactly_one_maps_to_definition_failure() {
    let e = SpecValidationError::DefinitionVariantCount(2);
    let msg = e.to_string();
    let (cat, def) = classify_spec_validation(&e, &msg);
    assert_resolved(cat);
    assert_failed_with(def, "ExactlyOneViolated");
}

#[test]
fn resolve_error_cluster_not_found_blocks_catalog() {
    let e = OperatorError::ClusterNotFound("prod-eu".into());
    let msg = e.to_string();
    let (cat, def) = classify_resolve_error(&e, &msg);
    assert_failed_with(cat, "ClusterNotFound");
    assert_skipped(def);
}

#[test]
fn resolve_error_unknown_source_id_blocks_catalog_only() {
    let e = OperatorError::Compose(ComposeError::UnknownSourceId {
        id: "foo".into(),
        known: "bar".into(),
    });
    let msg = e.to_string();
    let (cat, def) = classify_resolve_error(&e, &msg);
    assert_failed_with(cat, "UnknownSourceId");
    assert_resolved(def);
}

#[test]
fn resolve_error_definition_decode_blocks_definition_only() {
    let e = OperatorError::DefinitionDecode("not utf-8".into());
    let msg = e.to_string();
    let (cat, def) = classify_resolve_error(&e, &msg);
    assert_resolved(cat);
    assert_failed_with(def, "DefinitionDecodeError");
}

fn pvc_with_storage(size: &str) -> k8s_openapi::api::core::v1::PersistentVolumeClaim {
    use std::collections::BTreeMap;
    use k8s_openapi::api::core::v1::{PersistentVolumeClaim, PersistentVolumeClaimSpec, VolumeResourceRequirements};
    use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
    let mut reqs = BTreeMap::new();
    reqs.insert("storage".to_string(), Quantity(size.into()));
    PersistentVolumeClaim {
        spec: Some(PersistentVolumeClaimSpec {
            resources: Some(VolumeResourceRequirements {
                requests: Some(reqs),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn pvc_drift_message_returns_none_when_pvcs_absent() {
    let desired = "5Gi".to_string();
    let out = pvc_drift_message(&[("cacheSize", &desired, None)]);
    assert!(out.is_none());
}

#[test]
fn pvc_drift_message_returns_none_when_sizes_match() {
    let desired = "5Gi".to_string();
    let live = pvc_with_storage("5Gi");
    let out = pvc_drift_message(&[("cacheSize", &desired, Some(&live))]);
    assert!(out.is_none());
}

#[test]
fn pvc_drift_message_flags_size_mismatch_with_remediation_hint() {
    let desired_cache = "10Gi".to_string();
    let live_cache = pvc_with_storage("5Gi");
    let out = pvc_drift_message(&[("cacheSize", &desired_cache, Some(&live_cache))]).expect("drift");
    assert!(out.contains("immutable"), "msg missing remediation: {out}");
    assert!(out.contains("delete the PVC"), "msg missing remediation: {out}");
    assert!(out.contains("current=5Gi"), "msg missing current: {out}");
    assert!(out.contains("desired=10Gi"), "msg missing desired: {out}");
    assert!(out.contains("cacheSize"), "msg missing field name: {out}");
}

#[test]
fn pvc_drift_message_aggregates_cache_and_work_drift() {
    let desired_cache = "10Gi".to_string();
    let desired_work = "20Gi".to_string();
    let live_cache = pvc_with_storage("5Gi");
    let live_work = pvc_with_storage("2Gi");
    let out = pvc_drift_message(&[
        ("cacheSize", &desired_cache, Some(&live_cache)),
        ("workSize", &desired_work, Some(&live_work)),
    ])
    .expect("drift");
    assert!(out.contains("cacheSize"));
    assert!(out.contains("workSize"));
    assert!(out.contains("current=5Gi"));
    assert!(out.contains("current=2Gi"));
}

#[test]
fn observed_from_uses_resolved_definition_fields() {
    let rd = ResolvedDefinition {
        adapter: "gitRef",
        revision: "abc123".into(),
    };
    let o = observed_from(&rd);
    assert_eq!(o.adapter, "gitRef");
    assert_eq!(o.revision, "abc123");
}
