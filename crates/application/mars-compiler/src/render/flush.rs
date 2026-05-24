//! Page-complete flush: encode an artifact, write it to the store, and emit
//! per-layer class / label sidecars. Shared by the unified pass-2 pipeline,
//! the incremental rebuild path, and the rebalance executor.

use bytes::Bytes;
use mars_artifact::{
    ArtifactKind, ArtifactWriter, AttrValue as ArtAttrValue, FeatureGeom, MAX_ROW_BYTES, SpatialIndexBuilder,
    compute_content_hash, encode_row,
};
use mars_types::{
    Bbox, DecimationLevel, DimensionTuple, FeatureId, HilbertKey, LayerSidecarEntry, PageEntry, PageId, PageKey,
};

use crate::class_eval::{ClassPredicate, RowAttrs, assign_class, class_predicate_from_plan};
use crate::external_sort::external_sort_page;
use crate::memory_governor::MemoryGovernor;
use crate::plan::{BindingPlan, LayerPlan};
use crate::{CompilerError, Deps};

use super::sidecars::emit_layer_sidecars;
use super::{KeyedRow, attr_value_to_artifact};

#[allow(clippy::too_many_arguments)]
pub(super) async fn flush_one_page(
    deps: &Deps,
    binding_plan: &BindingPlan,
    lvl_idx: usize,
    dim_tuple: &DimensionTuple,
    page_id: PageId,
    page_rows: Vec<KeyedRow>,
    pruned_rows: Vec<KeyedRow>,
    layer_plans: &[&LayerPlan],
    working_set_bytes: u64,
    spill_dir: &std::path::Path,
    governor: &MemoryGovernor,
    levels_pages: &mut [Vec<PageEntry>],
    class_sidecars: &mut Vec<LayerSidecarEntry>,
    label_sidecars: &mut Vec<LayerSidecarEntry>,
    computed_sidecars: &mut Vec<LayerSidecarEntry>,
) -> Result<(), CompilerError> {
    let level_plan = &binding_plan.levels[lvl_idx];
    // governor-bounded sort: in-memory fast path when the page footprint
    // fits the cap, chunked-spill k-way-merge slow path otherwise. byte-
    // identical output to today's `Vec::sort_by` either way.
    let page_rows = external_sort_page(page_rows, working_set_bytes, spill_dir, governor)?;
    // β.2: drop rows no layer's class chain matches before geometry emit.
    let (page_rows, dropped_unmatched) = filter_unmatched_rows(page_rows, layer_plans);
    if dropped_unmatched > 0 {
        deps.metrics
            .inc_compiler_features_unmatched(binding_plan.binding_id.as_str(), dropped_unmatched);
    }
    let _ = page_id;
    let _ = working_set_bytes;
    if page_rows.is_empty() {
        // pruned-only page: drop entirely, matches incremental contract.
        return Ok(());
    }
    let page_started = std::time::Instant::now();
    let row_count = page_rows.len();
    let entry = flush_page(deps, binding_plan, level_plan.level, dim_tuple, page_id, &page_rows).await?;
    emit_layer_sidecars(
        deps,
        level_plan,
        &entry,
        &page_rows,
        &pruned_rows,
        layer_plans,
        class_sidecars,
        label_sidecars,
        computed_sidecars,
    )
    .await?;
    tracing::info!(
        target: "mars_compiler::compile",
        binding = %binding_plan.binding_id,
        level = level_plan.level.get(),
        page_id = page_id.get(),
        rows = row_count,
        bytes = entry.size_bytes,
        elapsed_ms = page_started.elapsed().as_millis() as u64,
        "compile.page.flush",
    );
    levels_pages[lvl_idx].push(entry);
    Ok(())
}

/// Encode rows into a page artifact, write it to the object store, and
/// return the matching [`PageEntry`]. Rows arrive in deterministic slot
/// order; position becomes the substrate primary key.
pub(crate) async fn flush_page(
    deps: &Deps,
    binding: &BindingPlan,
    level: DecimationLevel,
    dim_tuple: &DimensionTuple,
    page_id: PageId,
    rows: &[KeyedRow],
) -> Result<PageEntry, CompilerError> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    let mut spatial_index = SpatialIndexBuilder::new(mars_artifact::DEFAULT_NODE_SIZE)?;
    let mut features: Vec<FeatureGeom> = Vec::with_capacity(rows.len());
    let mut attrs_pairs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(rows.len());
    let mut feature_ids: Vec<FeatureId> = Vec::with_capacity(rows.len());

    for (slot, r) in rows.iter().enumerate() {
        let bb = r.feature.bbox;
        let slot_u32 = u32::try_from(slot).map_err(|_| CompilerError::InvariantViolation {
            what: "page slot overflow",
        })?;
        spatial_index.add(slot_u32, bb);
        if (bb[0] as f64) < min_x {
            min_x = bb[0] as f64;
        }
        if (bb[1] as f64) < min_y {
            min_y = bb[1] as f64;
        }
        if (bb[2] as f64) > max_x {
            max_x = bb[2] as f64;
        }
        if (bb[3] as f64) > max_y {
            max_y = bb[3] as f64;
        }
        features.push(r.feature.clone());
        feature_ids.push(r.feature_id.clone());
        let pairs: Vec<(String, ArtAttrValue)> = r
            .attrs
            .iter()
            .map(|(k, v)| (k.clone(), attr_value_to_artifact(v)))
            .collect();
        let row_bytes = encode_row(&pairs)?;
        if row_bytes.len() > MAX_ROW_BYTES {
            return Err(CompilerError::RowAttributesTooLarge {
                feature_id: r.feature_id.clone(),
                bytes: row_bytes.len(),
                max: MAX_ROW_BYTES,
            });
        }
        attrs_pairs.push((slot_u32, row_bytes.to_vec()));
    }

    let page_bbox = Bbox::new(min_x, min_y, max_x, max_y);
    let spatial_index_bytes = spatial_index.finish()?;

    let mut writer = ArtifactWriter::new(ArtifactKind::Source);
    writer
        .add_spatial_index(spatial_index_bytes)
        .add_geometry_payload(features)
        .add_attributes(attrs_pairs)
        .add_feature_ids(binding.feature_id_kind, feature_ids)
        .set_bbox(page_bbox)
        .set_feature_count(rows.len() as u64);
    let artifact_bytes: Bytes = writer.finish()?;
    let hash = compute_content_hash(&artifact_bytes);

    let page_key = PageKey {
        binding_id: binding.binding_id.clone(),
        level,
        dim_tuple: dim_tuple.clone(),
        page_id,
    };
    let object_key = page_key.object_key(&hash)?;
    let size_bytes = artifact_bytes.len() as u64;
    deps.store.put(&object_key, artifact_bytes).await?;

    let hilbert_lo = rows.iter().map(|r| r.key).min().unwrap_or(HilbertKey::min());
    let hilbert_hi = rows.iter().map(|r| r.key).max().unwrap_or(HilbertKey::max());

    Ok(PageEntry {
        key: page_key,
        content_hash: hash,
        spatial_bbox: page_bbox,
        hilbert_range: (hilbert_lo, hilbert_hi),
        feature_count: rows.len() as u64,
        size_bytes,
    })
}

/// drop rows that no layer's class chain matches. a row is kept if at
/// least one layer either has no classes (label-only layers can't drop)
/// or matches via [`assign_class`]. keeps the geometry payload tight:
/// features that would silently drop at render time (counted in
/// `mars_render_feature_unstyled_total`) never reach the artifact.
///
/// returns `(kept, dropped_count)`. order of kept rows is preserved.
pub(crate) fn filter_unmatched_rows(rows: Vec<KeyedRow>, layers: &[&LayerPlan]) -> (Vec<KeyedRow>, u64) {
    if layers.is_empty() || layers.iter().any(|l| l.classes.is_empty()) {
        // a label-only layer (or no layers at all) cannot drop rows at this
        // pass: we have no class chain authoritative enough to decide. keep
        // everything; runtime stays defensive via the unstyled counter.
        return (rows, 0);
    }
    let per_layer: Vec<Vec<ClassPredicate>> = layers
        .iter()
        .map(|l| {
            l.classes
                .iter()
                .map(|c| class_predicate_from_plan(&c.when, c.is_else))
                .collect()
        })
        .collect();
    let mut dropped: u64 = 0;
    let kept: Vec<KeyedRow> = rows
        .into_iter()
        .filter(|r| {
            let attrs = RowAttrs::new(r.attrs.as_ref());
            let any_match = per_layer.iter().any(|wc| assign_class(wc, &attrs).is_some());
            if !any_match {
                dropped += 1;
            }
            any_match
        })
        .collect();
    (kept, dropped)
}

#[cfg(test)]
mod tests;
