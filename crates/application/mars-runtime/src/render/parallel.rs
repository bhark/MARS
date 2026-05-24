//! per-layer parallel paint + composite.
//!
//! when a render plan resolves to more than one layer (geometry + label
//! overlay, or several geometry layers), this module fans the rasterisation
//! step out across rayon workers: each layer is painted to its own
//! transparent pixmap in parallel, then the renderer's `composite` primitive
//! merges them in plan order onto a background-filled canvas. the single-
//! layer fast path stays on [`paint::paint_and_encode_on_pool`].
//!
//! correctness invariants:
//! - composite preserves layer order (z-stacking) regardless of which worker
//!   finished first.
//! - background fill happens once, at the composite step, on the final
//!   canvas; per-layer pixmaps render onto transparent black.
//! - labels surface as the trailing layer, so cross-layer collision (already
//!   resolved upstream) still paints on top of every geometry layer.

use mars_observability::Metrics;
use mars_render_port::{Canvas, DrawOp, Encoder, Pixmap, RenderError, Renderer};
use mars_types::ImageFormat;
use tracing::{Span, info_span};

use super::paint::crop_buffer;
use crate::{Deps, RuntimeError};

/// dispatch per-layer paint + composite + encode to the rayon paint pool and
/// await the result via a oneshot. `layers` carries one op stream per logical
/// layer (geometry layers first, label overlay last when present). a single-
/// layer caller is expected to use [`paint::paint_and_encode_on_pool`]
/// instead; this entry asserts `layers.len() >= 2` so the cost of the
/// composite hop is only paid when parallelism can recoup it.
pub(crate) async fn paint_layers_and_encode_on_pool(
    deps: &Deps,
    canvas: Canvas,
    layers: Vec<Vec<DrawOp>>,
    format: ImageFormat,
    buffer_px: u32,
) -> Result<Vec<u8>, RuntimeError> {
    debug_assert!(layers.len() >= 2, "parallel path requires >=2 layers");
    let renderer = deps.renderer.clone();
    let encoder = deps.encoder.clone();
    let metrics = deps.metrics.clone();
    let pool = deps.render_pool.clone();
    let parent = Span::current();
    let dispatch = tracing::dispatcher::get_default(|d| d.clone());
    #[cfg(feature = "bench-internals")]
    let bench_case = mars_observability::bench_case::current();
    let (tx, rx) = tokio::sync::oneshot::channel();
    pool.spawn(move || {
        let _g_dispatch = tracing::dispatcher::set_default(&dispatch);
        let _g_span = parent.enter();
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(bench_case.clone());
        let result = paint_layers_and_encode(
            renderer.as_ref(),
            encoder.as_ref(),
            &metrics,
            canvas,
            &layers,
            format,
            buffer_px,
        );
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(None);
        let _ = tx.send(result);
    });
    rx.await.map_err(|_| {
        RuntimeError::Render(RenderError::Backend(
            "render pool dropped parallel paint task before completion".into(),
        ))
    })?
}

/// rayon-scoped per-layer paint, then composite + crop + encode. caller is
/// expected to have already entered the `render.plan` span; we add
/// `render.paint`, `render.composite`, `render.encode` children here.
fn paint_layers_and_encode(
    renderer: &dyn Renderer,
    encoder: &dyn Encoder,
    metrics: &Metrics,
    canvas: Canvas,
    layers: &[Vec<DrawOp>],
    format: ImageFormat,
    buffer_px: u32,
) -> Result<Vec<u8>, RuntimeError> {
    let total_ops: usize = layers.iter().map(Vec::len).sum();
    let paint_started = std::time::Instant::now();
    // per-layer canvas: transparent background; the final composite owns the
    // background fill so it only happens once.
    let layer_canvas = Canvas {
        width: canvas.width,
        height: canvas.height,
        background: None,
    };
    // forward tracing across rayon workers spawned by rayon::scope so each
    // layer's paint span nests under the originating render.plan.
    let parent = Span::current();
    let dispatch = tracing::dispatcher::get_default(|d| d.clone());

    let pixmaps: Vec<Result<Pixmap, RenderError>> = info_span!("render.paint", ops = total_ops, layers = layers.len())
        .in_scope(|| {
            let mut out: Vec<Result<Pixmap, RenderError>> = (0..layers.len()).map(|_| Ok(empty_pixmap())).collect();
            rayon::scope(|s| {
                for (slot, ops) in out.iter_mut().zip(layers.iter()) {
                    let parent = parent.clone();
                    let dispatch = dispatch.clone();
                    s.spawn(move |_| {
                        let _g_dispatch = tracing::dispatcher::set_default(&dispatch);
                        let _g_span = parent.enter();
                        let span = info_span!("render.paint.layer", ops = ops.len());
                        let _e = span.enter();
                        *slot = renderer.render(layer_canvas, ops);
                    });
                }
            });
            out
        });
    let pixmaps: Vec<Pixmap> = pixmaps.into_iter().collect::<Result<Vec<_>, _>>()?;
    metrics.observe_render_stage(mars_observability::render_stage::PAINT, paint_started.elapsed());

    let composite_started = std::time::Instant::now();
    let layer_refs: Vec<&Pixmap> = pixmaps.iter().collect();
    let pixmap = info_span!("render.composite", layers = layer_refs.len())
        .in_scope(|| renderer.composite(canvas, &layer_refs))?;
    // stage label is a free-form string; emit "composite" directly. promote
    // to a `render_stage::` const when the observability vocabulary expands
    // alongside this stage's first dashboard consumer.
    metrics.observe_render_stage("composite", composite_started.elapsed());
    // per-layer pixmaps return to the per-thread pool when `pixmaps` drops
    // below; keep them live until composite has read their bytes.
    drop(pixmaps);

    let pixmap = crop_buffer(pixmap, buffer_px);
    let encode_started = std::time::Instant::now();
    let bytes = info_span!("render.encode", format = ?format).in_scope(|| encoder.encode(&pixmap, format))?;
    metrics.observe_render_encode(format.metric_label(), encode_started.elapsed());
    Ok(bytes)
}

/// placeholder pixmap used to pre-size the per-layer result slots before the
/// rayon scope overwrites them. zero-sized so a hypothetical scope-skip would
/// surface as a size-mismatch error from `composite` rather than silently
/// rendering a blank tile.
fn empty_pixmap() -> Pixmap {
    Pixmap::new_owned(0, 0, Vec::new())
}

#[cfg(test)]
mod tests;
