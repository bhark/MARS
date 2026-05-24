//! per-request render-plan resolution.
//!
//! pure functions over [`RuntimeState`] and a request descriptor; no I/O, no
//! `await` points. the orchestration in `Runtime::render` (D4) calls these to
//! pick `(binding_id, level)` per layer and then enumerate the candidate
//! page-entry slice that intersects the request viewport.

use std::collections::BTreeMap;

use mars_config::{Layer, ScaleWindow};
use mars_types::{
    Bbox, BindingId, DecimationLevel, DimensionName, DimensionTuple, DimensionTupleHash, DimensionValue,
    LayerDimensionMetadata, LayerId, LevelMetadata, PageEntry, ResolveMode,
};

use crate::RuntimeError;
use crate::state::RuntimeState;

/// fraction of a pixel below which a feature is not worth carrying through
/// the render pipeline. multiplied by the request's pixel-size-on-ground to
/// derive the "max acceptable `geometry_min_size_m`" cutoff during level
/// pick.
const PIXEL_SUBSAMPLE_K: f64 = 0.5;

/// pick the binding and decimation level for `layer` at `request_denom`.
///
/// `m_per_pixel` is the standardised pixel size the caller used to derive
/// `request_denom` - typically [`mars_render_plan::OGC_STANDARDIZED_PIXEL_SIZE_M`] or
/// the value implied by `service.scale_dpi`. Inverting it here keeps the
/// level-pick threshold consistent with the routing denom.
///
/// returns `None` when no binding's `ScaleWindow` covers the request denom,
/// when the matching binding is absent from the manifest, or when the
/// binding has no levels at all (which the compiler never emits - the
/// fallback level-0 plan always produces at least one entry).
#[must_use]
pub fn pick_binding_and_level(
    layer: &Layer,
    request_denom: u32,
    m_per_pixel: f64,
    state: &RuntimeState,
) -> Option<(BindingId, DecimationLevel)> {
    let pixel_size_m = pixel_size_at_denom(request_denom, m_per_pixel);
    for source in &layer.sources {
        if !scale_window_covers(source.scale.as_ref(), request_denom) {
            continue;
        }
        let Some(from) = (match &source.kind {
            mars_config::BindingKind::PostgisTable { from, .. } => Some(from.as_str()),
            mars_config::BindingKind::PostgisSql { .. } | mars_config::BindingKind::Vectorfile { .. } => None,
        }) else {
            // sql: / vectorfile bindings carry hash-derived ids the runtime
            // does not yet route at the manifest level. skip routing here so
            // the layer can still appear in capabilities while the snapshot
            // path catches up.
            continue;
        };
        let id = match BindingId::try_new(from) {
            Ok(id) => id,
            Err(_) => continue,
        };
        let Some(binding) = state.index.binding(&state.manifest, &id) else {
            continue;
        };
        let Some(level) = pick_level(&binding.levels, pixel_size_m) else {
            continue;
        };
        return Some((id, level));
    }
    None
}

/// enumerate the candidate page entries at `(binding_id, level, dim_hash)`
/// whose `spatial_bbox` intersects `viewport_native_crs`. the viewport is
/// assumed to already be expressed in the binding's native CRS; reprojection
/// happens in the caller (see [`reproject_viewport`]). dim-free callers pass
/// `DimensionTuple::empty().hash()` which selects the identity slice and
/// reproduces the pre-dimension lookup path byte-for-byte.
///
/// returns borrowed `&PageEntry` references into `state.manifest`. the
/// underlying slice is the contiguous run for `(binding_id, level, dim_hash)`
/// recorded in [`crate::PageIndex`]; the linear filter that follows is
/// bounded by that slice's length, not by the global `manifest.pages` size.
#[must_use]
pub fn resolve_pages<'m>(
    state: &'m RuntimeState,
    binding_id: &BindingId,
    level: DecimationLevel,
    dim_hash: DimensionTupleHash,
    viewport_native_crs: Bbox,
) -> Vec<&'m PageEntry> {
    state
        .index
        .page_slice(&state.manifest, binding_id, level, dim_hash)
        .iter()
        .filter(|p| bbox_intersects(p.spatial_bbox, viewport_native_crs))
        .collect()
}

/// resolve a request's per-axis dimension picks into the `DimensionTuple`
/// the page index uses as its bucket key. dim-free layers (no metadata) map
/// the empty request to `DimensionTuple::empty()`; layered layers walk every
/// declared axis, fall back to the declaration's `default` when the request
/// omitted it, and snap the value to an available bucket per the axis's
/// `ResolveMode`. unknown axes in `requested` are ignored - they belong to a
/// different layer, not this one.
pub fn resolve_dim_tuple_for_layer(
    state: &RuntimeState,
    layer: &LayerId,
    requested: &BTreeMap<DimensionName, DimensionValue>,
) -> Result<DimensionTuple, RuntimeError> {
    let Some(meta) = state.index.layer_dimensions(layer) else {
        // dim-free layer: identity tuple, same lookup path as pre-dimensions.
        return Ok(DimensionTuple::empty());
    };
    if meta.dimensions.is_empty() {
        return Ok(DimensionTuple::empty());
    }
    let mut pairs: Vec<(DimensionName, DimensionValue)> = Vec::with_capacity(meta.dimensions.len());
    for decl in &meta.dimensions {
        let requested_value = requested
            .get(&decl.name)
            .cloned()
            .unwrap_or_else(|| decl.default.clone());
        let resolved = resolve_one_axis(meta, &decl.name, &requested_value, decl.resolve)?;
        pairs.push((decl.name.clone(), resolved));
    }
    DimensionTuple::from_pairs(pairs).map_err(|e| RuntimeError::InvalidManifest {
        reason: format!("dimension tuple build failed: {e}"),
    })
}

fn resolve_one_axis(
    meta: &LayerDimensionMetadata,
    name: &DimensionName,
    requested: &DimensionValue,
    mode: ResolveMode,
) -> Result<DimensionValue, RuntimeError> {
    let buckets = meta.available_buckets.get(name);
    let not_available = || RuntimeError::DimensionNotAvailable {
        name: name.clone(),
        value: requested.clone(),
        available: buckets.map(|b| b.iter().cloned().collect()).unwrap_or_default(),
    };
    let buckets = buckets.ok_or_else(not_available)?;
    if buckets.is_empty() {
        return Err(not_available());
    }
    match mode {
        ResolveMode::Exact => {
            if buckets.contains(requested) {
                Ok(requested.clone())
            } else {
                Err(not_available())
            }
        }
        ResolveMode::Floor => buckets
            .range(..=requested.clone())
            .next_back()
            .cloned()
            .ok_or_else(not_available),
        ResolveMode::Nearest => {
            // O(log n): inspect at most the floor and the immediate ceiling
            // and pick the smaller distance. ties fall to the floor per the
            // documented contract.
            let floor = buckets.range(..=requested.clone()).next_back();
            let ceil = buckets.range(requested.clone()..).next();
            match (floor, ceil) {
                (Some(f), Some(c)) => {
                    let df = distance(requested, f);
                    let dc = distance(requested, c);
                    if dc < df { Ok(c.clone()) } else { Ok(f.clone()) }
                }
                (Some(f), None) => Ok(f.clone()),
                (None, Some(c)) => Ok(c.clone()),
                (None, None) => Err(not_available()),
            }
        }
    }
}

fn distance(a: &DimensionValue, b: &DimensionValue) -> f64 {
    match (a, b) {
        (DimensionValue::Instant(x), DimensionValue::Instant(y)) => ((x - y) as f64).abs(),
        (DimensionValue::Number(x), DimensionValue::Number(y)) => (x - y).abs(),
        // text axes have no metric; fall back to "different" = infinite so
        // exact wins and nearest degrades to floor.
        _ => {
            if a == b {
                0.0
            } else {
                f64::INFINITY
            }
        }
    }
}

/// reproject `viewport` from `from_crs` (the request CRS) into the binding's
/// native CRS. wraps the per-thread transformer cache in `mars-proj` and
/// surfaces the projection error as a [`RuntimeError`].
pub fn reproject_viewport(
    viewport: Bbox,
    from_crs: &mars_types::CrsCode,
    to_crs: &mars_types::CrsCode,
) -> Result<Bbox, RuntimeError> {
    if from_crs.as_str() == to_crs.as_str() {
        return Ok(viewport);
    }
    let xform = mars_proj::cached_transformer(from_crs, to_crs).map_err(map_proj_error)?;
    xform.transform_bbox(viewport).map_err(map_proj_error)
}

fn map_proj_error(e: mars_proj::ProjError) -> RuntimeError {
    RuntimeError::InvalidManifest {
        reason: format!("projection error: {e}"),
    }
}

fn pick_level(levels: &[LevelMetadata], pixel_size_m: f64) -> Option<DecimationLevel> {
    if levels.is_empty() {
        return None;
    }
    let threshold = pixel_size_m * PIXEL_SUBSAMPLE_K;
    // largest geometry_min_size_m still ≤ threshold; ties resolve to the higher
    // (more decimated) level number for determinism.
    let mut best: Option<&LevelMetadata> = None;
    for lm in levels {
        if lm.geometry_min_size_m.is_finite() && lm.geometry_min_size_m <= threshold {
            best = match best {
                None => Some(lm),
                Some(b)
                    if lm.geometry_min_size_m > b.geometry_min_size_m
                        || (lm.geometry_min_size_m == b.geometry_min_size_m && lm.level.get() > b.level.get()) =>
                {
                    Some(lm)
                }
                Some(b) => Some(b),
            };
        }
    }
    if let Some(b) = best {
        return Some(b.level);
    }
    // no level meets the cutoff → fall back to the finest level (smallest
    // geometry_min_size_m, breaking ties on lowest level number).
    levels
        .iter()
        .min_by(|a, b| {
            a.geometry_min_size_m
                .partial_cmp(&b.geometry_min_size_m)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.level.get().cmp(&b.level.get()))
        })
        .map(|lm| lm.level)
}

fn scale_window_covers(window: Option<&ScaleWindow>, denom: u32) -> bool {
    let Some(w) = window else { return true };
    let denom_u64 = u64::from(denom);
    if let Some(min) = w.min
        && denom_u64 < min
    {
        return false;
    }
    if let Some(max) = w.max
        && denom_u64 >= max
    {
        return false;
    }
    true
}

fn pixel_size_at_denom(denom: u32, m_per_pixel: f64) -> f64 {
    f64::from(denom) * m_per_pixel
}

fn bbox_intersects(a: Bbox, b: Bbox) -> bool {
    a.min_x <= b.max_x && a.max_x >= b.min_x && a.min_y <= b.max_y && a.max_y >= b.min_y
}

/// Compute the rendered image's denominator at the configured viewport.
/// Pure helper; exposed so the WMS / WMTS interface code can resolve
/// `<scaleHint>` style decisions without going through `Runtime`.
///
/// `m_per_pixel` is the standardised pixel size used to interpret the
/// denominator. Use [`mars_render_plan::OGC_STANDARDIZED_PIXEL_SIZE_M`] for OGC-pure
/// behaviour; pass the value derived from `service.scale_dpi` for parity
/// with deployments that pin a different DPI (typically 96).
#[must_use]
pub fn denom_from_plan(bbox_width: f64, width_px: u32, m_per_pixel: f64) -> u32 {
    if !bbox_width.is_finite() || bbox_width <= 0.0 || width_px == 0 || !m_per_pixel.is_finite() || m_per_pixel <= 0.0 {
        return u32::MAX;
    }
    let denom = bbox_width / (f64::from(width_px) * m_per_pixel);
    if !denom.is_finite() || denom < 0.0 || denom > f64::from(u32::MAX) {
        u32::MAX
    } else {
        denom as u32
    }
}

#[cfg(test)]
mod tests;
