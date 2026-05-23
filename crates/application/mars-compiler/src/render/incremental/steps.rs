//! Per-binding pipeline steps: assemble ranges, resolve member ids, fetch
//! keyed rows, partition rows into dirty pages.

use std::collections::{BTreeMap, BTreeSet};

use mars_source::{FeatureId, SourceBinding as PortBinding, SourceCollectionId};
use mars_types::{Bbox, BindingMetadata, DecimationLevel, HilbertKey, PageId};

use crate::incremental::BindingDirty;
use crate::plan::BindingPlan;
use crate::sidecar::SidecarReader;
use crate::{CompilerError, Deps};

use super::super::{KeyedRow, hydrate_keyed_rows};
use super::DirtyPagesByLevel;

// phase 1: union of dirty hilbert ranges across all dirty levels. lookup
// by `page_id` in the level's hilbert_range_table; the table is keyed by
// PageId, not by table-position (rebalance allocates fresh ids that no
// longer match position).
pub(super) fn assemble_dirty_ranges(
    prior_binding: &BindingMetadata,
    binding_dirty: &BindingDirty,
) -> Result<(Vec<(HilbertKey, HilbertKey)>, DirtyPagesByLevel), CompilerError> {
    let mut dirty_ranges: Vec<(HilbertKey, HilbertKey)> = Vec::new();
    let mut dirty_pages_by_level: DirtyPagesByLevel = BTreeMap::new();
    for (level, page_ids) in &binding_dirty.per_level {
        let level_meta =
            prior_binding
                .levels
                .iter()
                .find(|m| m.level == *level)
                .ok_or(CompilerError::InvariantViolation {
                    what: "rebuild: missing prior level metadata",
                })?;
        for page_id in page_ids {
            if let Some((lo, hi, _)) = level_meta
                .hilbert_range_table
                .iter()
                .find(|(_, _, id)| id == page_id)
                .copied()
            {
                let range = (lo, hi);
                dirty_ranges.push(range);
                dirty_pages_by_level.entry(*level).or_default().push((*page_id, range));
            }
        }
    }
    Ok((dirty_ranges, dirty_pages_by_level))
}

// phase 2: member feature ids = union of (sidecar entries in any dirty
// range) ∪ (observed ids from this cycle's events).
pub(super) fn resolve_member_ids(
    sidecar: Option<&SidecarReader<'_>>,
    dirty_ranges: &[(HilbertKey, HilbertKey)],
    observed: &BTreeSet<u64>,
) -> BTreeSet<u64> {
    let mut feature_ids: BTreeSet<u64> = BTreeSet::new();
    if let Some(sc) = sidecar {
        for id in sc.user_ids_in_ranges(dirty_ranges) {
            feature_ids.insert(id);
        }
    }
    for id in observed {
        feature_ids.insert(*id);
    }
    feature_ids
}

// phase 3: fetch the resolved feature ids from source as KeyedRows and
// tally how many times each user_id was returned. returned_counts feeds
// the sidecar refresh's bag semantics.
pub(super) async fn fetch_keyed_rows(
    deps: &Deps,
    binding_plan: &BindingPlan,
    feature_ids: &BTreeSet<u64>,
    combined_bbox: Bbox,
) -> Result<(Vec<KeyedRow>, BTreeMap<u64, u32>), CompilerError> {
    let port_binding = PortBinding::new(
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
    let ids: Vec<FeatureId> = feature_ids
        .iter()
        .map(|f| FeatureId::I64(i64::try_from(*f).unwrap_or(i64::MAX)))
        .collect();
    let source = deps.source_for(binding_plan)?;
    let stream = source.stream_rows_by_id(&port_binding, &ids).await?;
    let rows = hydrate_keyed_rows(stream, combined_bbox).await?;
    let mut returned_counts: BTreeMap<u64, u32> = BTreeMap::new();
    for r in &rows {
        *returned_counts.entry(r.feature.user_id).or_default() += 1;
    }
    Ok((rows, returned_counts))
}

// phase 3b: attribute each row to exactly one dirty page using the same
// placement rule the rest of the system trusts. boundary duplicates
// resolve to lowest PageId so a key lands in exactly one page.
pub(super) fn partition_rows_to_pages(
    prior_binding: &BindingMetadata,
    dirty_pages_by_level: &DirtyPagesByLevel,
    rows: &[KeyedRow],
) -> Result<BTreeMap<(DecimationLevel, PageId), Vec<KeyedRow>>, CompilerError> {
    let mut partitioned: BTreeMap<(DecimationLevel, PageId), Vec<KeyedRow>> = BTreeMap::new();
    for (level, dirty_pages) in dirty_pages_by_level {
        let level_meta =
            prior_binding
                .levels
                .iter()
                .find(|m| m.level == *level)
                .ok_or(CompilerError::InvariantViolation {
                    what: "rebuild: missing prior level metadata for partition",
                })?;
        let dirty_set: BTreeSet<PageId> = dirty_pages.iter().map(|(pid, _)| *pid).collect();
        for r in rows {
            let mut candidates = crate::incremental::pages_for_key(level_meta, r.key);
            candidates.retain(|pid| dirty_set.contains(pid));
            if candidates.is_empty() {
                continue;
            }
            candidates.sort_unstable();
            let page_id = candidates[0];
            partitioned.entry((*level, page_id)).or_default().push(r.clone());
        }
    }
    Ok(partitioned)
}
