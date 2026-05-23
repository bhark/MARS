#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn src(id: &str, secret_ready: bool, job_succeeded: bool) -> SourceStatus {
    SourceStatus {
        id: id.into(),
        secret_ready,
        job_succeeded,
        job_name: Some(format!("test-{id}-abc")),
        last_transition_time: "1970-01-01T00:00:00Z".into(),
    }
}

fn baseline<'a>(catalog: CatalogOutcome<'a>, sources: Vec<SourceStatus>) -> StatusInputs<'a> {
    StatusInputs {
        observed_generation: 3,
        catalog,
        sources,
        prev_conditions: &[],
    }
}

fn cond_of<'a>(s: &'a MarsServiceClusterStatus, type_: &str) -> &'a Condition {
    s.conditions
        .iter()
        .find(|c| c.type_ == type_)
        .unwrap_or_else(|| panic!("missing condition {type_}"))
}

#[test]
fn empty_sources_reports_no_bootstrap_needed() {
    let s = compute(baseline(CatalogOutcome::Resolved, vec![]));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "True");
    assert_eq!(c.reason, "NoBootstrapNeeded");
    assert_eq!(s.phase.as_deref(), Some("Ready"));
    assert!(s.sources.is_empty());
}

#[test]
fn one_ready_source_reports_ready() {
    let s = compute(baseline(CatalogOutcome::Resolved, vec![src("kf", true, true)]));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "True");
    assert_eq!(c.reason, "AllSourcesReady");
    assert!(c.message.contains("kf"));
    assert_eq!(s.phase.as_deref(), Some("Ready"));
}

#[test]
fn secret_missing_reports_pending() {
    let s = compute(baseline(CatalogOutcome::Resolved, vec![src("kf", false, false)]));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "False");
    assert_eq!(c.reason, "WaitingForBootstrap");
    assert!(c.message.contains("kf=SecretMissing"));
    assert_eq!(s.phase.as_deref(), Some("Reconciling"));
}

#[test]
fn secret_present_job_pending_reports_pending() {
    let s = compute(baseline(CatalogOutcome::Resolved, vec![src("kf", true, false)]));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "False");
    assert!(c.message.contains("kf=JobPending"));
}

#[test]
fn mixed_ready_and_pending_reports_pending() {
    let s = compute(baseline(
        CatalogOutcome::Resolved,
        vec![src("kf", true, true), src("ogr", true, false)],
    ));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "False");
    assert!(c.message.contains("ogr=JobPending"));
    assert!(!c.message.contains("kf="));
}

#[test]
fn catalog_invalid_short_circuits_to_failed() {
    let s = compute(baseline(
        CatalogOutcome::Failed {
            message: "duplicate id 'kf' in catalog",
        },
        vec![],
    ));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "False");
    assert_eq!(c.reason, "CatalogInvalid");
    assert!(c.message.contains("duplicate"));
    assert_eq!(s.phase.as_deref(), Some("Failed"));
    assert!(s.sources.is_empty());
}

#[test]
fn pending_message_capped_with_overflow_summary() {
    let mut sources = Vec::new();
    for i in 0..8 {
        sources.push(src(&format!("s{i}"), false, false));
    }
    let s = compute(baseline(CatalogOutcome::Resolved, sources));
    let c = cond_of(&s, "BootstrapReady");
    assert!(c.message.contains("(+3 more)"), "message: {}", c.message);
    assert!(c.message.contains("s0=SecretMissing"));
    // s7 must NOT appear (cap is 5)
    assert!(!c.message.contains("s7=SecretMissing"), "message: {}", c.message);
}

#[test]
fn observed_generation_stamped_on_condition() {
    let s = compute(baseline(CatalogOutcome::Resolved, vec![src("kf", true, true)]));
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.observed_generation, Some(3));
    assert_eq!(s.observed_generation, Some(3));
}

fn tsrc(id: &str, succeeded: bool, failed: bool) -> TeardownSourceStatus {
    TeardownSourceStatus {
        id: id.into(),
        job_name: format!("teardown-{id}-abc"),
        succeeded,
        failed,
    }
}

#[test]
fn teardown_with_no_sources_reports_complete() {
    let s = compute_teardown(TeardownInputs {
        observed_generation: 7,
        prev_conditions: &[],
        sources: Vec::new(),
    });
    let c = cond_of(&s, "Teardown");
    assert_eq!(c.status, "True");
    assert_eq!(c.reason, "NoTeardownNeeded");
    assert_eq!(s.phase.as_deref(), Some("Terminating"));
}

#[test]
fn teardown_all_succeeded_reports_complete() {
    let s = compute_teardown(TeardownInputs {
        observed_generation: 7,
        prev_conditions: &[],
        sources: vec![tsrc("kf", true, false), tsrc("ogr", true, false)],
    });
    let c = cond_of(&s, "Teardown");
    assert_eq!(c.status, "True");
    assert_eq!(c.reason, "TeardownComplete");
    assert!(c.message.contains("kf"));
    assert!(c.message.contains("ogr"));
}

#[test]
fn teardown_pending_reports_in_progress() {
    let s = compute_teardown(TeardownInputs {
        observed_generation: 7,
        prev_conditions: &[],
        sources: vec![tsrc("kf", true, false), tsrc("ogr", false, false)],
    });
    let c = cond_of(&s, "Teardown");
    assert_eq!(c.status, "False");
    assert_eq!(c.reason, "TeardownInProgress");
    assert!(c.message.contains("ogr"));
}

#[test]
fn teardown_failed_dominates_pending() {
    let s = compute_teardown(TeardownInputs {
        observed_generation: 7,
        prev_conditions: &[],
        sources: vec![tsrc("kf", false, false), tsrc("ogr", false, true)],
    });
    let c = cond_of(&s, "Teardown");
    assert_eq!(c.status, "False");
    assert_eq!(c.reason, "TeardownFailed");
    assert!(c.message.contains("ogr"));
}

#[test]
fn teardown_preserves_prior_bootstrap_ready_condition() {
    let prev = vec![Condition {
        type_: "BootstrapReady".into(),
        status: "True".into(),
        reason: "AllSourcesReady".into(),
        message: "frozen pre-delete truth".into(),
        last_transition_time: "2020-01-01T00:00:00Z".into(),
        observed_generation: Some(3),
    }];
    let s = compute_teardown(TeardownInputs {
        observed_generation: 4,
        prev_conditions: &prev,
        sources: vec![tsrc("kf", false, false)],
    });
    let bootstrap = cond_of(&s, "BootstrapReady");
    assert_eq!(
        bootstrap.status, "True",
        "BootstrapReady must survive into teardown phase"
    );
    let teardown = cond_of(&s, "Teardown");
    assert_eq!(teardown.reason, "TeardownInProgress");
}

#[test]
fn merge_preserves_last_transition_time_when_unchanged() {
    let prev = vec![Condition {
        type_: "BootstrapReady".into(),
        status: "True".into(),
        reason: "AllSourcesReady".into(),
        message: "old".into(),
        last_transition_time: "2020-01-01T00:00:00Z".into(),
        observed_generation: Some(1),
    }];
    let s = compute(StatusInputs {
        observed_generation: 9,
        catalog: CatalogOutcome::Resolved,
        sources: vec![src("kf", true, true)],
        prev_conditions: &prev,
    });
    let c = cond_of(&s, "BootstrapReady");
    assert_eq!(c.status, "True");
    assert_eq!(c.last_transition_time, "2020-01-01T00:00:00Z");
    // observed_generation always reflects the current evaluation
    assert_eq!(c.observed_generation, Some(9));
}
