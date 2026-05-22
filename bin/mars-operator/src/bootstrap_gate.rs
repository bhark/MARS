//! `MarsService` -> `MarsServiceCluster` gate. Projects the cluster's
//! aggregate `BootstrapReady` condition + per-source `status.sources[]` onto
//! the subset of source ids a service actually references via
//! `spec.sources`, so a partially-ready catalog can still unblock services
//! that don't depend on the unready sources. Pure: no kube I/O.

use crate::crd::cluster::{MarsServiceCluster, SourceStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Gate {
    /// Every source the service references is ready (or trivially so because
    /// it doesn't carry a bootstrap block).
    Ready,
    /// Bootstrap not yet ready for one or more required sources, or the
    /// cluster has signalled an upstream problem we can't bypass.
    Pending { reason: PendingReason, message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingReason {
    /// At least one required source's bootstrap (Secret or Job) hasn't
    /// landed yet. Healable: the controller will requeue once status flips.
    WaitingForBootstrap,
    /// The cluster's catalog itself doesn't parse. Surfaces upstream so the
    /// operator user fixes the cluster CR; nothing for this service to do.
    CatalogInvalid,
    /// Cluster has no status yet - cold start, or the status subresource
    /// hasn't been populated. Treated as `Unknown` on the service side so
    /// consumers see "we haven't evaluated yet" rather than a missing
    /// condition.
    StatusMissing,
}

/// Aggregate-message cap. Mirrors `cluster_status::MESSAGE_SOURCE_NAME_CAP`.
const MESSAGE_SOURCE_NAME_CAP: usize = 5;

pub(crate) fn gate(cluster: &MarsServiceCluster, required: &[String]) -> Gate {
    let Some(status) = cluster.status.as_ref() else {
        return Gate::Pending {
            reason: PendingReason::StatusMissing,
            message: "cluster has no .status yet; controller has not run".into(),
        };
    };
    let Some(cond) = status.conditions.iter().find(|c| c.type_ == "BootstrapReady") else {
        return Gate::Pending {
            reason: PendingReason::StatusMissing,
            message: "cluster has no BootstrapReady condition yet".into(),
        };
    };

    if cond.reason == "CatalogInvalid" {
        return Gate::Pending {
            reason: PendingReason::CatalogInvalid,
            message: cond.message.clone(),
        };
    }

    // sources whose bootstrap is enabled appear in status.sources[]. ids in
    // `required` that are absent from sources[] are catalog entries without
    // a bootstrap block (e.g. inline sources) - trivially ready.
    let mut pending: Vec<String> = Vec::new();
    for id in required {
        if let Some(src) = status.sources.iter().find(|s| &s.id == id)
            && !is_ready(src)
        {
            pending.push(format!("{}={}", id, per_source_reason(src)));
        }
    }
    if pending.is_empty() {
        return Gate::Ready;
    }
    Gate::Pending {
        reason: PendingReason::WaitingForBootstrap,
        message: format!("sources pending: {}", bound_list(&pending)),
    }
}

fn is_ready(s: &SourceStatus) -> bool {
    s.secret_ready && s.job_succeeded
}

fn per_source_reason(s: &SourceStatus) -> &'static str {
    match (s.secret_ready, s.job_succeeded) {
        (false, _) => "SecretMissing",
        (true, false) => "JobPending",
        (true, true) => "Ready",
    }
}

fn bound_list(items: &[String]) -> String {
    let head_n = items.len().min(MESSAGE_SOURCE_NAME_CAP);
    let mut out = items[..head_n].join(", ");
    if items.len() > MESSAGE_SOURCE_NAME_CAP {
        out.push_str(&format!(" (+{} more)", items.len() - MESSAGE_SOURCE_NAME_CAP));
    }
    out
}

#[cfg(test)]
mod tests;
