//! Incremental per-binding orchestrator: dirty hilbert ranges → member ids
//! → re-fetch → partition → rebuild pages → refresh sidecar.

use mars_types::{BindingId, Manifest};

use crate::incremental::BindingDirty;
use crate::plan::{BootstrapPlan, LayerPlan};
use crate::sidecar::SidecarReader;
use crate::{CompilerError, Deps};

use super::super::RebuildOutcome;
use super::rebuild_page_set::rebuild_page_set;
use super::refresh_sidecar::refresh_membership_sidecar;
use super::steps::{assemble_dirty_ranges, fetch_keyed_rows, partition_rows_to_pages, resolve_member_ids};

#[allow(clippy::too_many_arguments)]
pub(super) async fn rebuild_binding_incremental(
    deps: &Deps,
    plan: &BootstrapPlan,
    prior: &Manifest,
    sidecar: Option<&SidecarReader<'_>>,
    binding_id: &BindingId,
    binding_dirty: &BindingDirty,
    working_set_bytes: u64,
    sidecar_warn_bytes: u64,
    outcome: &mut RebuildOutcome,
) -> Result<(), CompilerError> {
    let binding_plan =
        plan.bindings
            .iter()
            .find(|b| b.binding_id == *binding_id)
            .ok_or(CompilerError::InvariantViolation {
                what: "rebuild: unknown binding for incremental cycle",
            })?;
    let prior_binding =
        prior
            .bindings
            .iter()
            .find(|m| m.binding_id == *binding_id)
            .ok_or(CompilerError::InvariantViolation {
                what: "rebuild: missing prior binding metadata",
            })?;
    let layer_plans: Vec<&LayerPlan> = plan.layers_for(&binding_plan.binding_id).collect();

    let (dirty_ranges, dirty_pages_by_level) = assemble_dirty_ranges(prior_binding, binding_dirty)?;
    let feature_ids = resolve_member_ids(sidecar, &dirty_ranges, &binding_dirty.observed);
    let (rows, returned_counts) =
        fetch_keyed_rows(deps, binding_plan, &feature_ids, prior_binding.combined_bbox).await?;
    let partitioned = partition_rows_to_pages(prior_binding, &dirty_pages_by_level, &rows)?;
    rebuild_page_set(
        deps,
        binding_plan,
        &layer_plans,
        &dirty_pages_by_level,
        partitioned,
        working_set_bytes,
        outcome,
    )
    .await?;
    let sidecar_entry = refresh_membership_sidecar(
        deps,
        binding_plan,
        sidecar,
        &binding_dirty.observed,
        &rows,
        &returned_counts,
        sidecar_warn_bytes,
    )
    .await?;
    // cycle entry point patches level tables; we only carry forward the
    // new sidecar reference.
    let mut refreshed = prior_binding.clone();
    refreshed.page_membership_sidecar = Some(sidecar_entry);
    outcome.refreshed_bindings.push(refreshed);
    Ok(())
}
