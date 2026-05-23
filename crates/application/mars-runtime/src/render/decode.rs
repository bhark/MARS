//! "artifact bytes -> draw ops + class context" stage.
//!
//! opens the geometry artifact for a single page, runs the spatial-index
//! query, decodes geometries at the surviving slots, applies per-class scale
//! gating + style resolution, and emits `DrawOp`s. the resulting
//! `DecodedPage` also carries the `ClassResolver` and the per-slot
//! `rendered_slots` mask so the label pass can resolve style refs and
//! enforce FollowGeometry survival without reopening the artifact.

use std::sync::Arc;

use bytes::Bytes;
use mars_artifact::{
    ArtifactReader, AttrValue, FeatureGeom, GeometryPayload, SectionKind, SpatialIndex, decode_class_assignment,
    decode_computed_fill, decode_one_geom, decode_row, decode_style_refs,
};
use mars_expr::{AttributeAccess, Literal};
use mars_render_port::DrawOp;
use mars_style::{Colour, FillPaint, FillSpec, Stylesheet};
use mars_types::{BindingMetadata, LayerId, PageEntry};

use crate::{RenderPlan, RuntimeError};

use super::map_artifact_err;
use super::project::{bbox_native, bbox_to_f32, feature_to_drawop, pixel_extent, project_paired_features};

/// per-page render output. `rendered_slots[i]` is true when slot `i`'s
/// geometry survived the spatial-index hit-test for this page; the runtime
/// uses it as the FollowGeometry survival filter, defending the label path
/// against compiler drift between geometry and label sidecar. `class` is
/// hoisted alongside ops so the label pass can resolve style refs without
/// reopening the artifact.
pub(super) struct DecodedPage {
    pub(super) ops: Vec<DrawOp>,
    pub(super) rendered_slots: Vec<bool>,
    pub(super) class: Option<ClassResolver>,
    /// features whose class chain resolved to no stylesheet entry. caller
    /// reports to the unstyled counter once per page so we don't pay metric
    /// overhead per slot on the hot path.
    pub(super) unstyled_count: u64,
}

/// resolves `feature_idx -> Style` by direct slot indexing on a dense
/// `Vec<Option<u16>>`, then looking the class index up in the page-local
/// style_refs table to get a stylesheet entry name.
pub(super) struct ClassResolver {
    /// indexed by per-page slot; `None` when the slot has no class.
    by_slot: Vec<Option<u16>>,
    /// `class_index` indexes into this list to get a stylesheet ref name.
    style_refs: Vec<String>,
}

impl ClassResolver {
    fn open(bytes: Bytes, page_feature_count: usize) -> Result<Self, RuntimeError> {
        let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
        let class_bytes = reader.section(SectionKind::ClassAssignment).map_err(map_artifact_err)?;
        let style_refs_bytes = reader.section(SectionKind::StyleRefs).map_err(map_artifact_err)?;
        let assignments = decode_class_assignment(&class_bytes).map_err(map_artifact_err)?;
        let style_refs = decode_style_refs(&style_refs_bytes).map_err(map_artifact_err)?;
        let mut by_slot: Vec<Option<u16>> = vec![None; page_feature_count];
        for (slot, cls) in assignments {
            let s = slot as usize;
            if s < by_slot.len() {
                by_slot[s] = Some(cls);
            }
        }
        Ok(Self { by_slot, style_refs })
    }

    fn style_ref_for(&self, feature_idx: u32) -> Option<&str> {
        let cls = (*self.by_slot.get(feature_idx as usize)?)? as usize;
        self.style_refs.get(cls).map(String::as_str)
    }

    fn class_idx_for(&self, feature_idx: u32) -> Option<u16> {
        *self.by_slot.get(feature_idx as usize)?
    }

    pub(super) fn style_refs(&self) -> &[String] {
        &self.style_refs
    }
}

/// per-page computed-attr lookup: dense `Vec<Option<[u8; 4]>>` indexed by
/// page-local slot. populated from the `ComputedAttrs` section the compiler
/// emits when at least one class on the layer has a `FillSpec::Computed`
/// style. absent slots fall back to the renderer's defensive stub
/// (transparent solid) so a missing entry never crashes the pipeline.
struct ComputedAttrs {
    fill_by_slot: Vec<Option<[u8; 4]>>,
}

impl ComputedAttrs {
    fn open(bytes: Bytes, page_feature_count: usize) -> Result<Self, RuntimeError> {
        let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
        let section = reader.section(SectionKind::ComputedAttrs).map_err(map_artifact_err)?;
        let entries = decode_computed_fill(&section).map_err(map_artifact_err)?;
        let mut fill_by_slot: Vec<Option<[u8; 4]>> = vec![None; page_feature_count];
        for (slot, rgba) in entries {
            let i = slot as usize;
            if i < fill_by_slot.len() {
                fill_by_slot[i] = Some(rgba);
            }
        }
        Ok(Self { fill_by_slot })
    }

    fn fill_for(&self, slot: u32) -> Option<[u8; 4]> {
        *self.fill_by_slot.get(slot as usize)?
    }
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

#[allow(clippy::too_many_arguments)]
pub(super) fn decode_page_to_ops(
    bytes: Bytes,
    class_bytes: Option<Bytes>,
    computed_bytes: Option<Bytes>,
    page: &PageEntry,
    plan: &RenderPlan,
    binding: &BindingMetadata,
    layer_id: &LayerId,
    stylesheet: &Stylesheet,
    same_crs: bool,
    class_active: &[bool],
    denom: u64,
) -> Result<DecodedPage, RuntimeError> {
    let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
    let spatial_bytes = reader.section(SectionKind::SpatialIndex).map_err(map_artifact_err)?;
    let geom_bytes = reader.section(SectionKind::GeometryPayload).map_err(map_artifact_err)?;
    let idx = SpatialIndex::open(spatial_bytes).map_err(map_artifact_err)?;
    let page_feature_count = idx.len() as usize;
    let class = match class_bytes {
        Some(b) => Some(ClassResolver::open(b, page_feature_count)?),
        None => None,
    };
    let computed = match computed_bytes {
        Some(b) => Some(ComputedAttrs::open(b, page_feature_count)?),
        None => None,
    };
    if idx.is_empty() {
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
    idx.query(qbb_f32, &mut slots);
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

    // resolve each surviving slot in O(1) against the fixed-stride feature
    // index; pairs (slot, feature) so the class lookup below can join.
    // decode_geometry_at_slots loses slot identity, hence the direct lookup.
    let payload = GeometryPayload::open(&geom_bytes).map_err(map_artifact_err)?;
    let coord_area = payload.coord_area();
    let payload_count = payload.len();
    let mut paired: Vec<(u32, FeatureGeom)> = Vec::with_capacity(slots.len());
    for &slot in &slots {
        // spatial index promises in-range slots; this guard surfaces a
        // typed error if the artifact and index ever disagree.
        if (slot as usize) >= payload_count {
            continue;
        }
        let entry = payload.entry_at(slot).map_err(map_artifact_err)?;
        let geom = decode_one_geom(coord_area, &entry).map_err(map_artifact_err)?;
        paired.push((
            slot,
            FeatureGeom {
                // ids live in the FeatureIds section now; rendering does
                // not consult user_id, so 0 is the safe default.
                user_id: 0,
                bbox: entry.bbox,
                geom,
            },
        ));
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
    // Bytes -> &[u8] re-open: ArtifactReader is cheap and the bytes are mmap.
    let attrs_reader = if needs_attrs {
        Some(reader)
    } else {
        drop(reader);
        None
    };

    // per-request FILTER: drop slots whose attribute row does not satisfy
    // the predicate. runs pre-projection so we never pay reproj for features
    // we're about to discard. branch outside the loop on filter presence so
    // the static-style hot path pays nothing.
    if let Some(expr) = plan.overrides.filter.as_ref() {
        let reader_ref = attrs_reader.as_ref();
        paired.retain(|(slot, _)| {
            let pairs = match reader_ref.and_then(|r| r.attributes_by_slot(*slot).ok().flatten()) {
                Some(b) => decode_row(b).unwrap_or_default(),
                None => Vec::new(),
            };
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
        if row_needs
            && let Some(ref r) = attrs_reader
            && let Ok(Some(bytes)) = r.attributes_by_slot(slot)
            && let Ok(pairs) = decode_row(bytes)
        {
            attr_row = Some(AttrRow::new(pairs));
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
            if let Some(op) = feature_to_drawop(&f.geom, plan.bbox, plan.width, plan.height, style) {
                ops.push(op);
            }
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
