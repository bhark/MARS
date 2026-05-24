#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn flow_array_quotes_and_separates() {
    assert_eq!(flow_array(&["get", "list"]), r#"["get", "list"]"#);
    assert_eq!(flow_array(&[""]), r#"[""]"#);
    assert_eq!(flow_array(&[]), "[]");
}

#[test]
fn every_rule_has_verbs() {
    for section in RULES {
        for rule in section.rules {
            assert!(!rule.verbs.is_empty(), "rule {rule:?} has no verbs");
            assert!(!rule.resources.is_empty(), "rule {rule:?} has no resources");
        }
    }
}

#[test]
fn marsserviceclusters_rules_are_marked_cluster_scope_only() {
    // a Role cannot grant cluster-scoped resources, so the section that
    // covers MarsServiceCluster must be filtered out of the namespace Role.
    for section in RULES {
        let touches_clusters = section
            .rules
            .iter()
            .any(|r| r.resources.iter().any(|res| res.starts_with("marsserviceclusters")));
        if touches_clusters {
            assert!(
                section.cluster_scope_only,
                "section touching marsserviceclusters must be cluster_scope_only=true: {section:?}"
            );
        }
    }
}

#[test]
fn write_rule_body_namespace_omits_cluster_scope_only_sections() {
    let mut out = String::new();
    write_rule_body(&mut out, false).unwrap();
    assert!(
        !out.contains("marsserviceclusters"),
        "namespace Role must not reference marsserviceclusters: {out}"
    );
    assert!(
        out.contains("marsservices"),
        "namespace Role must include marsservices: {out}"
    );
    assert!(
        out.contains("poddisruptionbudgets"),
        "namespace Role missing PDB rule: {out}"
    );
}

#[test]
fn write_rule_body_cluster_includes_cluster_scope_only_sections() {
    let mut out = String::new();
    write_rule_body(&mut out, true).unwrap();
    assert!(
        out.contains("marsserviceclusters"),
        "ClusterRole must include marsserviceclusters: {out}"
    );
    assert!(out.contains("marsservices"));
}
