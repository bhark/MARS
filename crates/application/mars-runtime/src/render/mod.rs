//! per-request render orchestration.
//!
//! pulls the threads of `state` (binding/level/page index), `plan` (level
//! pick and viewport intersection), and `fetch` (page bytes via the cache
//! port) together into the actual render pipeline that `Runtime::render`
//! exposes. features whose class chain resolves to no stylesheet entry are
//! dropped (counted via `mars_render_feature_unstyled_total`); a class that
//! names a missing stylesheet entry surfaces as `RuntimeError::StylesheetDrift`.
//!
//! tracing target: `mars_runtime::render`. spans: `render.plan`,
//! `render.layer`, `render.layer.fetch`, `render.layer.decode`,
//! `render.collide`, `render.paint`, `render.encode`. enable with
//! `RUST_LOG=mars_runtime::render=info`.

mod decode;
// `pub(crate)` so the `bench-internals` feature can re-export the collision
// API. without the feature this is effectively private (parent `render`
// module is itself `mod`, not `pub mod`).
pub(crate) mod label;
mod marker;
mod project;
mod raster;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use mars_config::{Layer, ScaleWindow};
use mars_observability::Metrics;
use mars_render_port::{Canvas, DrawOp, Encoder, Pixmap, RenderError, Renderer};
use mars_style::{LabelSurvival, LayerGeomKind, Placement, default_placement};
use mars_types::{BindingMetadata, ImageFormat, LayerId, PageEntry};
use tracing::{Instrument, Span, info_span};

use crate::state::RuntimeState;
use crate::{Deps, RenderPlan, RuntimeError};
use crate::{fetch::fetch_page, fetch::fetch_sidecar, plan as planning};

use decode::{DecodedPage, decode_page_to_ops};
use label::{PreparedLabel, collide_and_emit_labels, prepare_labels};

/// drive one render plan end-to-end. produces encoded image bytes ready to
/// hand back to the WMS / WMTS interface. paint+encode are CPU-bound; they
/// run on the configured rayon pool so the tokio worker that owns this
/// future stays free for other I/O while the rasteriser does its work.
pub(crate) async fn render_plan(state: &RuntimeState, deps: &Deps, plan: &RenderPlan) -> Result<Vec<u8>, RuntimeError> {
    let span = render_plan_span(plan);
    async move {
        deps.metrics.observe_render_layers_per_request(plan.layers.len());
        let (canvas, all_ops) = assemble_all_ops(state, deps, plan).await?;
        let bytes = paint_and_encode_on_pool(deps, canvas, all_ops, plan.format, plan.overrides.buffer_px).await?;
        deps.metrics
            .observe_render_response_bytes(plan.format.metric_label(), bytes.len());
        Ok(bytes)
    }
    .instrument(span)
    .await
}

/// like [`render_plan`] but also surfaces the assembled `Vec<DrawOp>` and
/// canvas alongside the encoded bytes. enables the bench harness to capture
/// a real workload once and then replay paint+encode without re-running the
/// fetch+decode stages. feature-gated so production never compiles it.
#[cfg(feature = "bench-internals")]
pub(crate) async fn render_plan_capture(
    state: &RuntimeState,
    deps: &Deps,
    plan: &RenderPlan,
) -> Result<(Vec<u8>, Canvas, Vec<DrawOp>), RuntimeError> {
    let span = render_plan_span(plan);
    async move {
        deps.metrics.observe_render_layers_per_request(plan.layers.len());
        let (canvas, all_ops) = assemble_all_ops(state, deps, plan).await?;
        // capture path: paint+encode inline so we get the bytes back together
        // with the ops. avoiding the pool keeps the capture deterministic and
        // sidesteps the oneshot await for what is a one-shot warmup call.
        let bytes = paint_and_encode(deps, canvas, &all_ops, plan.format)?;
        deps.metrics
            .observe_render_response_bytes(plan.format.metric_label(), bytes.len());
        Ok((bytes, canvas, all_ops))
    }
    .instrument(span)
    .await
}

/// dispatch paint+encode to the rayon render pool and await the result via a
/// oneshot. moves `ops` (owned) into the rayon task so no borrow escapes the
/// tokio future. the tokio task is suspended while paint runs; tokio workers
/// are free for other requests, which is the entire point of T2.1.
async fn paint_and_encode_on_pool(
    deps: &Deps,
    canvas: Canvas,
    ops: Vec<DrawOp>,
    format: ImageFormat,
    buffer_px: u32,
) -> Result<Vec<u8>, RuntimeError> {
    let renderer = deps.renderer.clone();
    let encoder = deps.encoder.clone();
    let metrics = deps.metrics.clone();
    let pool = deps.render_pool.clone();
    // forward the current tracing context. capture the parent span AND the
    // active dispatcher so render.paint / render.encode events emitted from a
    // rayon worker still nest under the originating render.plan and reach
    // whichever subscriber is set on the calling thread (incl. thread-local
    // dispatchers used in tests).
    let parent = Span::current();
    let dispatch = tracing::dispatcher::get_default(|d| d.clone());
    // bench-only: forward the tokio task-local bench case across the rayon
    // boundary so paint/encode observations attribute to the right case. a
    // no-op (None) under the production feature set.
    #[cfg(feature = "bench-internals")]
    let bench_case = mars_observability::bench_case::current();
    let (tx, rx) = tokio::sync::oneshot::channel();
    pool.spawn(move || {
        let _g_dispatch = tracing::dispatcher::set_default(&dispatch);
        let _g_span = parent.enter();
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(bench_case.clone());
        let result = paint_and_encode_inner(
            renderer.as_ref(),
            encoder.as_ref(),
            &metrics,
            canvas,
            &ops,
            format,
            buffer_px,
        );
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(None);
        let _ = tx.send(result);
    });
    rx.await.map_err(|_| {
        RuntimeError::Render(RenderError::Backend(
            "render pool dropped paint task before completion".into(),
        ))
    })?
}

fn render_plan_span(plan: &RenderPlan) -> tracing::Span {
    info_span!(
        "render.plan",
        width = plan.width,
        height = plan.height,
        layers = plan.layers.len(),
    )
}

/// fetch+decode every layer the plan asks for, fan out per-layer work via
/// FuturesUnordered, then collide labels and return the canvas + final
/// op stream. observes COLLIDE on `deps.metrics`.
async fn assemble_all_ops(
    state: &RuntimeState,
    deps: &Deps,
    plan: &RenderPlan,
) -> Result<(Canvas, Vec<DrawOp>), RuntimeError> {
    let config = state.config_or_err()?;
    let page_fetch_concurrency = config.render.page_fetch_concurrency.max(1);
    let canvas = Canvas {
        width: plan.width,
        height: plan.height,
        background: plan.overrides.background,
    };
    // ζ.1: overlap per-layer work via FuturesUnordered, then reassemble in
    // plan order so z-stacking and label collision priority stay
    // deterministic regardless of completion order.
    let mut futs: FuturesUnordered<_> = plan
        .layers
        .iter()
        .enumerate()
        .map(|(idx, layer_id)| render_one_layer(idx, layer_id, state, deps, plan, config, page_fetch_concurrency))
        .collect();
    let mut slots: Vec<Option<LayerOutput>> = (0..plan.layers.len()).map(|_| None).collect();
    while let Some(res) = futs.next().await {
        let (idx, out) = res?;
        slots[idx] = out;
    }
    drop(futs);

    let mut all_ops: Vec<DrawOp> = Vec::new();
    let mut all_labels: Vec<PreparedLabel> = Vec::new();
    let mut total_pages: usize = 0;
    for slot in slots.into_iter().flatten() {
        total_pages += slot.pages;
        all_ops.extend(slot.ops);
        all_labels.extend(slot.labels);
    }
    deps.metrics.observe_render_pages_per_request(total_pages);

    // greedy collision over the accumulated label set: sort by priority
    // descending, place survivors that don't collide with already-placed
    // labels' approximate text bbox.
    let collide_started = std::time::Instant::now();
    let label_ops = info_span!("render.collide", n = all_labels.len())
        .in_scope(|| collide_and_emit_labels(all_labels, plan.width, plan.height));
    deps.metrics
        .observe_render_stage(mars_observability::render_stage::COLLIDE, collide_started.elapsed());
    all_ops.extend(label_ops);

    Ok((canvas, all_ops))
}

/// paint `ops` onto `canvas` and encode the result. observes PAINT + ENCODE
/// on `deps.metrics`. used by the bench harness in renderer-only mode and by
/// the capture path; production [`render_plan`] dispatches through the
/// rayon pool via [`paint_and_encode_on_pool`].
#[cfg(feature = "bench-internals")]
pub(crate) fn paint_and_encode(
    deps: &Deps,
    canvas: Canvas,
    ops: &[DrawOp],
    format: ImageFormat,
) -> Result<Vec<u8>, RuntimeError> {
    paint_and_encode_inner(
        deps.renderer.as_ref(),
        deps.encoder.as_ref(),
        &deps.metrics,
        canvas,
        ops,
        format,
        0,
    )
}

/// stage-instrumented paint+encode core. takes the deps unpacked so the
/// rayon path can `move` cheaply-cloneable handles into the spawned closure
/// without dragging the full `Deps` struct across the thread boundary.
fn paint_and_encode_inner(
    renderer: &dyn Renderer,
    encoder: &dyn Encoder,
    metrics: &Metrics,
    canvas: Canvas,
    ops: &[DrawOp],
    format: ImageFormat,
    buffer_px: u32,
) -> Result<Vec<u8>, RuntimeError> {
    let paint_started = std::time::Instant::now();
    let pixmap = info_span!("render.paint", ops = ops.len()).in_scope(|| renderer.render(canvas, ops))?;
    metrics.observe_render_stage(mars_observability::render_stage::PAINT, paint_started.elapsed());
    let pixmap = crop_buffer(pixmap, buffer_px);
    let encode_started = std::time::Instant::now();
    let bytes = info_span!("render.encode", format = ?format).in_scope(|| encoder.encode(&pixmap, format))?;
    metrics.observe_render_encode(format.metric_label(), encode_started.elapsed());
    Ok(bytes)
}

/// crop the WMS BUFFER gutter off a rendered pixmap. zero-buffer fast path
/// returns the input unchanged. for `buffer_px > 0` we allocate one inner
/// buffer and copy row-by-row from the inflated source (a single per-row
/// memcpy, no full pixmap clone); cheaper than two pixmap allocations.
fn crop_buffer(pixmap: Pixmap, buffer_px: u32) -> Pixmap {
    if buffer_px == 0 {
        return pixmap;
    }
    let b = buffer_px as usize;
    let src_w = pixmap.width as usize;
    let src_h = pixmap.height as usize;
    // tiny-skia paints into `src`, prepare expanded dst dims by stripping
    // 2*b from each axis. malformed input (buffer too large) collapses to
    // an empty pixmap with width 0 / height 0; callers should validate
    // upstream.
    let dst_w = src_w.saturating_sub(2 * b);
    let dst_h = src_h.saturating_sub(2 * b);
    let mut buf = Vec::with_capacity(dst_w * dst_h * 4);
    let src = &pixmap.premultiplied_rgba;
    for row in 0..dst_h {
        let src_row = (row + b) * src_w * 4 + b * 4;
        buf.extend_from_slice(&src[src_row..src_row + dst_w * 4]);
    }
    Pixmap {
        width: dst_w as u32,
        height: dst_h as u32,
        premultiplied_rgba: buf,
    }
}

/// bench-only re-export. `bench_internals::paint_and_encode` resolves to this
/// shim, which forwards to the crate-private impl above. without the feature
/// the symbol simply doesn't exist; with the feature it surfaces the existing
/// stage-instrumented code path so the bench can drive paint+encode directly.
#[cfg(feature = "bench-internals")]
pub fn paint_and_encode_for_bench(
    deps: &Deps,
    canvas: Canvas,
    ops: &[DrawOp],
    format: ImageFormat,
) -> Result<Vec<u8>, RuntimeError> {
    paint_and_encode(deps, canvas, ops, format)
}

/// drive a single layer's pipeline (binding pick -> page resolve -> page
/// fetch+decode). returns `(idx, None)` when the layer has no binding for
/// this scale or no pages intersect the viewport. instrumented with the
/// per-layer `render.layer` span so concurrent layers produce overlapping
/// span entries when ζ.1's FuturesUnordered drives them.
async fn render_one_layer(
    idx: usize,
    layer_id: &LayerId,
    state: &RuntimeState,
    deps: &Deps,
    plan: &RenderPlan,
    config: &mars_config::Config,
    page_fetch_concurrency: usize,
) -> Result<(usize, Option<LayerOutput>), RuntimeError> {
    let layer_span = info_span!("render.layer", name = %layer_id);
    async move {
        let layer_cfg = lookup_layer(config, layer_id)?;
        if matches!(
            mars_style::LayerKind::parse(layer_cfg.kind.as_str()),
            Some(mars_style::LayerKind::Raster)
        ) {
            let (ops, pages) = raster::render_raster_layer(state, deps, plan, layer_id, page_fetch_concurrency).await?;
            if ops.is_empty() {
                return Ok((idx, None));
            }
            return Ok((
                idx,
                Some(LayerOutput {
                    ops,
                    labels: Vec::new(),
                    pages,
                }),
            ));
        }
        let denom = crate::denom_from_plan(plan.bbox.width(), plan.width, plan.scale_pixel_size_m);
        let Some((binding_id, level)) =
            planning::pick_binding_and_level(layer_cfg, denom, plan.scale_pixel_size_m, state)
        else {
            return Ok::<(usize, Option<LayerOutput>), RuntimeError>((idx, None));
        };
        // per-class scale gating: classes with a `scale:` window only fire when
        // the request denom falls inside it. None means always-on. precompute
        // once per layer; the page loop reuses the mask via class_idx. when
        // STYLES picks a specific class by name, the mask collapses to that
        // single class.
        let chosen_style = plan.overrides.styles.get(idx).and_then(|s| s.as_deref());
        let class_active = class_active_mask(layer_cfg, denom, chosen_style);
        let binding =
            state
                .index
                .binding(&state.manifest, &binding_id)
                .ok_or_else(|| RuntimeError::InvalidManifest {
                    reason: format!(
                        "selected binding `{binding_id}` for layer `{layer}` is not in manifest",
                        layer = layer_id
                    ),
                })?;
        let native_viewport = planning::reproject_viewport(plan.bbox, &plan.crs, &binding.native_crs)?;
        let dim_tuple = planning::resolve_dim_tuple_for_layer(state, layer_id, &plan.overrides.dimensions)?;
        let pages = planning::resolve_pages(state, &binding_id, level, dim_tuple.hash(), native_viewport);
        if pages.is_empty() {
            return Ok((idx, None));
        }
        let placement = resolve_layer_placement(layer_cfg);
        let out = render_layer_pages(
            deps,
            state,
            LayerRenderContext {
                layer_id,
                binding,
                label_survival: layer_cfg.label_survival,
                placement: &placement,
                class_active: &class_active,
                denom,
            },
            &pages,
            plan,
            deps.renderer.as_ref(),
            page_fetch_concurrency,
        )
        .await?;
        Ok((idx, Some(out)))
    }
    .instrument(layer_span)
    .await
}

/// resolve a layer's label placement: explicit when set, otherwise the
/// geometry-kind default. unknown geometry kinds fall through to
/// `Placement::Point` so we never panic on misconfigured config.
fn resolve_layer_placement(layer: &Layer) -> Placement {
    if let Some(p) = layer.label.as_ref().and_then(|l| l.placement.clone()) {
        return p;
    }
    match LayerGeomKind::parse(&layer.kind) {
        Some(k) => default_placement(k),
        None => Placement::Point,
    }
}

/// per-class active mask at a given request denom. an entry is `true` when
/// the class either has no `scale:` window or its half-open `[min, max)`
/// covers `denom`. mirrors MapServer CLASS MIN/MAXSCALEDENOM semantics.
/// `chosen_style` (when `Some`) further restricts the mask to the class
/// whose `name` matches; unknown names are rejected upstream in the WMS
/// resolve layer so this filter never silently drops everything.
fn class_active_mask(layer: &Layer, denom: u32, chosen_style: Option<&str>) -> Vec<bool> {
    layer
        .classes
        .iter()
        .map(|c| {
            let scale_ok = c.scale.as_ref().is_none_or(|s| scale_window_contains(s, denom));
            let name_ok = chosen_style.is_none_or(|n| c.name == n);
            scale_ok && name_ok
        })
        .collect()
}

fn scale_window_contains(s: &ScaleWindow, denom: u32) -> bool {
    let d = u64::from(denom);
    s.min.is_none_or(|m| d >= m) && s.max.is_none_or(|m| d < m)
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

struct LayerOutput {
    ops: Vec<DrawOp>,
    labels: Vec<PreparedLabel>,
    /// pages requested for this layer (raster tiles or vector pages).
    /// summed across layers to populate
    /// `mars_render_pages_per_request`.
    pages: usize,
}

/// Borrows that describe one resolved layer for the current render:
/// identity (`layer_id`), the chosen binding metadata, label/placement
/// behaviour, the per-class scale-gating mask, and the request denom.
/// Holds borrows for everything heap-sized; field-by-field destructure
/// inside the function so individual fields can be captured into the
/// per-page fetch closures without lifetime gymnastics.
struct LayerRenderContext<'a> {
    layer_id: &'a LayerId,
    binding: &'a BindingMetadata,
    label_survival: LabelSurvival,
    placement: &'a Placement,
    class_active: &'a [bool],
    denom: u32,
}

async fn render_layer_pages(
    deps: &Deps,
    state: &RuntimeState,
    ctx: LayerRenderContext<'_>,
    pages: &[&PageEntry],
    plan: &RenderPlan,
    renderer: &dyn Renderer,
    page_fetch_concurrency: usize,
) -> Result<LayerOutput, RuntimeError> {
    let LayerRenderContext {
        layer_id,
        binding,
        label_survival,
        placement,
        class_active,
        denom,
    } = ctx;
    // ordered-and-bounded fan-out: fetch up to `page_fetch_concurrency`
    // pages in parallel but emit in input (page-key) order so draw-op
    // sequencing and equal-priority label collisions stay deterministic.
    // materialise per-page contexts up-front so the futures own all their
    // captures and don't borrow into the input slice.
    let contexts: Vec<_> = pages
        .iter()
        .map(|page| {
            let entry = (*page).clone();
            let class_entry = state
                .index
                .class_sidecar(&state.manifest, layer_id, &entry.key)
                .cloned();
            let label_entry = state
                .index
                .label_sidecar(&state.manifest, layer_id, &entry.key)
                .cloned();
            let computed_entry = state
                .index
                .computed_sidecar(&state.manifest, layer_id, &entry.key)
                .cloned();
            (entry, class_entry, label_entry, computed_entry)
        })
        .collect();
    let store = deps.store.clone();
    let cache = deps.cache.clone();
    let metrics = deps.metrics.clone();
    let fetches = contexts
        .into_iter()
        .map(move |(entry, class_entry, label_entry, computed_entry)| {
            let store = store.clone();
            let cache = cache.clone();
            let metrics = metrics.clone();
            let fetch_span = info_span!(
                "render.layer.fetch",
                name = %layer_id,
                page = %entry.key.page_id,
            );
            async move {
                let fetch_started = std::time::Instant::now();
                let page_bytes = fetch_page(&cache, &store, &entry).await?;
                let class_bytes = match &class_entry {
                    Some(e) => Some(fetch_sidecar(&cache, &store, e).await?),
                    None => None,
                };
                let label_bytes = match &label_entry {
                    Some(e) => Some(fetch_sidecar(&cache, &store, e).await?),
                    None => None,
                };
                let computed_bytes = match &computed_entry {
                    Some(e) => Some(fetch_sidecar(&cache, &store, e).await?),
                    None => None,
                };
                metrics.observe_render_stage(mars_observability::render_stage::FETCH, fetch_started.elapsed());
                Ok::<_, RuntimeError>((entry, page_bytes, class_bytes, label_bytes, computed_bytes))
            }
            .instrument(fetch_span)
        });
    let mut stream = futures_util::stream::iter(fetches).buffered(page_fetch_concurrency);

    let mut out = LayerOutput {
        ops: Vec::new(),
        labels: Vec::new(),
        pages: pages.len(),
    };
    let same_crs = binding.native_crs.as_str() == plan.crs.as_str();
    while let Some(res) = stream.next().await {
        let (entry, page_bytes, class_bytes, label_bytes, computed_bytes) = res?;
        let decode_span = info_span!(
            "render.layer.decode",
            name = %layer_id,
            page = %entry.key.page_id,
        );
        let _decode_enter = decode_span.enter();
        let decode_started = std::time::Instant::now();
        let DecodedPage {
            ops: mut page_ops,
            rendered_slots,
            class,
            unstyled_count,
        } = decode_page_to_ops(
            page_bytes,
            class_bytes,
            computed_bytes,
            &entry,
            plan,
            binding,
            layer_id,
            &state.stylesheet,
            same_crs,
            class_active,
            u64::from(denom),
        )?;
        deps.metrics
            .observe_render_stage(mars_observability::render_stage::DECODE, decode_started.elapsed());
        if unstyled_count > 0 {
            deps.metrics
                .inc_render_feature_unstyled(layer_id.as_str(), unstyled_count);
        }
        out.ops.append(&mut page_ops);
        if let Some(bytes) = label_bytes {
            let survival_filter = match label_survival {
                LabelSurvival::Independent => None,
                LabelSurvival::FollowGeometry => Some(rendered_slots.as_slice()),
            };
            let mut prepared = prepare_labels(
                bytes,
                plan,
                binding,
                class.as_ref(),
                &state.stylesheet,
                same_crs,
                survival_filter,
                placement,
                renderer,
                u64::from(denom),
            )?;
            out.labels.append(&mut prepared);
        }
    }
    Ok(out)
}

pub(super) fn map_artifact_err(e: mars_artifact::ArtifactError) -> RuntimeError {
    RuntimeError::InvalidManifest {
        reason: format!("artifact decode error: {e}"),
    }
}

pub(super) fn map_proj_err(e: mars_proj::ProjError) -> RuntimeError {
    RuntimeError::InvalidManifest {
        reason: format!("projection error: {e}"),
    }
}

#[cfg(test)]
mod tests;
