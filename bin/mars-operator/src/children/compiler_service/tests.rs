#![allow(clippy::unwrap_used)]

use super::*;
use crate::children::test_support;

#[test]
fn build_targets_compiler_pods_only() {
    let cr = test_support::cr("demo", "svc-ns");
    let svc = build(&cr, test_support::owner_ref()).unwrap();
    assert_eq!(svc.metadata.name.as_deref(), Some("demo-compiler"));
    assert_eq!(svc.metadata.namespace.as_deref(), Some("svc-ns"));
    let spec = svc.spec.unwrap();
    let selector = spec.selector.unwrap();
    assert_eq!(
        selector.get("app.kubernetes.io/component").map(String::as_str),
        Some(COMPONENT_COMPILER)
    );
    assert_eq!(
        selector.get("app.kubernetes.io/instance").map(String::as_str),
        Some("demo")
    );
    let ports = spec.ports.unwrap();
    assert_eq!(ports.len(), 1);
    assert_eq!(ports[0].name.as_deref(), Some("metrics"));
    assert_eq!(ports[0].port, 9090);
    // target_port references the container port by name so the compiler
    // container can rename its port without breaking the service.
    assert!(matches!(&ports[0].target_port, Some(IntOrString::String(s)) if s == "metrics"));
    assert_eq!(spec.type_.as_deref(), Some("ClusterIP"));
}

#[test]
fn build_omits_annotations_when_user_supplies_none() {
    let cr = test_support::cr("demo", "svc-ns");
    let svc = build(&cr, test_support::owner_ref()).unwrap();
    assert!(svc.metadata.annotations.is_none());
}

#[test]
fn build_propagates_user_annotations() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec
        .compiler
        .service
        .annotations
        .insert("scrape.example/skip".into(), "false".into());
    let svc = build(&cr, test_support::owner_ref()).unwrap();
    let ann = svc.metadata.annotations.unwrap();
    assert_eq!(ann.get("scrape.example/skip").map(String::as_str), Some("false"));
}

#[test]
fn build_respects_user_overridden_port_and_type() {
    let mut cr = test_support::cr("demo", "svc-ns");
    cr.spec.compiler.service.port = 9100;
    cr.spec.compiler.service.service_type = "NodePort".into();
    let svc = build(&cr, test_support::owner_ref()).unwrap();
    let spec = svc.spec.unwrap();
    assert_eq!(spec.type_.as_deref(), Some("NodePort"));
    let ports = spec.ports.unwrap();
    assert_eq!(ports[0].port, 9100);
}
