//! GetFeatureInfo (GFI): point hit-test that returns per-layer feature
//! attributes.
//!
//! the request shape mirrors a render plan (same bbox, width, height, crs),
//! plus a pixel-space point. for each configured layer with
//! `enable_get_feature_info`, we resolve the same `(binding, level)` the
//! render path would, expand the click into a 1-pixel bbox in the binding's
//! native CRS, query the page R-tree, and look up attribute rows by
//! slot via [`mars_artifact::ArtifactReader::attributes_by_slot`].
//!
//! the hit set uses the spatial index's bbox criterion. point-in-polygon
//! refinement against decoded geometry is a follow-up; for v1 the bbox-only
//! result is consistent with the pixel-buffer the click already represents.

use bytes::Bytes;
use futures_util::StreamExt;
use mars_artifact::{ArtifactReader, AttrValue, GeometryPayload, SectionKind, SpatialIndex, decode_row};
use mars_config::{Layer, ServiceOp};
use mars_render_plan::RenderPlan;
use mars_types::{Bbox, BindingMetadata, FeatureId, FeatureIdKind, LayerId, PageEntry};

use crate::state::RuntimeState;
use crate::{Deps, RuntimeError};
use crate::{fetch::fetch_page, plan as planning};

/// one feature hit from a GFI request, scoped to the originating layer.
#[derive(Debug, Clone)]
pub struct LayerFeatureInfo {
    /// layer the feature belongs to.
    pub layer: LayerId,
    /// source-supplied identifier; non-unique (multiple substrate features
    /// with the same id may share a hit, eg. a row exploded into per-part
    /// features). resolved per-slot from the artifact's `FeatureIds`
    /// section.
    pub user_id: FeatureId,
    /// decoded attribute values keyed by configured attribute name. order
    /// matches the on-disk row codec; callers that need a specific shape
    /// should materialise into their own map.
    pub attrs: Vec<(String, AttrValue)>,
}

/// resolve a pixel-space click into the matching `(layer, feature)` set.
///
/// `point_px` is in render-target pixel coordinates (origin at top-left,
/// `+x` right, `+y` down - matching the pixmap layout). out-of-bounds
/// coordinates produce an empty result.
pub(crate) async fn get_feature_info(
    state: &RuntimeState,
    deps: &Deps,
    plan: &RenderPlan,
    point_px: (u32, u32),
) -> Result<Vec<LayerFeatureInfo>, RuntimeError> {
    let config = state.config_or_err()?;
    let page_fetch_concurrency = config.render.page_fetch_concurrency.max(1);
    let world = pixel_to_world(point_px, plan.bbox, plan.width, plan.height);
    let request_bbox = pixel_buffered_bbox(world, plan.bbox, plan.width, plan.height);

    let mut hits: Vec<LayerFeatureInfo> = Vec::new();
    for layer_id in &plan.layers {
        let layer_cfg = lookup_layer(config, layer_id)?;
        if !layer_cfg.permits_op(ServiceOp::WmsGetFeatureInfo) {
            continue;
        }
        let denom = crate::denom_from_plan(plan.bbox.width(), plan.width, plan.scale_pixel_size_m);
        let Some((binding_id, level)) =
            planning::pick_binding_and_level(layer_cfg, denom, plan.scale_pixel_size_m, state)
        else {
            continue;
        };
        let binding =
            state
                .index
                .binding(&state.manifest, &binding_id)
                .ok_or_else(|| RuntimeError::InvalidManifest {
                    reason: format!("gfi: binding `{binding_id}` not in manifest"),
                })?;
        let native_bbox = planning::reproject_viewport(request_bbox, &plan.crs, &binding.native_crs)?;
        let dim_tuple = planning::resolve_dim_tuple_for_layer(state, layer_id, &plan.overrides.dimensions)?;
        let pages = planning::resolve_pages(state, &binding_id, level, dim_tuple.hash(), native_bbox);
        if pages.is_empty() {
            continue;
        }
        let layer_hits =
            collect_layer_hits(deps, layer_id, binding, &pages, native_bbox, page_fetch_concurrency).await?;
        hits.extend(layer_hits);
    }
    Ok(hits)
}

async fn collect_layer_hits(
    deps: &Deps,
    layer_id: &LayerId,
    binding: &BindingMetadata,
    pages: &[&PageEntry],
    native_bbox: Bbox,
    page_fetch_concurrency: usize,
) -> Result<Vec<LayerFeatureInfo>, RuntimeError> {
    // ordered-and-bounded fan-out: fetch in input order so hit ordering
    // stays deterministic across cache/store latency variation.
    let entries: Vec<PageEntry> = pages.iter().map(|p| (*p).clone()).collect();
    let store = deps.store.clone();
    let cache = deps.cache.clone();
    let fetches = entries.into_iter().map(move |entry| {
        let store = store.clone();
        let cache = cache.clone();
        async move { fetch_page(&cache, &store, &entry).await.map(|b| (entry, b)) }
    });
    let mut stream = futures_util::stream::iter(fetches).buffered(page_fetch_concurrency);
    let mut out: Vec<LayerFeatureInfo> = Vec::new();
    let id_kind = binding.feature_id_kind;
    while let Some(res) = stream.next().await {
        let (_entry, bytes) = res?;
        let mut page_hits = decode_page_hits(bytes, layer_id, native_bbox, id_kind)?;
        out.append(&mut page_hits);
    }
    Ok(out)
}

fn decode_page_hits(
    bytes: Bytes,
    layer_id: &LayerId,
    native_bbox: Bbox,
    binding_id_kind: FeatureIdKind,
) -> Result<Vec<LayerFeatureInfo>, RuntimeError> {
    let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
    let spatial_bytes = reader.section(SectionKind::SpatialIndex).map_err(map_artifact_err)?;
    let idx = SpatialIndex::open(spatial_bytes).map_err(map_artifact_err)?;
    if idx.is_empty() {
        return Ok(Vec::new());
    }
    let qbb = bbox_to_f32(native_bbox);
    let mut slots: Vec<u32> = Vec::new();
    idx.query(qbb, &mut slots);
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    // resolve each surviving slot in O(1) against the fixed-stride feature
    // index. attributes are joined by slot (the substrate primary key);
    // FeatureId for display comes from the parallel FeatureIds section.
    let geom_bytes = reader.section(SectionKind::GeometryPayload).map_err(map_artifact_err)?;
    let mut sorted = slots;
    sorted.sort_unstable();
    sorted.dedup();
    let payload = GeometryPayload::open(&geom_bytes).map_err(map_artifact_err)?;
    let payload_count = payload.len();
    // missing section is an old-format page; surface FeatureId defaults that
    // match the binding's declared kind so callers see a stable shape.
    let ids = reader.feature_ids_section().ok();
    let mut hits: Vec<u32> = Vec::with_capacity(sorted.len());
    for &slot in &sorted {
        if (slot as usize) >= payload_count {
            continue;
        }
        // entry presence-check keeps malformed pages from leaking past gfi.
        payload.entry_at(slot).map_err(map_artifact_err)?;
        hits.push(slot);
    }

    let mut out: Vec<LayerFeatureInfo> = Vec::with_capacity(hits.len());
    for slot in hits {
        let user_id = match ids.as_ref() {
            Some(r) => r.feature_id_at(slot).map_err(map_artifact_err)?,
            None => default_feature_id(binding_id_kind),
        };
        match reader.attributes_by_slot(slot).map_err(map_artifact_err)? {
            Some(row_bytes) => {
                let attrs = decode_row(row_bytes).map_err(map_attr_err)?;
                out.push(LayerFeatureInfo {
                    layer: layer_id.clone(),
                    user_id,
                    attrs,
                });
            }
            None => {
                // attribute section missing the slot: feature was indexed
                // but its row was not written. surface as a hit with no
                // attrs.
                out.push(LayerFeatureInfo {
                    layer: layer_id.clone(),
                    user_id,
                    attrs: Vec::new(),
                });
            }
        }
    }
    Ok(out)
}

// placeholder id when the page predates the FeatureIds section. once the
// compiler always writes the section (commit 8) this branch becomes dead.
fn default_feature_id(kind: FeatureIdKind) -> FeatureId {
    match kind {
        FeatureIdKind::I64 => FeatureId::I64(0),
        FeatureIdKind::Uuid => FeatureId::Uuid(uuid::Uuid::nil()),
        FeatureIdKind::String => FeatureId::String(String::new()),
    }
}

fn pixel_to_world(point_px: (u32, u32), viewport: Bbox, w: u32, h: u32) -> (f64, f64) {
    let dx = viewport.width();
    let dy = viewport.height();
    if w == 0 || h == 0 || !dx.is_finite() || !dy.is_finite() {
        return (viewport.min_x, viewport.min_y);
    }
    let nx = f64::from(point_px.0) / f64::from(w);
    let ny = f64::from(point_px.1) / f64::from(h);
    let world_x = viewport.min_x + nx * dx;
    let world_y = viewport.min_y + (1.0 - ny) * dy;
    (world_x, world_y)
}

fn pixel_buffered_bbox(world: (f64, f64), viewport: Bbox, w: u32, h: u32) -> Bbox {
    let pixel_size_x = if w == 0 {
        viewport.width()
    } else {
        viewport.width() / f64::from(w)
    };
    let pixel_size_y = if h == 0 {
        viewport.height()
    } else {
        viewport.height() / f64::from(h)
    };
    let hx = pixel_size_x * 0.5;
    let hy = pixel_size_y * 0.5;
    Bbox::new(world.0 - hx, world.1 - hy, world.0 + hx, world.1 + hy)
}

fn lookup_layer<'c>(config: &'c mars_config::Config, layer_id: &LayerId) -> Result<&'c Layer, RuntimeError> {
    config
        .layers
        .iter()
        .find(|l| l.name == *layer_id)
        .ok_or_else(|| RuntimeError::LayerNotDefined {
            layer: layer_id.as_str().to_owned(),
        })
}

fn bbox_to_f32(b: Bbox) -> [f32; 4] {
    [b.min_x as f32, b.min_y as f32, b.max_x as f32, b.max_y as f32]
}

fn map_artifact_err(e: mars_artifact::ArtifactError) -> RuntimeError {
    RuntimeError::InvalidManifest {
        reason: format!("gfi: artifact decode error: {e}"),
    }
}

fn map_attr_err(e: mars_artifact::AttrError) -> RuntimeError {
    RuntimeError::InvalidManifest {
        reason: format!("gfi: attribute decode error: {e}"),
    }
}

#[cfg(test)]
mod tests;
