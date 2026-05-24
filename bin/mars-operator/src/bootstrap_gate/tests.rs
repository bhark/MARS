#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;

use super::*;
use crate::crd::cluster::{MarsServiceCluster, MarsServiceClusterSpec, MarsServiceClusterStatus, SourceStatus};
use crate::crd::spec::Condition;

fn cond(status: &str, reason: &str, message: &str) -> Condition {
    Condition {
        type_: "BootstrapReady".into(),
        status: status.into(),
        reason: reason.into(),
        message: message.into(),
        last_transition_time: "1970-01-01T00:00:00Z".into(),
        observed_generation: Some(1),
    }
}

fn src(id: &str, secret_ready: bool, job_succeeded: bool) -> SourceStatus {
    SourceStatus {
        id: id.into(),
        secret_ready,
        job_succeeded,
        job_name: Some(format!("{id}-job")),
        last_transition_time: "1970-01-01T00:00:00Z".into(),
    }
}

fn cluster(status: Option<MarsServiceClusterStatus>) -> MarsServiceCluster {
    MarsServiceCluster {
        metadata: ObjectMeta {
            name: Some("test".into()),
            ..ObjectMeta::default()
        },
        spec: MarsServiceClusterSpec::baseline_for_tests(),
        status,
    }
}

#[test]
fn empty_required_returns_ready() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Ready".into()),
        conditions: vec![cond("True", "AllSourcesReady", "ok")],
        sources: vec![src("kf", true, true)],
        ..MarsServiceClusterStatus::default()
    }));
    assert_eq!(gate(&c, &[]), Gate::Ready);
}

#[test]
fn missing_status_reports_status_missing() {
    let c = cluster(None);
    match gate(&c, &["kf".into()]) {
        Gate::Pending {
            reason: PendingReason::StatusMissing,
            ..
        } => {}
        other => panic!("expected StatusMissing, got {other:?}"),
    }
}

#[test]
fn missing_condition_reports_status_missing() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Reconciling".into()),
        conditions: vec![],
        sources: vec![],
        ..MarsServiceClusterStatus::default()
    }));
    match gate(&c, &["kf".into()]) {
        Gate::Pending {
            reason: PendingReason::StatusMissing,
            ..
        } => {}
        other => panic!("expected StatusMissing, got {other:?}"),
    }
}

#[test]
fn catalog_invalid_short_circuits() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Failed".into()),
        conditions: vec![cond("False", "CatalogInvalid", "duplicate id 'kf'")],
        sources: vec![],
        ..MarsServiceClusterStatus::default()
    }));
    match gate(&c, &["kf".into()]) {
        Gate::Pending {
            reason: PendingReason::CatalogInvalid,
            message,
        } => assert!(message.contains("duplicate")),
        other => panic!("expected CatalogInvalid, got {other:?}"),
    }
}

#[test]
fn all_required_ready_returns_ready() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Ready".into()),
        conditions: vec![cond("True", "AllSourcesReady", "ok")],
        sources: vec![src("kf", true, true), src("ogr", true, true)],
        ..MarsServiceClusterStatus::default()
    }));
    assert_eq!(gate(&c, &["kf".into(), "ogr".into()]), Gate::Ready);
}

#[test]
fn one_pending_required_reports_waiting() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Reconciling".into()),
        conditions: vec![cond("False", "WaitingForBootstrap", "...")],
        sources: vec![src("kf", true, true), src("ogr", true, false)],
        ..MarsServiceClusterStatus::default()
    }));
    match gate(&c, &["kf".into(), "ogr".into()]) {
        Gate::Pending {
            reason: PendingReason::WaitingForBootstrap,
            message,
        } => {
            assert!(message.contains("ogr=JobPending"));
            assert!(!message.contains("kf="), "kf should not be in pending list");
        }
        other => panic!("expected WaitingForBootstrap, got {other:?}"),
    }
}

#[test]
fn required_source_without_bootstrap_is_trivially_ready() {
    // ogr has bootstrap-enabled+pending in cluster status, but the service
    // only requires kf (which doesn't appear in sources[] at all - inline,
    // say). The gate must not block on ogr.
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Reconciling".into()),
        conditions: vec![cond("False", "WaitingForBootstrap", "...")],
        sources: vec![src("ogr", true, false)],
        ..MarsServiceClusterStatus::default()
    }));
    assert_eq!(gate(&c, &["kf".into()]), Gate::Ready);
}

#[test]
fn pending_message_capped() {
    let mut sources = Vec::new();
    let mut required = Vec::new();
    for i in 0..8 {
        let id = format!("s{i}");
        sources.push(src(&id, true, false));
        required.push(id);
    }
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Reconciling".into()),
        conditions: vec![cond("False", "WaitingForBootstrap", "...")],
        sources,
        ..MarsServiceClusterStatus::default()
    }));
    match gate(&c, &required) {
        Gate::Pending { message, .. } => {
            assert!(message.contains("(+3 more)"), "msg: {message}");
            assert!(!message.contains("s7="), "msg should not list s7: {message}");
        }
        other => panic!("expected Pending, got {other:?}"),
    }
}

#[test]
fn secret_missing_marked_distinctly_from_job_pending() {
    let c = cluster(Some(MarsServiceClusterStatus {
        phase: Some("Reconciling".into()),
        conditions: vec![cond("False", "WaitingForBootstrap", "...")],
        sources: vec![src("a", false, false), src("b", true, false)],
        ..MarsServiceClusterStatus::default()
    }));
    match gate(&c, &["a".into(), "b".into()]) {
        Gate::Pending { message, .. } => {
            assert!(message.contains("a=SecretMissing"), "msg: {message}");
            assert!(message.contains("b=JobPending"), "msg: {message}");
        }
        other => panic!("expected Pending, got {other:?}"),
    }
}
