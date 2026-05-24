//! Truncate-class rebuild: re-derive a binding's pages from scratch via the
//! unified compile pipeline.

use mars_source::{SourceBinding as PortBinding, SourceCollectionId};
use mars_types::{BindingId, Manifest};

use crate::disk_governor::DiskGovernor;
use crate::memory_governor::MemoryGovernor;
use crate::page_plan::compute_page_plan;
use crate::plan::BootstrapPlan;
use crate::{CompilerError, Deps};

use super::super::{RebuildOutcome, rebuild_binding_from_plan};

/// Truncate-class rebuild: re-derive the binding's pages from scratch via
/// the unified compile pipeline. Drops every prior page + sidecar of the
/// binding so the new plan replaces them cleanly even when the new page
/// count differs from the old one.
#[allow(clippy::too_many_arguments)]
pub(super) async fn rebuild_binding_truncate(
    deps: &Deps,
    plan: &BootstrapPlan,
    prior: &Manifest,
    binding_id: &BindingId,
    working_set_bytes: u64,
    plan_budget_bytes: u64,
    in_flight_budget_bytes: u64,
    spill_dir: &std::path::Path,
    spill_open_file_limit: usize,
    governor: &MemoryGovernor,
    disk_governor: &DiskGovernor,
    outcome: &mut RebuildOutcome,
) -> Result<(), CompilerError> {
    let binding_plan =
        plan.bindings
            .iter()
            .find(|b| b.binding_id == *binding_id)
            .ok_or(CompilerError::InvariantViolation {
                what: "rebuild: unknown binding for truncate",
            })?;

    // drop every prior artifact under this binding; the unified pipeline
    // emits a fresh page set with page_ids restarting at 0, so any prior
    // page_id higher than the new count would orphan otherwise.
    for prior_page in &prior.pages {
        if prior_page.key.binding_id == *binding_id {
            outcome.dropped_pages.push(prior_page.key.clone());
        }
    }
    for sc in &prior.class_sidecars {
        if sc.page_key.binding_id == *binding_id {
            outcome
                .dropped_class_sidecars
                .push((sc.layer_id.clone(), sc.page_key.clone()));
        }
    }
    for sc in &prior.label_sidecars {
        if sc.page_key.binding_id == *binding_id {
            outcome
                .dropped_label_sidecars
                .push((sc.layer_id.clone(), sc.page_key.clone()));
        }
    }

    let port_binding_seed = PortBinding::new(
        SourceCollectionId::new(binding_plan.binding_id.as_str()),
        binding_plan.source_table.clone(),
        binding_plan.geometry_field.clone(),
        binding_plan.id_field.as_deref().unwrap_or("id"),
        binding_plan.attributes.clone(),
        binding_plan.native_crs.clone(),
    )?
    .with_filter(binding_plan.filter.clone())
    .with_dsn(binding_plan.dsn.clone())
    .with_dimensions(binding_plan.dimensions.clone());
    let source = deps.source_for(binding_plan)?;
    let feature_id_kind = source.introspect_feature_id_kind(&port_binding_seed).await?;
    let port_binding = port_binding_seed.with_feature_id_kind(feature_id_kind);
    let attribute_schemas = source.introspect_attribute_schemas(&port_binding).await?;
    let mut session = source.open_compile_session(&port_binding).await?;
    let resolved_plan = crate::plan::BindingPlan {
        feature_id_kind,
        ..binding_plan.clone()
    };
    let work = async {
        let page_plan = compute_page_plan(session.as_mut(), &resolved_plan, plan_budget_bytes, spill_dir).await?;
        rebuild_binding_from_plan(
            deps,
            plan,
            &resolved_plan,
            &page_plan,
            session.as_mut(),
            attribute_schemas,
            working_set_bytes,
            in_flight_budget_bytes,
            spill_dir,
            spill_open_file_limit,
            governor,
            disk_governor,
        )
        .await
    }
    .await;
    let mut out = match work {
        Ok(out) => {
            session.commit().await?;
            out
        }
        Err(err) => {
            if let Err(rb) = session.rollback().await {
                tracing::warn!(error = %rb, "compile session rollback failed");
            }
            return Err(err);
        }
    };

    outcome.refreshed_bindings.push(out.meta);
    outcome.replacement_pages.append(&mut out.pages);
    outcome.replacement_class_sidecars.append(&mut out.class_sidecars);
    outcome.replacement_label_sidecars.append(&mut out.label_sidecars);
    Ok(())
}
