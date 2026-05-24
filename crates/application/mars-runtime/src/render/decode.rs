//! "artifact bytes -> draw ops + class context" stage.
//!
//! opens the geometry artifact for a single page, runs the spatial-index
//! query, decodes geometries at the surviving slots, applies per-class scale
//! gating + style resolution, and emits `DrawOp`s. the resulting
//! `DecodedPage` also carries the `ClassResolver` and the per-slot
//! `rendered_slots` mask so the label pass can resolve style refs and
//! enforce FollowGeometry survival without reopening the artifact.
//!
//! the heavy decoded structures (`SpatialIndex`, per-slot `FeatureGeom`s,
//! `ClassResolver`, `ComputedAttrs`) sit behind a bounded LRU keyed by
//! `ContentHash` (see [`cache`]); warm-cache renders skip the per-page
//! `decode_one_geom` storm that used to dominate the decode stage.

mod cache;

use std::sync::Arc;

use bytes::Bytes;
use mars_artifact::{AttrValue, FeatureGeom};
use mars_expr::{AttributeAccess, Literal};
use mars_render_plan::RenderPlan;
use mars_render_port::DrawOp;
use mars_style::{Colour, FillPaint, FillSpec, Stylesheet};
use mars_types::{BindingMetadata, ContentHash, LayerId, PageEntry};

use crate::RuntimeError;

use super::project::{bbox_native, bbox_to_f32, feature_to_drawops, pixel_extent, project_paired_features};

pub(in crate::render) use cache::ClassResolver;

/// per-page render output. `rendered_slots[i]` is true when slot `i`'s
/// geometry survived the spatial-index hit-test for this page; the runtime
/// uses it as the FollowGeometry survival filter, defending the label path
/// against compiler drift between geometry and label sidecar. `class` is
/// hoisted alongside ops so the label pass can resolve style refs without
/// reopening the artifact.
pub(super) struct DecodedPage {
    pub(super) ops: Vec<DrawOp>,
    pub(super) rendered_slots: Vec<bool>,
    pub(super) class: Option<Arc<ClassResolver>>,
    /// features whose class chain resolved to no stylesheet entry. caller
    /// reports to the unstyled counter once per page so we don't pay metric
    /// overhead per slot on the hot path.
    pub(super) unstyled_count: u64,
}

/// minimal `AttributeAccess` over a decoded row. linear lookup; rows carry a
/// handful of columns in practice so a hashmap would just churn memory.
struct AttrRow {
    pairs: Vec<(String, AttrValue)>,
}

impl AttrRow {
    fn new(pairs: Vec<(String, AttrValue)>) -> Self {
        Self { pairs }
    }
}

impl AttributeAccess for AttrRow {
    fn get(&self, name: &str) -> Option<Literal> {
        self.pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }
}

/// content-hash-tagged sidecar input. the hash drives cache invalidation; the
/// bytes drive first-miss decode.
pub(super) type SidecarInput<'a> = (&'a ContentHash, Bytes);

#[allow(clippy::too_many_arguments)]
pub(super) fn decode_page_to_ops(
    bytes: Bytes,
    class_input: Option<SidecarInput<'_>>,
    computed_input: Option<SidecarInput<'_>>,
    page: &PageEntry,
    plan: &RenderPlan,
    binding: &BindingMetadata,
    layer_id: &LayerId,
    stylesheet: &Stylesheet,
    same_crs: bool,
    class_active: &[bool],
    denom: u64,
    metrics: &mars_observability::Metrics,
) -> Result<DecodedPage, RuntimeError> {
    let decoded = cache::get_or_decode_page(metrics, &page.content_hash, bytes)?;
    let page_feature_count = decoded.features.len();
    let class = match class_input {
        Some((hash, b)) => Some(cache::get_or_decode_class(metrics, hash, b, page_feature_count)?),
        None => None,
    };
    let computed = match computed_input {
        Some((hash, b)) => Some(cache::get_or_decode_computed(metrics, hash, b, page_feature_count)?),
        None => None,
    };
    if decoded.spatial.is_empty() {
        return Ok(DecodedPage {
            ops: Vec::new(),
            rendered_slots: Vec::new(),
            class,
            unstyled_count: 0,
        });
    }
    let qbb = bbox_native(plan.bbox, &plan.crs, &binding.native_crs)?;
    let qbb_f32 = bbox_to_f32(qbb);
    let mut slots: Vec<u32> = Vec::new();
    decoded.spatial.query(qbb_f32, &mut slots);
    if slots.is_empty() {
        // page bbox claimed intersection but the R-tree disagrees; bail out.
        let _ = page;
        return Ok(DecodedPage {
            ops: Vec::new(),
            rendered_slots: vec![false; page_feature_count],
            class,
            unstyled_count: 0,
        });
    }
    slots.sort_unstable();
    slots.dedup();
    let mut rendered_slots = vec![false; page_feature_count];
    for &s in &slots {
        let i = s as usize;
        if i < rendered_slots.len() {
            rendered_slots[i] = true;
        }
    }

    // resolve each surviving slot in O(1) against the cached per-slot
    // geometry table; pairs (slot, feature) so the class lookup below can
    // join.
    let mut paired: Vec<(u32, FeatureGeom)> = Vec::with_capacity(slots.len());
    for &slot in &slots {
        // spatial index promises in-range slots; this guard surfaces a
        // typed error if the artifact and index ever disagree.
        let i = slot as usize;
        if i >= page_feature_count {
            continue;
        }
        // clone is shallow over decoded geometries: GeomKind owns Vecs but
        // clone is the only way to extract from the shared Arc without
        // forcing project_paired_features through a borrow lifetime.
        paired.push((slot, decoded.features[i].clone()));
    }

    // attribute-driven style fields: open the attributes section once per page
    // when any pass on any class this layer routes through references a
    // column. mistakes here are cheap (we just skip the lookup); the gating
    // saves a section-open on the common static-only path. a per-request
    // FILTER also forces the section open: filter eval reads the row.
    let needs_attrs_style = stylesheet
        .geometry
        .values()
        .any(|passes| passes.iter().any(mars_style::Style::needs_attributes));
    let needs_attrs = needs_attrs_style || plan.overrides.filter.is_some();

    // per-request FILTER: drop slots whose attribute row does not satisfy
    // the predicate. runs pre-projection so we never pay reproj for features
    // we're about to discard. branch outside the loop on filter presence so
    // the static-style hot path pays nothing.
    if let Some(expr) = plan.overrides.filter.as_ref() {
        let reader = &decoded.reader;
        paired.retain(|(slot, _)| {
            let pairs = cache::attributes_for_slot(reader, *slot);
            let row = AttrRow::new(pairs);
            // 3vl: only an explicit `Bool(true)` keeps the slot; null /
            // unknown ident / type error all drop. matches sql `WHERE`
            // semantics under three-valued logic.
            matches!(mars_expr::eval(expr, &row), Ok(Literal::Bool(true)))
        });
        // sync rendered_slots: features filtered out must not satisfy the
        // FollowGeometry survival mask the label pass consults.
        let mut keep: Vec<bool> = vec![false; rendered_slots.len()];
        for (slot, _) in &paired {
            let i = *slot as usize;
            if i < keep.len() {
                keep[i] = true;
            }
        }
        for (i, k) in keep.iter().enumerate() {
            if !k && i < rendered_slots.len() {
                rendered_slots[i] = false;
            }
        }
        if paired.is_empty() {
            return Ok(DecodedPage {
                ops: Vec::new(),
                rendered_slots,
                class,
                unstyled_count: 0,
            });
        }
    }

    let projected = if same_crs {
        paired
    } else {
        project_paired_features(paired, &binding.native_crs, &plan.crs)?
    };
    let mut ops = Vec::with_capacity(projected.len());
    let mut unstyled_count: u64 = 0;
    for (slot, f) in projected {
        // per-class scale gate: a feature assigned to a class whose scale
        // window doesn't cover this denom is suppressed. clear it from
        // rendered_slots too so FollowGeometry-survival labels track the
        // suppression. matches MapServer CLASS MIN/MAXSCALEDENOM semantics.
        if let Some(idx) = class.as_ref().and_then(|c| c.class_idx_for(slot))
            && class_active.get(idx as usize).copied() == Some(false)
        {
            let i = slot as usize;
            if i < rendered_slots.len() {
                rendered_slots[i] = false;
            }
            continue;
        }
        let Some(name) = class.as_ref().and_then(|c| c.style_ref_for(slot)) else {
            // class chain didn't match this feature; drop it and let the
            // caller bump the unstyled counter once for the page.
            unstyled_count += 1;
            continue;
        };
        let Some(passes) = stylesheet.geometry.get(name).cloned() else {
            // class assignment names a stylesheet entry the runtime doesn't
            // know about: manifest/stylesheet drift, surface as a typed error.
            return Err(RuntimeError::StylesheetDrift {
                layer: layer_id.as_str().to_owned(),
                name: name.to_owned(),
            });
        };
        // pixel-bbox extent: shared across passes so we pay the geom walk
        // once. MINFEATURESIZE is computed lazily on demand.
        let mut extent_px: Option<f32> = None;
        // per-feature attribute row: decode lazily once when at least one
        // pass on this class needs it. cached for the rest of the passes on
        // this feature.
        let mut attr_row: Option<AttrRow> = None;
        let row_needs = passes.iter().any(mars_style::Style::needs_attributes);
        if needs_attrs && row_needs {
            let pairs = cache::attributes_for_slot(&decoded.reader, slot);
            if !pairs.is_empty() {
                attr_row = Some(AttrRow::new(pairs));
            }
        }
        // ordered multi-pass emit: one DrawOp per pass, declared order. each
        // pass resolves against the request denom before crossing the
        // renderer port - the renderer never sees `ScaledSize` directly.
        for pass in passes.iter() {
            if let Some(threshold) = pass.min_feature_size_px {
                let ext = *extent_px.get_or_insert_with(|| pixel_extent(&f.geom, plan.bbox, plan.width, plan.height));
                if ext < threshold {
                    continue;
                }
            }
            let mut resolved = match attr_row.as_ref() {
                Some(row) => pass.resolve_with_attrs(denom, row),
                None => pass.resolve(denom),
            };
            // substitute computed fills before the resolved style crosses the
            // render port. happy path: compiler baked an rgba per slot, swap
            // in `FillPaint::Solid`. miss: leave the `Computed` arm in place;
            // the renderer's defensive stub paints transparent so a stale or
            // partial sidecar never crashes the pipeline.
            if let Some(FillSpec::Computed(_)) = resolved.fill.as_ref()
                && let Some(rgba) = computed.as_ref().and_then(|c| c.fill_for(slot))
            {
                resolved.fill = Some(FillSpec::Literal(FillPaint::Solid(Colour::rgba(
                    rgba[0], rgba[1], rgba[2], rgba[3],
                ))));
            }
            let style = Arc::new(resolved);
            ops.extend(feature_to_drawops(&f.geom, plan.bbox, plan.width, plan.height, style));
        }
    }
    Ok(DecodedPage {
        ops,
        rendered_slots,
        class,
        unstyled_count,
    })
}

#[cfg(test)]
mod tests;
