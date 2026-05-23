#![allow(clippy::unwrap_used)]

use super::*;
use crate::children::test_support;
use crate::crd::service_monitor::ServiceMonitorSpec;

#[test]
fn build_returns_none_when_field_absent() {
    let cr = test_support::cr("demo", "svc-ns");
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap();
    assert!(sm.is_none());
}

#[test]
fn build_returns_none_when_enabled_false() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: false,
        ..Default::default()
    });
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap();
    assert!(sm.is_none());
}

#[test]
fn build_emits_sibling_with_runtime_selector_and_http_endpoint() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        ..Default::default()
    });
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap().unwrap();

    assert_eq!(sm.metadata.name.as_deref(), Some("demo-runtime"));
    assert_eq!(sm.metadata.namespace.as_deref(), Some("svc-ns"));

    let match_labels = sm.spec.selector.match_labels.unwrap();
    assert_eq!(
        match_labels.get("app.kubernetes.io/component").map(String::as_str),
        Some(COMPONENT_RUNTIME)
    );
    assert_eq!(
        match_labels.get("app.kubernetes.io/instance").map(String::as_str),
        Some("demo")
    );

    assert_eq!(sm.spec.endpoints.len(), 1);
    let ep = &sm.spec.endpoints[0];
    assert_eq!(ep.port, "http");
    assert_eq!(ep.path.as_deref(), Some("/metrics"));
    assert!(ep.interval.is_none());
    assert!(ep.scrape_timeout.is_none());
    assert!(ep.scheme.is_none());
    assert!(!ep.honor_labels);

    assert!(sm.spec.job_label.is_none());
}

#[test]
fn build_propagates_optional_knobs() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        interval: Some("15s".into()),
        scrape_timeout: Some("10s".into()),
        job_label: Some("app.kubernetes.io/instance".into()),
        ..Default::default()
    });
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap().unwrap();
    let ep = &sm.spec.endpoints[0];
    assert_eq!(ep.interval.as_deref(), Some("15s"));
    assert_eq!(ep.scrape_timeout.as_deref(), Some("10s"));
    assert_eq!(sm.spec.job_label.as_deref(), Some("app.kubernetes.io/instance"));
}

#[test]
fn build_merges_user_labels_with_operator_labels() {
    let mut cr = test_support::cr("demo", "svc-ns");
    let mut user_labels = std::collections::BTreeMap::new();
    user_labels.insert("release".into(), "kube-prometheus-stack".into());
    // user override on an operator-managed key wins.
    user_labels.insert("app.kubernetes.io/name".into(), "overridden".into());
    cr.spec.runtime.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        labels: user_labels,
        ..Default::default()
    });
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap().unwrap();
    let labels = sm.metadata.labels.unwrap();
    assert_eq!(labels.get("release").map(String::as_str), Some("kube-prometheus-stack"));
    assert_eq!(
        labels.get("app.kubernetes.io/name").map(String::as_str),
        Some("overridden")
    );
    // unrelated operator labels remain.
    assert_eq!(
        labels.get("app.kubernetes.io/component").map(String::as_str),
        Some(COMPONENT_RUNTIME)
    );
    assert_eq!(
        labels.get("app.kubernetes.io/managed-by").map(String::as_str),
        Some("mars-operator")
    );
}

#[test]
fn build_owner_ref_set_for_cascade_gc() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.runtime.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        ..Default::default()
    });
    let sm = build_runtime(&cr, test_support::owner_ref()).unwrap().unwrap();
    let owners = sm.metadata.owner_references.unwrap();
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].kind, "MarsService");
    assert_eq!(owners[0].controller, Some(true));
}

#[test]
fn build_compiler_returns_none_when_field_absent() {
    let cr = test_support::cr("demo", "svc-ns");
    let sm = build_compiler(&cr, test_support::owner_ref()).unwrap();
    assert!(sm.is_none());
}

#[test]
fn build_compiler_returns_none_when_enabled_false() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: false,
        ..Default::default()
    });
    let sm = build_compiler(&cr, test_support::owner_ref()).unwrap();
    assert!(sm.is_none());
}

#[test]
fn build_compiler_emits_sibling_with_compiler_selector_and_metrics_endpoint() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        ..Default::default()
    });
    let sm = build_compiler(&cr, test_support::owner_ref()).unwrap().unwrap();

    assert_eq!(sm.metadata.name.as_deref(), Some("demo-compiler"));
    assert_eq!(sm.metadata.namespace.as_deref(), Some("svc-ns"));

    let match_labels = sm.spec.selector.match_labels.unwrap();
    assert_eq!(
        match_labels.get("app.kubernetes.io/component").map(String::as_str),
        Some(COMPONENT_COMPILER)
    );
    assert_eq!(
        match_labels.get("app.kubernetes.io/instance").map(String::as_str),
        Some("demo")
    );

    assert_eq!(sm.spec.endpoints.len(), 1);
    let ep = &sm.spec.endpoints[0];
    assert_eq!(ep.port, "metrics");
    assert_eq!(ep.path.as_deref(), Some("/metrics"));
}

#[test]
fn build_compiler_propagates_user_labels_and_knobs() {
    let mut cr = test_support::cr("demo", "svc-ns");
    let mut user_labels = std::collections::BTreeMap::new();
    user_labels.insert("release".into(), "kube-prometheus-stack".into());
    cr.spec.compiler.service.service_monitor = Some(ServiceMonitorSpec {
        enabled: true,
        interval: Some("30s".into()),
        scrape_timeout: Some("10s".into()),
        labels: user_labels,
        job_label: Some("app.kubernetes.io/instance".into()),
    });
    let sm = build_compiler(&cr, test_support::owner_ref()).unwrap().unwrap();
    let labels = sm.metadata.labels.unwrap();
    assert_eq!(labels.get("release").map(String::as_str), Some("kube-prometheus-stack"));
    let ep = &sm.spec.endpoints[0];
    assert_eq!(ep.interval.as_deref(), Some("30s"));
    assert_eq!(ep.scrape_timeout.as_deref(), Some("10s"));
    assert_eq!(sm.spec.job_label.as_deref(), Some("app.kubernetes.io/instance"));
}
