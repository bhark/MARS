//! Cycle entry point: dispatches each dirty binding to the truncate or
//! incremental path, bounded by `binding_parallelism`.

use std::collections::HashMap;

use futures_util::StreamExt;
use mars_types::{BindingId, Manifest};

use crate::disk_governor::DiskGovernor;
use crate::incremental::DirtyPages;
use crate::memory_governor::MemoryGovernor;
use crate::plan::BootstrapPlan;
use crate::sidecar::SidecarReader;
use crate::{CompilerError, Deps};

use super::super::RebuildOutcome;
use super::cycle::rebuild_binding_incremental;
use super::truncate::rebuild_binding_truncate;

/// Run one rebuild pass for the given dirty set. Per-binding sidecar
/// thresholds are read from the matching [`crate::plan::BindingPlan`].
///
/// `working_set_bytes` is the per-page hydrated-row ceiling (pass-2);
/// `plan_budget_bytes` caps the pass-1 page-planner allocation when the
/// truncate path runs the unified compile pipeline against a binding.
///
/// `binding_parallelism` bounds the number of bindings rebuilt
/// concurrently within this pass. `1` reproduces the prior sequential
/// behaviour; higher values turn thundering-herd events
/// (schema flips, large reconciliations) into max-of-binding wall-clock
/// instead of sum-of-bindings. Memory and disk governors admit across
/// concurrent bindings, so the budgets stay enforced.
///
/// Each binding's rebuild writes into a local [`RebuildOutcome`] which is
/// only merged into the shared outcome on success. Under
/// [`mars_config::BindingFailurePolicy::Isolate`] a per-binding error is
/// logged, metered, and discarded so the cycle still publishes the other
/// bindings' progress; under
/// [`mars_config::BindingFailurePolicy::FailCycle`] the first error
/// aborts the pass (under concurrent execution, "first" is whichever
/// in-flight rebuild errors first - non-deterministic across runs).
#[allow(clippy::too_many_arguments)]
pub async fn rebuild_pages(
    deps: &Deps,
    plan: &BootstrapPlan,
    prior: &Manifest,
    sidecars: &HashMap<BindingId, SidecarReader<'_>>,
    dirty: DirtyPages,
    working_set_bytes: u64,
    plan_budget_bytes: u64,
    in_flight_budget_bytes: u64,
    spill_dir: &std::path::Path,
    spill_open_file_limit: usize,
    governor: &MemoryGovernor,
    disk_governor: &DiskGovernor,
    failure_policy: mars_config::BindingFailurePolicy,
    binding_parallelism: usize,
) -> Result<RebuildOutcome, CompilerError> {
    use mars_observability::binding_rebuild_kind;

    let DirtyPages {
        per_binding,
        warnings: _,
        failed,
    } = dirty;

    let mut outcome = RebuildOutcome::default();
    // bindings the source flagged as degraded this cycle: skip the
    // rebuild dispatch so prior pages keep being served, and surface a
    // bounded healthcheck metric so operators see the gap.
    for (binding_id, reason) in &failed {
        deps.metrics.inc_compiler_binding_rebuild_failure(
            binding_id.as_str(),
            mars_observability::binding_rebuild_failure_reason::BINDING_UNHEALTHY,
        );
        tracing::warn!(
            binding = binding_id.as_str(),
            reason = %reason,
            "binding degraded by source; skipping rebuild, prior pages preserved"
        );
    }

    let parallelism = binding_parallelism.max(1);
    let mut work_iter = per_binding
        .into_iter()
        .filter(|(binding_id, _)| !failed.contains_key(binding_id));
    let mut pending = futures_util::stream::FuturesUnordered::new();
    loop {
        while pending.len() < parallelism
            && let Some((binding_id, binding_dirty)) = work_iter.next()
        {
            pending.push(async move {
                let started = std::time::Instant::now();
                let mut local = RebuildOutcome::default();
                let (kind, res) = if binding_dirty.truncated {
                    let res = rebuild_binding_truncate(
                        deps,
                        plan,
                        prior,
                        &binding_id,
                        working_set_bytes,
                        plan_budget_bytes,
                        in_flight_budget_bytes,
                        spill_dir,
                        spill_open_file_limit,
                        governor,
                        disk_governor,
                        &mut local,
                    )
                    .await;
                    (binding_rebuild_kind::TRUNCATE, res)
                } else {
                    let sidecar_warn = plan
                        .bindings
                        .iter()
                        .find(|b| b.binding_id == binding_id)
                        .map(|b| b.sidecar_size_warn_bytes)
                        .unwrap_or(u64::MAX);
                    let res = rebuild_binding_incremental(
                        deps,
                        plan,
                        prior,
                        sidecars.get(&binding_id),
                        &binding_id,
                        &binding_dirty,
                        working_set_bytes,
                        sidecar_warn,
                        &mut local,
                    )
                    .await;
                    (binding_rebuild_kind::INCREMENTAL, res)
                };
                deps.metrics
                    .observe_compiler_binding_rebuild_duration(kind, started.elapsed());
                (binding_id, local, res)
            });
        }
        match pending.next().await {
            Some((_, local, Ok(()))) => outcome.absorb(local),
            Some((binding_id, _local, Err(err))) => match failure_policy {
                mars_config::BindingFailurePolicy::FailCycle => return Err(err),
                mars_config::BindingFailurePolicy::Isolate => {
                    let reason = classify_compiler_error(&err);
                    deps.metrics
                        .inc_compiler_binding_rebuild_failure(binding_id.as_str(), reason);
                    tracing::error!(
                        binding = binding_id.as_str(),
                        reason,
                        error = %err,
                        "binding rebuild failed; isolating - prior pages preserved in published manifest"
                    );
                    // drop `local`: its partial writes never reach the outer outcome.
                }
            },
            None => break,
        }
    }
    Ok(outcome)
}

/// Classify a [`CompilerError`] into one of the bounded reason labels for
/// the `mars_compiler_binding_rebuild_failures_total` counter. Keeps
/// metric label cardinality flat regardless of the underlying error
/// message.
fn classify_compiler_error(err: &CompilerError) -> &'static str {
    use mars_observability::binding_rebuild_failure_reason as r;
    match err {
        CompilerError::Source(_) => r::SOURCE,
        CompilerError::Store(_) => r::STORE,
        CompilerError::Artifact(_)
        | CompilerError::Sidecar(_)
        | CompilerError::Wkb(_)
        | CompilerError::Attr(_)
        | CompilerError::Plan(_)
        | CompilerError::ScratchBudgetExceeded { .. }
        | CompilerError::BootstrapPlanTooLarge { .. }
        | CompilerError::RowAttributesTooLarge { .. } => r::COMPILE,
        _ => r::OTHER,
    }
}
