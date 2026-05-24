//! Phase 4 of the incremental cycle: per dirty page, decimate the
//! partitioned rows, filter unmatched ones, enforce the per-page
//! working-set ceiling, then flush_page + emit_layer_sidecars. empty pages
//! drop with all their class + label sidecars.

use std::collections::BTreeMap;

use mars_artifact::FeatureGeom;
use mars_types::{DecimationLevel, LayerSidecarEntry, PageId};

use crate::plan::{BindingPlan, LayerPlan};
use crate::{CompilerError, Deps};

use super::super::flush::{filter_unmatched_rows, flush_page};
use super::super::sidecars::emit_layer_sidecars;
use super::super::{KeyedRow, RebuildOutcome, enforce_page_budget};
use super::DirtyPagesByLevel;

#[allow(clippy::too_many_arguments)]
pub(super) async fn rebuild_page_set(
    deps: &Deps,
    binding_plan: &BindingPlan,
    layer_plans: &[&LayerPlan],
    dirty_pages_by_level: &DirtyPagesByLevel,
    mut partitioned: BTreeMap<(DecimationLevel, PageId), Vec<KeyedRow>>,
    working_set_bytes: u64,
    outcome: &mut RebuildOutcome,
) -> Result<(), CompilerError> {
    for level_plan in &binding_plan.levels {
        let Some(dirty_pages) = dirty_pages_by_level.get(&level_plan.level) else {
            continue;
        };
        for (page_id, _) in dirty_pages {
            let mut page_rows: Vec<KeyedRow> = Vec::new();
            let mut pruned_rows: Vec<KeyedRow> = Vec::new();
            let page_source = partitioned.remove(&(level_plan.level, *page_id)).unwrap_or_default();
            for r in page_source {
                if crate::decimate::passes_min_size(&r.feature, level_plan.geometry_min_size_m) {
                    page_rows.push(KeyedRow {
                        feature: FeatureGeom {
                            user_id: r.feature.user_id,
                            bbox: r.feature.bbox,
                            geom: crate::decimate::simplify(
                                &r.feature.geom,
                                level_plan.vertex_tolerance_m,
                                binding_plan.simplifier,
                            ),
                        },
                        feature_id: r.feature_id,
                        attrs: r.attrs,
                        geom_bytes_estimate: r.geom_bytes_estimate,
                        key: r.key,
                        row_fingerprint: r.row_fingerprint,
                    });
                } else {
                    pruned_rows.push(r);
                }
            }
            // page_rows must arrive in deterministic slot order: flush_page
            // walks the slice positionally and the position becomes the
            // substrate primary key. matches the bootstrap ordering.
            page_rows.sort_by(|a, b| {
                a.key
                    .cmp(&b.key)
                    .then_with(|| a.feature.user_id.cmp(&b.feature.user_id))
                    .then_with(|| a.row_fingerprint.cmp(&b.row_fingerprint))
            });
            // β.2: drop rows no layer's class chain matches before geometry
            // emit. metric is per-binding; per-layer bookkeeping is muddied
            // by shared bindings, binding is the right granularity.
            let (page_rows, dropped_unmatched) = filter_unmatched_rows(page_rows, layer_plans);
            if dropped_unmatched > 0 {
                deps.metrics
                    .inc_compiler_features_unmatched(binding_plan.binding_id.as_str(), dropped_unmatched);
            }
            // per-page working-set ceiling. checked over the leveled rows
            // that actually flow into flush_page; pruned rows live on the
            // pruned label sidecar tail and are intentionally excluded.
            enforce_page_budget(
                &page_rows,
                working_set_bytes,
                binding_plan.binding_id.as_str(),
                *page_id,
            )?;

            let page_key = mars_types::PageKey {
                binding_id: binding_plan.binding_id.clone(),
                level: level_plan.level,
                dim_tuple: mars_types::DimensionTuple::empty(),
                page_id: *page_id,
            };
            if page_rows.is_empty() {
                // no rendered geometry survives at this level for this page.
                // pruned-feature labels have nowhere to attach (no page key),
                // so the whole page including its label sidecars drops.
                outcome.dropped_pages.push(page_key.clone());
                for layer in layer_plans {
                    outcome
                        .dropped_class_sidecars
                        .push((layer.layer_id.clone(), page_key.clone()));
                    if layer.label.is_some() {
                        outcome
                            .dropped_label_sidecars
                            .push((layer.layer_id.clone(), page_key.clone()));
                    }
                    if layer.classes.iter().any(|c| {
                        c.fill_passes
                            .iter()
                            .any(|f| matches!(f, Some(mars_style::FillSpec::Computed(_))))
                    }) {
                        outcome
                            .dropped_computed_sidecars
                            .push((layer.layer_id.clone(), page_key.clone()));
                    }
                }
                continue;
            }
            // incremental rebuild stays dimension-free in this commit; full
            // dimension-aware incremental is a follow-up beyond A2.
            let page_entry = flush_page(
                deps,
                binding_plan,
                level_plan.level,
                &mars_types::DimensionTuple::empty(),
                *page_id,
                &page_rows,
            )
            .await?;
            let mut class_acc: Vec<LayerSidecarEntry> = Vec::new();
            let mut label_acc: Vec<LayerSidecarEntry> = Vec::new();
            let mut computed_acc: Vec<LayerSidecarEntry> = Vec::new();
            emit_layer_sidecars(
                deps,
                level_plan,
                &page_entry,
                &page_rows,
                &pruned_rows,
                layer_plans,
                &mut class_acc,
                &mut label_acc,
                &mut computed_acc,
            )
            .await?;
            outcome.replacement_pages.push(page_entry);
            outcome.replacement_class_sidecars.append(&mut class_acc);
            outcome.replacement_label_sidecars.append(&mut label_acc);
            outcome.replacement_computed_sidecars.append(&mut computed_acc);
        }
    }
    Ok(())
}
