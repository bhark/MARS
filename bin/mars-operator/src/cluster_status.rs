//! `MarsServiceCluster` status computation. Produces the aggregate
//! `BootstrapReady` condition + per-source `status.sources[]` detail used by
//! `bootstrap_gate` on the consumer side.
//!
//! Pure: takes a snapshot of inputs and emits a `MarsServiceClusterStatus`.
//! No kube I/O; the cluster reconciler is responsible for gathering inputs
//! and patching the status subresource.

use crate::conditions::{condition, merge_conditions, raw_condition, stamp_observed_generation};
use crate::crd::cluster::{MarsServiceClusterStatus, SourceStatus};
use crate::crd::spec::Condition;

/// Aggregate-message cap. Beyond this we summarise as `(+N more)` so the
/// `BootstrapReady.message` field stays bounded as catalogs grow.
const MESSAGE_SOURCE_NAME_CAP: usize = 5;

pub(crate) struct StatusInputs<'a> {
    pub(crate) observed_generation: i64,
    /// Outcome of catalog planning. `Failed` short-circuits to
    /// `BootstrapReady=False / CatalogInvalid` and empty `sources`.
    pub(crate) catalog: CatalogOutcome<'a>,
    /// Per-source readiness snapshot, one entry per `bootstrap.enabled=true`
    /// catalog source. Empty when `catalog` is `Failed`.
    pub(crate) sources: Vec<SourceStatus>,
    /// Live conditions from the CR's status subresource. Used so `compute`
    /// preserves `last_transition_time` across reconciles that re-assert the
    /// same value.
    pub(crate) prev_conditions: &'a [Condition],
}

#[derive(Clone, Copy)]
pub(crate) enum CatalogOutcome<'a> {
    /// Planning succeeded (zero plans is fine — surfaces as `NoBootstrapNeeded`).
    Resolved,
    /// Catalog parsing / planning failed.
    Failed { message: &'a str },
}

/// Per-source teardown observation, projected into the `Teardown` condition
/// while the cluster CR is in `Terminating` state.
#[derive(Clone, Debug)]
pub(crate) struct TeardownSourceStatus {
    pub(crate) id: String,
    pub(crate) job_name: String,
    pub(crate) succeeded: bool,
    pub(crate) failed: bool,
}

pub(crate) struct TeardownInputs<'a> {
    pub(crate) observed_generation: i64,
    pub(crate) prev_conditions: &'a [Condition],
    pub(crate) sources: Vec<TeardownSourceStatus>,
}

/// Compute status while the cluster CR is being deleted. Emits a `Teardown`
/// condition alongside the prior `BootstrapReady` (which we leave untouched
/// so consumers can still read the pre-delete provisioning state). Phase is
/// `Terminating` regardless of teardown progress.
pub(crate) fn compute_teardown(inputs: TeardownInputs<'_>) -> MarsServiceClusterStatus {
    let teardown = if inputs.sources.is_empty() {
        condition(
            "Teardown",
            true,
            "NoTeardownNeeded",
            "no provisioned sources require teardown",
        )
    } else if inputs.sources.iter().any(|s| s.failed) {
        let detail = teardown_failed_detail(&inputs.sources);
        condition("Teardown", false, "TeardownFailed", &detail)
    } else if inputs.sources.iter().all(|s| s.succeeded) {
        let names = enumerate_names(inputs.sources.iter().map(|s| s.id.as_str()));
        condition(
            "Teardown",
            true,
            "TeardownComplete",
            &format!("sources torn down: {names}"),
        )
    } else {
        let detail = teardown_pending_detail(&inputs.sources);
        condition("Teardown", false, "TeardownInProgress", &detail)
    };

    // preserve any existing BootstrapReady from the prior status snapshot;
    // it still reflects the last-known provisioning truth.
    let mut conditions: Vec<Condition> = inputs
        .prev_conditions
        .iter()
        .filter(|c| c.type_ != "Teardown")
        .cloned()
        .collect();
    conditions.push(teardown);
    let conditions = merge_conditions(inputs.prev_conditions, conditions);
    let mut conditions = conditions;
    stamp_observed_generation(&mut conditions, inputs.observed_generation);

    MarsServiceClusterStatus {
        phase: Some("Terminating".into()),
        observed_generation: Some(inputs.observed_generation),
        conditions,
        sources: Vec::new(),
    }
}

fn teardown_pending_detail(sources: &[TeardownSourceStatus]) -> String {
    let pending: Vec<&TeardownSourceStatus> = sources.iter().filter(|s| !s.succeeded && !s.failed).collect();
    let names = enumerate_names(pending.iter().map(|s| s.id.as_str()));
    format!("sources pending teardown: {names}")
}

fn teardown_failed_detail(sources: &[TeardownSourceStatus]) -> String {
    let failed: Vec<&TeardownSourceStatus> = sources.iter().filter(|s| s.failed).collect();
    let parts: Vec<String> = failed
        .iter()
        .take(MESSAGE_SOURCE_NAME_CAP)
        .map(|s| format!("{}={}", s.id, s.job_name))
        .collect();
    let mut out = format!("sources failed teardown: {}", parts.join(", "));
    if failed.len() > MESSAGE_SOURCE_NAME_CAP {
        out.push_str(&format!(" (+{} more)", failed.len() - MESSAGE_SOURCE_NAME_CAP));
    }
    out
}

pub(crate) fn compute(inputs: StatusInputs<'_>) -> MarsServiceClusterStatus {
    let bootstrap = match inputs.catalog {
        CatalogOutcome::Failed { message } => raw_condition("BootstrapReady", "False", "CatalogInvalid", message),
        CatalogOutcome::Resolved if inputs.sources.is_empty() => condition(
            "BootstrapReady",
            true,
            "NoBootstrapNeeded",
            "no sourcesCatalog entries declare bootstrap.enabled=true",
        ),
        CatalogOutcome::Resolved => aggregate_condition(&inputs.sources),
    };

    let phase = match (&inputs.catalog, bootstrap.status.as_str()) {
        (CatalogOutcome::Failed { .. }, _) => "Failed",
        (_, "True") => "Ready",
        _ => "Reconciling",
    };

    let conditions = vec![bootstrap];
    let mut conditions = merge_conditions(inputs.prev_conditions, conditions);
    stamp_observed_generation(&mut conditions, inputs.observed_generation);

    let sources = match inputs.catalog {
        CatalogOutcome::Failed { .. } => Vec::new(),
        CatalogOutcome::Resolved => inputs.sources,
    };

    MarsServiceClusterStatus {
        phase: Some(phase.into()),
        observed_generation: Some(inputs.observed_generation),
        conditions,
        sources,
    }
}

fn aggregate_condition(sources: &[SourceStatus]) -> Condition {
    let pending: Vec<&SourceStatus> = sources.iter().filter(|s| !is_ready(s)).collect();
    if pending.is_empty() {
        let names = enumerate_names(sources.iter().map(|s| s.id.as_str()));
        return condition(
            "BootstrapReady",
            true,
            "AllSourcesReady",
            &format!("sources ready: {names}"),
        );
    }
    let msg = format!("sources pending: {}", pending_detail(&pending));
    condition("BootstrapReady", false, "WaitingForBootstrap", &msg)
}

fn is_ready(s: &SourceStatus) -> bool {
    s.secret_ready && s.job_succeeded
}

fn pending_detail(pending: &[&SourceStatus]) -> String {
    let mut parts = Vec::with_capacity(pending.len().min(MESSAGE_SOURCE_NAME_CAP));
    for s in pending.iter().take(MESSAGE_SOURCE_NAME_CAP) {
        let reason = match (s.secret_ready, s.job_succeeded) {
            (false, _) => "SecretMissing",
            (true, false) => "JobPending",
            (true, true) => "Ready", // unreachable: pending implies !ready
        };
        parts.push(format!("{}={}", s.id, reason));
    }
    let mut out = parts.join(", ");
    if pending.len() > MESSAGE_SOURCE_NAME_CAP {
        out.push_str(&format!(" (+{} more)", pending.len() - MESSAGE_SOURCE_NAME_CAP));
    }
    out
}

fn enumerate_names<'a>(iter: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = iter.collect();
    let head_n = names.len().min(MESSAGE_SOURCE_NAME_CAP);
    let mut out = names[..head_n].join(", ");
    if names.len() > MESSAGE_SOURCE_NAME_CAP {
        out.push_str(&format!(" (+{} more)", names.len() - MESSAGE_SOURCE_NAME_CAP));
    }
    out
}

#[cfg(test)]
mod tests;
