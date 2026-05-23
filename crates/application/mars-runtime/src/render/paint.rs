use mars_observability::Metrics;
use mars_render_port::{Canvas, DrawOp, Encoder, Pixmap, RenderError, Renderer};
use mars_types::ImageFormat;
use tracing::{Span, info_span};

use crate::{Deps, RuntimeError};

/// dispatch paint+encode to the rayon render pool and await the result via a
/// oneshot. moves `ops` (owned) into the rayon task so no borrow escapes the
/// tokio future. the tokio task is suspended while paint runs; tokio workers
/// are free for other requests, which is the entire point of T2.1.
pub(crate) async fn paint_and_encode_on_pool(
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
pub(super) fn crop_buffer(pixmap: Pixmap, buffer_px: u32) -> Pixmap {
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
