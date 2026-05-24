//! Per-layer sidecar emission: evaluate class assignments against a page's
//! rows, emit label candidates, and write class / label / computed-attrs
//! sidecars to the store. Invoked by the page-flush phase after the page
//! artifact lands.

use bytes::Bytes;
use mars_artifact::{ArtifactKind, ArtifactWriter, LabelCandidate, compute_content_hash};
use mars_style::{Colour, FillSpec};
use mars_types::{Bbox, LayerSidecarEntry, LayerSidecarKind, PageEntry};
use rayon::prelude::*;

use crate::class_eval::{
    ClassPredicate, LabelSpec, RowAttrs, assign_class, class_predicate_from_plan, emit_label_candidate,
};
use crate::plan::{LayerPlan, LevelPlan};
use crate::{CompilerError, Deps};

use super::KeyedRow;

// below this row count the rayon spawn overhead dominates per-row class /
// polylabel work; stay sequential for small pages.
const PARALLEL_ROW_THRESHOLD: usize = 64;

// per-row class-eval output, accumulated in slot order before being merged
// into the layer-level vectors. polygon-anchor (polylabel) lives behind
// `label`, so this struct is the unit of work parallelism targets.
struct RowEvalOutput {
    assignment: Option<(u32, u16)>,
    computed_fill: Option<(u32, [u8; 4])>,
    label: Option<LabelCandidate>,
}

/// For each layer plan: evaluate class assignments against `rows`, emit a
/// label candidate per row whose attrs match, and write per-layer class /
/// label sidecars to the store.
#[allow(clippy::too_many_arguments)]
pub(super) async fn emit_layer_sidecars(
    deps: &Deps,
    level: &LevelPlan,
    page: &PageEntry,
    rows: &[KeyedRow],
    pruned: &[KeyedRow],
    layers: &[&LayerPlan],
    out_class: &mut Vec<LayerSidecarEntry>,
    out_label: &mut Vec<LayerSidecarEntry>,
    out_computed: &mut Vec<LayerSidecarEntry>,
) -> Result<(), CompilerError> {
    for layer in layers {
        let mut assignments: Vec<(u32, u16)> = Vec::with_capacity(rows.len());
        let mut labels: Vec<LabelCandidate> = Vec::new();
        // per-feature resolved computed fills for this layer, ascending by slot
        // (the loop walks `rows` in slot order so the natural push order
        // satisfies the codec's invariant). only one computed fill per slot is
        // permitted in v1; the helper `resolve_computed_fill` enforces it.
        let mut computed_fill: Vec<(u32, [u8; 4])> = Vec::new();
        let layer_has_computed_fill = layer
            .classes
            .iter()
            .any(|c| c.fill_passes.iter().any(|f| matches!(f, Some(FillSpec::Computed(_)))));

        let when_clauses: Vec<ClassPredicate> = layer
            .classes
            .iter()
            .map(|c| class_predicate_from_plan(&c.when, c.is_else))
            .collect();
        let LayerStyleRefs {
            style_refs_full,
            class_label_indices,
            layer_label_index,
        } = build_layer_style_refs(layer)?;

        let class_label_specs: Vec<Option<LabelSpec>> = layer
            .classes
            .iter()
            .zip(class_label_indices.iter())
            .map(|(class, idx)| {
                class.label.as_ref().zip(*idx).map(|(plan, style_ref_idx)| LabelSpec {
                    priority: plan.style.priority,
                    text: &plan.text,
                    placement: &plan.placement,
                    style_ref_idx,
                })
            })
            .collect();
        let layer_label_spec = layer
            .label
            .as_ref()
            .zip(layer_label_index)
            .map(|(l, style_ref_idx)| LabelSpec {
                priority: l.style.priority,
                text: &l.text,
                placement: &l.placement,
                style_ref_idx,
            });

        // class-overrides-layer: pick the per-class spec when set, else fall
        // back to the layer-level spec. classes without their own label and
        // no layer fallback contribute no label candidate.
        let label_spec_for = |class_idx: Option<u16>| -> Option<&LabelSpec> {
            if let Some(idx) = class_idx
                && let Some(Some(spec)) = class_label_specs.get(idx as usize)
            {
                return Some(spec);
            }
            layer_label_spec.as_ref()
        };

        // pre-flight slot bound: a u32 page index domain caps page rows, so
        // overflow can be detected once instead of per row inside the worker
        // closure (which has to return CompilerError).
        if u32::try_from(rows.len()).is_err() {
            return Err(CompilerError::InvariantViolation {
                what: "page slot overflow",
            });
        }

        let eval_row = |slot: usize, r: &KeyedRow| -> Result<RowEvalOutput, CompilerError> {
            let slot_u32 = slot as u32;
            let attrs = RowAttrs::new(r.attrs.as_ref());
            let class_idx = assign_class(&when_clauses, &attrs);
            let mut assignment = None;
            let mut computed_fill_out = None;
            if let Some(idx) = class_idx {
                assignment = Some((slot_u32, idx));
                if layer_has_computed_fill
                    && let Some(class) = layer.classes.get(idx as usize)
                    && let Some(rgba) = resolve_computed_fill(layer, class, &attrs, r.feature.user_id)?
                {
                    computed_fill_out = Some((slot_u32, rgba));
                }
            }
            let label = label_spec_for(class_idx).and_then(|spec| {
                emit_label_candidate(
                    &r.feature,
                    Some(slot_u32),
                    &attrs,
                    spec,
                    layer.label_survival,
                    level.label_min_priority,
                )
            });
            Ok(RowEvalOutput {
                assignment,
                computed_fill: computed_fill_out,
                label,
            })
        };

        // polylabel + computed-fill eval dominates per-row cost on polygon
        // layers; parallelise above the threshold. par_iter().collect()
        // preserves slot order so downstream merge is deterministic.
        let row_outputs: Vec<RowEvalOutput> = if rows.len() >= PARALLEL_ROW_THRESHOLD {
            rows.par_iter()
                .enumerate()
                .map(|(slot, r)| eval_row(slot, r))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            rows.iter()
                .enumerate()
                .map(|(slot, r)| eval_row(slot, r))
                .collect::<Result<Vec<_>, _>>()?
        };

        for out in row_outputs {
            if let Some(a) = out.assignment {
                assignments.push(a);
            }
            if let Some(cf) = out.computed_fill {
                computed_fill.push(cf);
            }
            if let Some(c) = out.label {
                labels.push(c);
            }
        }

        // β.3 invariant: when the binding hosts exactly one classed layer
        // (the typical fixture shape), every emitted geometry slot must
        // have a class assignment after β.2's drop-at-emit filter. shared-
        // binding pages legitimately leave per-layer sidecars sparse, so
        // they're exempt from the assertion.
        let classed_layers = layers.iter().filter(|l| !l.classes.is_empty()).count();
        if classed_layers == 1 && !layer.classes.is_empty() && assignments.len() != rows.len() {
            return Err(CompilerError::ClassGeometryMismatch {
                layer: layer.layer_id.as_str().to_owned(),
                page: page.key.page_id,
                geom: rows.len(),
                class: assignments.len(),
            });
        }

        // pruned features keep the Independent-survival contract: evaluate
        // their class too so per-class labels stick when the geometry was
        // dropped by the level's size filter.
        let eval_pruned = |r: &KeyedRow| -> Option<LabelCandidate> {
            let attrs = RowAttrs::new(r.attrs.as_ref());
            let class_idx = assign_class(&when_clauses, &attrs);
            label_spec_for(class_idx).and_then(|spec| {
                emit_label_candidate(
                    &r.feature,
                    None,
                    &attrs,
                    spec,
                    layer.label_survival,
                    level.label_min_priority,
                )
            })
        };
        if pruned.len() >= PARALLEL_ROW_THRESHOLD {
            labels.par_extend(pruned.par_iter().filter_map(eval_pruned));
        } else {
            labels.extend(pruned.iter().filter_map(eval_pruned));
        }

        let class_bytes = build_class_artifact(&assignments, &style_refs_full, page.spatial_bbox)?;
        let class_hash = compute_content_hash(&class_bytes);
        let class_size = class_bytes.len() as u64;
        let class_entry = LayerSidecarEntry {
            layer_id: layer.layer_id.clone(),
            page_key: page.key.clone(),
            content_hash: class_hash,
            size_bytes: class_size,
            kind: LayerSidecarKind::Class,
        };
        let class_obj = class_entry.object_key()?;
        deps.store.put(&class_obj, class_bytes).await?;
        out_class.push(class_entry);

        if !labels.is_empty() {
            // slotted entries first (ascending feature_idx), pruned at the tail.
            labels.sort_by_key(|c| (c.feature_idx.is_none(), c.feature_idx.unwrap_or(0)));
            let label_bytes = build_label_artifact(&labels, page.spatial_bbox)?;
            let label_hash = compute_content_hash(&label_bytes);
            let label_size = label_bytes.len() as u64;
            let label_entry = LayerSidecarEntry {
                layer_id: layer.layer_id.clone(),
                page_key: page.key.clone(),
                content_hash: label_hash,
                size_bytes: label_size,
                kind: LayerSidecarKind::Label,
            };
            let label_obj = label_entry.object_key()?;
            deps.store.put(&label_obj, label_bytes).await?;
            out_label.push(label_entry);
        }

        // emit a ComputedAttrs sidecar only when at least one feature on this
        // page resolved a computed fill. keeps literal-only layouts byte-
        // identical to pre-B2 artifacts.
        if !computed_fill.is_empty() {
            let bytes = build_computed_attrs_artifact(&computed_fill, page.spatial_bbox)?;
            let hash = compute_content_hash(&bytes);
            let size = bytes.len() as u64;
            let entry = LayerSidecarEntry {
                layer_id: layer.layer_id.clone(),
                page_key: page.key.clone(),
                content_hash: hash,
                size_bytes: size,
                kind: LayerSidecarKind::ComputedAttrs,
            };
            let obj = entry.object_key()?;
            deps.store.put(&obj, bytes).await?;
            out_computed.push(entry);
        }
    }
    Ok(())
}

/// Layout of the per-layer `style_refs` array published in the class sidecar.
/// Geometry style names come first (one per class, in class order); per-class
/// label style names follow (one slot per class that carries a CLASS-level
/// LABEL, in class order); finally the optional layer-level label style.
///
/// `class_label_indices[i]` is `Some(idx)` exactly when class i has a
/// per-class label; `idx` is the position of that class's label style in
/// `style_refs_full`. `layer_label_index` is `Some(idx)` exactly when the
/// layer carries a layer-level label.
struct LayerStyleRefs {
    style_refs_full: Vec<String>,
    class_label_indices: Vec<Option<u16>>,
    layer_label_index: Option<u16>,
}

fn build_layer_style_refs(layer: &LayerPlan) -> Result<LayerStyleRefs, CompilerError> {
    let mut style_refs_full: Vec<String> = layer.classes.iter().map(|c| c.style_ref.clone()).collect();
    let mut class_label_indices: Vec<Option<u16>> = Vec::with_capacity(layer.classes.len());
    for class in &layer.classes {
        match &class.label {
            Some(plan) => {
                let idx = u16::try_from(style_refs_full.len()).map_err(|_| CompilerError::InvariantViolation {
                    what: "per-class label style_ref_idx exceeds u16::MAX",
                })?;
                style_refs_full.push(plan.style_ref.clone());
                class_label_indices.push(Some(idx));
            }
            None => class_label_indices.push(None),
        }
    }
    let layer_label_index = match layer.label.as_ref() {
        Some(l) => {
            let idx = u16::try_from(style_refs_full.len()).map_err(|_| CompilerError::InvariantViolation {
                what: "layer label style_ref_idx exceeds u16::MAX (config validation should have rejected this)",
            })?;
            style_refs_full.push(l.style_ref.clone());
            Some(idx)
        }
        None => None,
    };
    Ok(LayerStyleRefs {
        style_refs_full,
        class_label_indices,
        layer_label_index,
    })
}

fn build_class_artifact(
    assignments: &[(u32, u16)],
    style_refs: &[String],
    page_bbox: Bbox,
) -> Result<Bytes, CompilerError> {
    let mut writer = ArtifactWriter::new(ArtifactKind::Layer);
    writer
        .add_class_assignment(assignments)
        .add_style_refs(style_refs)
        .set_bbox(page_bbox)
        .set_feature_count(assignments.len() as u64);
    writer.finish().map_err(CompilerError::from)
}

fn build_label_artifact(labels: &[LabelCandidate], page_bbox: Bbox) -> Result<Bytes, CompilerError> {
    let mut writer = ArtifactWriter::new(ArtifactKind::Layer);
    writer
        .add_label_candidates(labels)
        .set_bbox(page_bbox)
        .set_feature_count(labels.len() as u64);
    writer.finish().map_err(CompilerError::from)
}

fn build_computed_attrs_artifact(items: &[(u32, [u8; 4])], page_bbox: Bbox) -> Result<Bytes, CompilerError> {
    let mut writer = ArtifactWriter::new(ArtifactKind::Layer);
    writer
        .add_computed_fill(items)
        .set_bbox(page_bbox)
        .set_feature_count(items.len() as u64);
    writer.finish().map_err(CompilerError::from)
}

// evaluate at most one `FillSpec::Computed` pass on the class against the
// supplied row attrs and return the resolved rgba. multiple computed-fill
// passes on the same class trip `ComputedFillMultiPass` (deferred to B5).
fn resolve_computed_fill(
    layer: &LayerPlan,
    class: &crate::plan::ClassPlan,
    attrs: &RowAttrs<'_>,
    feature_id: u64,
) -> Result<Option<[u8; 4]>, CompilerError> {
    let mut found: Option<&mars_expr::ValueExpr> = None;
    for fill in class.fill_passes.iter().flatten() {
        if let FillSpec::Computed(expr) = fill {
            if found.is_some() {
                return Err(CompilerError::ComputedFillMultiPass {
                    layer: layer.layer_id.as_str().to_owned(),
                    class: class.name.clone(),
                });
            }
            found = Some(expr);
        }
    }
    let Some(expr) = found else { return Ok(None) };
    let literal = mars_expr::eval_value(expr, attrs).map_err(|source| CompilerError::ComputedFillEval {
        layer: layer.layer_id.as_str().to_owned(),
        class: class.name.clone(),
        feature_id,
        source,
    })?;
    let colour = literal_to_colour(literal).map_err(|detail| CompilerError::ComputedFillType {
        layer: layer.layer_id.as_str().to_owned(),
        class: class.name.clone(),
        feature_id,
        detail,
    })?;
    Ok(Some([colour.r, colour.g, colour.b, colour.a]))
}

// computed fills resolve to a literal; accept colour strings and reject
// non-string / unparseable values with a stable detail message so the typed
// CompilerError carries enough context for diagnostics.
fn literal_to_colour(lit: mars_expr::Literal) -> Result<Colour, String> {
    use std::str::FromStr;
    match lit {
        mars_expr::Literal::String(s) => Colour::from_str(&s).map_err(|e| format!("invalid colour `{s}`: {e}")),
        other => Err(format!("expected colour string, got {other:?}")),
    }
}

#[cfg(test)]
mod tests;
