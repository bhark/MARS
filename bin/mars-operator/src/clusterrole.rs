//! ClusterRole RBAC rules: single source of truth for the Helm chart's
//! `charts/mars-operator/templates/clusterrole.yaml`. Emitted by the
//! `print-clusterrole` subcommand and stamped into the chart by
//! `scripts/generate-clusterrole.sh`; CI rejects drift between this file and
//! the committed chart template.
//!
//! When a reconcile path starts calling a new kube API verb on a new
//! resource, update the table below to match. The drift check then forces a
//! chart regeneration so an RBAC update can never be silently omitted.

use std::fmt::Write;

use anyhow::Result;

#[derive(Debug)]
struct Section {
    /// Comment lines rendered as `  # <line>` immediately before the section's
    /// rules. One entry per output line.
    comment: &'static [&'static str],
    rules: &'static [Rule],
    /// `true` when the section targets cluster-scoped resources that a Role
    /// cannot grant. Emitted in the ClusterRole only.
    cluster_scope_only: bool,
}

#[derive(Debug)]
struct Rule {
    api_groups: &'static [&'static str],
    resources: &'static [&'static str],
    verbs: &'static [&'static str],
}

const RULES: &[Section] = &[
    Section {
        comment: &["MarsService CRs (cluster-scoped read; status subresource for patches)."],
        rules: &[
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsservices"],
                verbs: &["get", "list", "watch", "update", "patch"],
            },
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsservices/status"],
                verbs: &["get", "update", "patch"],
            },
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsservices/finalizers"],
                verbs: &["update"],
            },
        ],
        cluster_scope_only: false,
    },
    Section {
        comment: &[
            "MarsServiceCluster CRs (cluster-scoped; per-cluster catalog + bootstrap",
            "reconciler). Read for the MarsService reconcile path; full CRUD on the",
            "cluster reconcile path. Omitted from the namespace-scoped Role since",
            "a Role cannot grant access to a cluster-scoped resource.",
        ],
        rules: &[
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsserviceclusters"],
                verbs: &["get", "list", "watch", "update", "patch"],
            },
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsserviceclusters/status"],
                verbs: &["get", "update", "patch"],
            },
            Rule {
                api_groups: &["mars.forn.dk"],
                resources: &["marsserviceclusters/finalizers"],
                verbs: &["update"],
            },
        ],
        cluster_scope_only: true,
    },
    Section {
        comment: &["Owned children."],
        rules: &[
            Rule {
                api_groups: &["apps"],
                resources: &["deployments", "statefulsets"],
                verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
            },
            Rule {
                api_groups: &[""],
                resources: &["services", "configmaps", "persistentvolumeclaims", "serviceaccounts"],
                verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
            },
            Rule {
                api_groups: &["batch"],
                resources: &["jobs"],
                verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
            },
        ],
        cluster_scope_only: false,
    },
    Section {
        comment: &["Sibling PodDisruptionBudget targeting the runtime Deployment."],
        rules: &[Rule {
            api_groups: &["policy"],
            resources: &["poddisruptionbudgets"],
            verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
        }],
        cluster_scope_only: false,
    },
    Section {
        comment: &[
            "Sibling ServiceMonitor for Prometheus scrape discovery. Optional -",
            "only created when `{runtime,compiler}.service.serviceMonitor.enabled`",
            "is true. When the monitoring.coreos.com CRD is absent the operator",
            "probes discovery, skips the apply path, and surfaces a warning log",
            "line.",
        ],
        rules: &[Rule {
            api_groups: &["monitoring.coreos.com"],
            resources: &["servicemonitors"],
            verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
        }],
        cluster_scope_only: false,
    },
    Section {
        comment: &[
            "Secrets. Reads cover BYO admin/runtime Secrets the user references via",
            "bootstrap.adminSecretRef / bootstrap.runtimePasswordSecretRef; writes",
            "cover operator-managed Secrets (<svc>-runtime-credentials and",
            "<svc>-bootstrap-admin-credentials) that the reconcile loop SSA-patches.",
            "Delete keeps the verb set consistent with other owned resources and",
            "supports operator-driven cleanup if the Secret layout ever changes.",
        ],
        rules: &[Rule {
            api_groups: &[""],
            resources: &["secrets"],
            verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
        }],
        cluster_scope_only: false,
    },
    Section {
        comment: &["Events (for surfacing reconcile failures)."],
        rules: &[Rule {
            api_groups: &[""],
            resources: &["events"],
            verbs: &["create", "patch"],
        }],
        cluster_scope_only: false,
    },
    Section {
        comment: &["Leader-election lease."],
        rules: &[Rule {
            api_groups: &["coordination.k8s.io"],
            resources: &["leases"],
            verbs: &["get", "list", "watch", "create", "update", "patch", "delete"],
        }],
        cluster_scope_only: false,
    },
];

/// Emit the chart's ClusterRole template (Helm directives inlined) on stdout.
/// Used by `mars-operator print-clusterrole` and by the chart drift check.
pub(crate) fn print_clusterrole() -> Result<()> {
    let mut out = String::new();
    out.push_str("{{- if and .Values.rbac.create (eq .Values.operator.scope \"cluster\") -}}\n");
    out.push_str("# Auto-generated by scripts/generate-clusterrole.sh. Do not edit by hand.\n");
    out.push_str("# Source of truth: bin/mars-operator/src/clusterrole.rs\n");
    out.push_str("apiVersion: rbac.authorization.k8s.io/v1\n");
    out.push_str("kind: ClusterRole\n");
    out.push_str("metadata:\n");
    out.push_str("  name: {{ include \"mars-operator.fullname\" . }}\n");
    out.push_str("  labels:\n");
    out.push_str("    {{- include \"mars-operator.labels\" . | nindent 4 }}\n");
    write_rule_body(&mut out, /*include_cluster_scope=*/ true)?;
    out.push_str("{{- end -}}\n");
    print!("{out}");
    Ok(())
}

/// Emit the namespace-scoped Role used by `operator.scope: namespace`. The
/// rule set is identical to the ClusterRole except for the cluster-scoped
/// `marsserviceclusters` rules, which a Role cannot grant.
pub(crate) fn print_role() -> Result<()> {
    let mut out = String::new();
    out.push_str("{{- if and .Values.rbac.create (eq .Values.operator.scope \"namespace\") -}}\n");
    out.push_str("# Auto-generated by scripts/generate-clusterrole.sh. Do not edit by hand.\n");
    out.push_str("# Source of truth: bin/mars-operator/src/clusterrole.rs\n");
    out.push_str("apiVersion: rbac.authorization.k8s.io/v1\n");
    out.push_str("kind: Role\n");
    out.push_str("metadata:\n");
    out.push_str("  name: {{ include \"mars-operator.fullname\" . }}\n");
    out.push_str("  namespace: {{ .Release.Namespace }}\n");
    out.push_str("  labels:\n");
    out.push_str("    {{- include \"mars-operator.labels\" . | nindent 4 }}\n");
    write_rule_body(&mut out, /*include_cluster_scope=*/ false)?;
    out.push_str("{{- end -}}\n");
    print!("{out}");
    Ok(())
}

fn write_rule_body(out: &mut String, include_cluster_scope: bool) -> Result<()> {
    out.push_str("rules:\n");
    let mut emitted = 0;
    for section in RULES {
        if section.cluster_scope_only && !include_cluster_scope {
            continue;
        }
        if emitted > 0 {
            out.push('\n');
        }
        for line in section.comment {
            writeln!(out, "  # {line}")?;
        }
        for rule in section.rules {
            writeln!(out, "  - apiGroups: {}", flow_array(rule.api_groups))?;
            writeln!(out, "    resources: {}", flow_array(rule.resources))?;
            writeln!(out, "    verbs: {}", flow_array(rule.verbs))?;
        }
        emitted += 1;
    }
    Ok(())
}

fn flow_array(items: &[&str]) -> String {
    let inner: Vec<String> = items.iter().map(|s| format!("{s:?}")).collect();
    format!("[{}]", inner.join(", "))
}

#[cfg(test)]
mod tests;
