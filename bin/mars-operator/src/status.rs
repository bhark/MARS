//! CR status computation. Encodes the kubectl-rollout-status readiness check
//! so callers (the user, ArgoCD, the chart smoke test) see a faithful Ready
//! signal rather than the raw replica counts.

use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};

use crate::conditions::{condition, merge_conditions, raw_condition, stamp_observed_generation};
use crate::crd::spec::{Condition, DefinitionObserved, DefinitionStatus, MarsServiceStatus};

/// kubectl-rollout-status semantics: a Deployment is "available" only when
/// generation observed, updated and available replica counts match the spec,
/// and progressing-via-new-replica-set has settled.
pub(crate) fn deployment_ready(d: &Deployment) -> bool {
    let Some(status) = &d.status else {
        return false;
    };
    let spec_replicas = d.spec.as_ref().and_then(|s| s.replicas).unwrap_or(1);
    let generation = d.metadata.generation.unwrap_or(0);

    if status.observed_generation.unwrap_or(0) < generation {
        return false;
    }
    if status.updated_replicas.unwrap_or(0) < spec_replicas {
        return false;
    }
    if status.available_replicas.unwrap_or(0) < spec_replicas {
        return false;
    }
    let available_ok = status
        .conditions
        .as_ref()
        .map(|c| c.iter().any(|cond| cond.type_ == "Available" && cond.status == "True"))
        .unwrap_or(false);
    if !available_ok {
        return false;
    }
    true
}

/// kubectl-rollout-status semantics for StatefulSet: observed generation
/// caught up, updated/ready/available replicas match spec, and the
/// current-revision pointer has advanced to the new updateRevision.
pub(crate) fn stateful_set_ready(s: &StatefulSet) -> bool {
    let Some(status) = &s.status else {
        return false;
    };
    let spec_replicas = s.spec.as_ref().and_then(|spec| spec.replicas).unwrap_or(1);
    let generation = s.metadata.generation.unwrap_or(0);

    if status.observed_generation.unwrap_or(0) < generation {
        return false;
    }
    if status.updated_replicas.unwrap_or(0) < spec_replicas {
        return false;
    }
    if status.ready_replicas.unwrap_or(0) < spec_replicas {
        return false;
    }
    // current_revision lags update_revision while a rolling update is in
    // flight; both align only once every pod has been recreated with the
    // new template.
    match (status.current_revision.as_deref(), status.update_revision.as_deref()) {
        (Some(cur), Some(upd)) if cur == upd => {}
        _ => return false,
    }
    true
}

pub(crate) struct StatusInputs<'a> {
    pub(crate) observed_generation: i64,
    /// Outcome of resolving the cluster catalog + spec.sources.
    pub(crate) catalog: Resolution<'a>,
    /// Outcome of resolving + fetching + parsing the RenderDefinition.
    pub(crate) definition: Resolution<'a>,
    /// Identity of the most recently fetched RenderDefinition. `Some` only
    /// when `DefinitionResolved=True`.
    pub(crate) definition_observed: Option<ObservedDefinition<'a>>,
    pub(crate) config_valid: bool,
    pub(crate) config_message: &'a str,
    /// Cluster-bootstrap projection over the service's required sources.
    /// Mirrors the cluster's `BootstrapReady` aggregate but filtered to
    /// the sources this service references via `spec.sources`.
    pub(crate) bootstrap: Resolution<'a>,
    pub(crate) children_applied: bool,
    pub(crate) children_message: &'a str,
    pub(crate) compiler_ready: bool,
    pub(crate) runtime_ready: bool,
    pub(crate) degraded: Option<Degraded<'a>>,
    /// Conditions from the live CR's status (if any). Used so `compute`
    /// preserves `last_transition_time` across reconciles that re-assert the
    /// same status value, per K8s convention.
    pub(crate) prev_conditions: &'a [Condition],
}

/// Tri-state outcome of an upstream resolution step.
#[derive(Clone, Copy)]
pub(crate) enum Resolution<'a> {
    Resolved,
    /// Blocked by a prior step (e.g. CatalogResolved=False). Surfaces as
    /// `Unknown` with reason `Skipped`.
    Skipped {
        blocked_by: &'a str,
    },
    /// Failed with a typed reason. Surfaces as `False`.
    Failed {
        reason: ResolutionReason,
        message: &'a str,
    },
}

/// Reason vocabulary for failed resolution conditions. Mirrors the typed
/// `OperatorError` variants in `error.rs` so reconcile maps each fork to
/// exactly one reason.
#[derive(Clone, Copy)]
pub(crate) enum ResolutionReason {
    // CatalogResolved=False
    ClusterNotFound,
    UnknownSourceId,
    InvalidCatalog,
    // DefinitionResolved=False
    ExactlyOneViolated,
    DefinitionResolveError,
    DefinitionFetchError,
    DefinitionDecodeError,
    // BootstrapReady=False
    WaitingForBootstrap,
    // shared
    Internal,
}

impl ResolutionReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ClusterNotFound => "ClusterNotFound",
            Self::UnknownSourceId => "UnknownSourceId",
            Self::InvalidCatalog => "InvalidCatalog",
            Self::ExactlyOneViolated => "ExactlyOneViolated",
            Self::DefinitionResolveError => "DefinitionResolveError",
            Self::DefinitionFetchError => "DefinitionFetchError",
            Self::DefinitionDecodeError => "DefinitionDecodeError",
            Self::WaitingForBootstrap => "WaitingForBootstrap",
            Self::Internal => "Internal",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ObservedDefinition<'a> {
    pub(crate) adapter: &'a str,
    pub(crate) revision: &'a str,
}

/// A degraded condition carries both a typed reason and a human message.
/// The reason vocabulary is small and stable; consumers (alerts, ArgoCD)
/// route off it without parsing the message.
#[derive(Clone, Copy)]
pub(crate) struct Degraded<'a> {
    pub(crate) reason: DegradedReason,
    pub(crate) message: &'a str,
}

#[derive(Clone, Copy)]
pub(crate) enum DegradedReason {
    /// runtime.replicas > 1 with fs-store + RWO PVC.
    ArtifactStoreAccessMode,
    /// desired PVC storage differs from the live PVC; PVCs are
    /// create-only in v1 and Kubernetes blocks shrinks outright.
    PvcImmutable,
}

impl DegradedReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ArtifactStoreAccessMode => "ArtifactStoreAccessMode",
            Self::PvcImmutable => "PvcImmutable",
        }
    }
}

pub(crate) fn compute(inputs: StatusInputs<'_>) -> MarsServiceStatus {
    let mut conditions = Vec::new();
    conditions.push(resolution_condition("CatalogResolved", inputs.catalog));
    conditions.push(resolution_condition("DefinitionResolved", inputs.definition));
    conditions.push(condition(
        "ConfigValid",
        inputs.config_valid,
        if inputs.config_valid { "Validated" } else { "Invalid" },
        inputs.config_message,
    ));
    conditions.push(resolution_condition("BootstrapReady", inputs.bootstrap));
    conditions.push(condition(
        "ChildrenApplied",
        inputs.children_applied,
        if inputs.children_applied {
            "Applied"
        } else {
            "ApplyFailed"
        },
        inputs.children_message,
    ));
    conditions.push(condition(
        "CompilerAvailable",
        inputs.compiler_ready,
        if inputs.compiler_ready {
            "RolloutComplete"
        } else {
            "Rolling"
        },
        if inputs.compiler_ready {
            "compiler ready"
        } else {
            "compiler rolling out"
        },
    ));
    conditions.push(condition(
        "RuntimeAvailable",
        inputs.runtime_ready,
        if inputs.runtime_ready {
            "RolloutComplete"
        } else {
            "Rolling"
        },
        if inputs.runtime_ready {
            "runtime ready"
        } else {
            "runtime rolling out"
        },
    ));
    let (degraded_reason, degraded_msg) = match inputs.degraded {
        Some(d) => (d.reason.as_str(), d.message),
        None => ("Healthy", ""),
    };
    conditions.push(condition(
        "Degraded",
        inputs.degraded.is_some(),
        degraded_reason,
        degraded_msg,
    ));

    let phase = if !inputs.config_valid {
        "Failed"
    } else if inputs.degraded.is_some() {
        "Degraded"
    } else if !inputs.children_applied {
        "Reconciling"
    } else if inputs.compiler_ready && inputs.runtime_ready {
        "Ready"
    } else {
        "Reconciling"
    };

    let mut conditions = merge_conditions(inputs.prev_conditions, conditions);
    stamp_observed_generation(&mut conditions, inputs.observed_generation);

    MarsServiceStatus {
        phase: Some(phase.into()),
        observed_generation: Some(inputs.observed_generation),
        conditions,
        definition: inputs.definition_observed.map(|o| DefinitionStatus {
            observed: DefinitionObserved {
                adapter: o.adapter.into(),
                revision: o.revision.into(),
            },
        }),
    }
}

fn resolution_condition(type_: &str, resolution: Resolution<'_>) -> Condition {
    match resolution {
        Resolution::Resolved => raw_condition(type_, "True", "Resolved", "resolved"),
        Resolution::Skipped { blocked_by } => raw_condition(
            type_,
            "Unknown",
            "Skipped",
            &format!("skipped: blocked by {blocked_by}"),
        ),
        Resolution::Failed { reason, message } => raw_condition(type_, "False", reason.as_str(), message),
    }
}

#[cfg(test)]
mod tests;
