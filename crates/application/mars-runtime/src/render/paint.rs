use mars_observability::Metrics;
use mars_render_port::{Canvas, DrawOp, Encoder, Pixmap, RenderError, Renderer};
use mars_types::ImageFormat;
use tracing::{Span, info_span};

use crate::{Deps, RuntimeError};

/// dispatch paint to the rayon render pool, then encode to a dedicated
/// encode pool, awaiting each via a oneshot. moves `ops` (owned) into the
/// rayon task so no borrow escapes the tokio future. partitioning paint and
/// encode prevents a slow PNG/WebP encode from starving paint workers under
/// load.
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
    let paint_pool = deps.render_pool.clone();
    let encode_pool = deps.encode_pool.clone();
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

    // paint
    let (paint_tx, paint_rx) = tokio::sync::oneshot::channel();
    {
        let parent = parent.clone();
        let dispatch = dispatch.clone();
        let metrics = metrics.clone();
        #[cfg(feature = "bench-internals")]
        let bench_case = bench_case.clone();
        paint_pool.spawn(move || {
            let _g_dispatch = tracing::dispatcher::set_default(&dispatch);
            let _g_span = parent.enter();
            #[cfg(feature = "bench-internals")]
            mars_observability::bench_case::set_thread_local(bench_case.clone());
            let result = paint_only(renderer.as_ref(), &metrics, canvas, &ops, buffer_px);
            #[cfg(feature = "bench-internals")]
            mars_observability::bench_case::set_thread_local(None);
            let _ = paint_tx.send(result);
        });
    }
    let pixmap = paint_rx.await.map_err(|_| {
        RuntimeError::Render(RenderError::Backend(
            "render pool dropped paint task before completion".into(),
        ))
    })??;

    // encode
    let (encode_tx, encode_rx) = tokio::sync::oneshot::channel();
    encode_pool.spawn(move || {
        let _g_dispatch = tracing::dispatcher::set_default(&dispatch);
        let _g_span = parent.enter();
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(bench_case.clone());
        let result = encode_only(encoder.as_ref(), &metrics, &pixmap, format);
        #[cfg(feature = "bench-internals")]
        mars_observability::bench_case::set_thread_local(None);
        let _ = encode_tx.send(result);
    });
    encode_rx.await.map_err(|_| {
        RuntimeError::Render(RenderError::Backend(
            "encode pool dropped encode task before completion".into(),
        ))
    })?
}

/// paint `ops` onto `canvas` and encode the result. observes PAINT + ENCODE
/// on `deps.metrics`. used by the bench harness in renderer-only mode and by
/// the capture path; production [`render_plan`] dispatches through the
/// rayon pools via [`paint_and_encode_on_pool`].
#[cfg(feature = "bench-internals")]
pub(crate) fn paint_and_encode(
    deps: &Deps,
    canvas: Canvas,
    ops: &[DrawOp],
    format: ImageFormat,
) -> Result<Vec<u8>, RuntimeError> {
    let pixmap = paint_only(deps.renderer.as_ref(), &deps.metrics, canvas, ops, 0)?;
    encode_only(deps.encoder.as_ref(), &deps.metrics, &pixmap, format)
}

/// stage-instrumented paint half. crop runs in the paint worker so the
/// pixmap that crosses into the encode pool is already trimmed.
fn paint_only(
    renderer: &dyn Renderer,
    metrics: &Metrics,
    canvas: Canvas,
    ops: &[DrawOp],
    buffer_px: u32,
) -> Result<Pixmap, RuntimeError> {
    let paint_started = std::time::Instant::now();
    let pixmap = info_span!("render.paint", ops = ops.len()).in_scope(|| renderer.render(canvas, ops))?;
    metrics.observe_render_stage(mars_observability::render_stage::PAINT, paint_started.elapsed());
    Ok(crop_buffer(pixmap, buffer_px))
}

/// stage-instrumented encode half. runs on the encode-only rayon pool when
/// dispatched from [`paint_and_encode_on_pool`].
fn encode_only(
    encoder: &dyn Encoder,
    metrics: &Metrics,
    pixmap: &Pixmap,
    format: ImageFormat,
) -> Result<Vec<u8>, RuntimeError> {
    let encode_started = std::time::Instant::now();
    let bytes = info_span!("render.encode", format = ?format).in_scope(|| encoder.encode(pixmap, format))?;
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
    let src = pixmap.premultiplied_rgba();
    for row in 0..dst_h {
        let src_row = (row + b) * src_w * 4 + b * 4;
        buf.extend_from_slice(&src[src_row..src_row + dst_w * 4]);
    }
    Pixmap::new_owned(dst_w as u32, dst_h as u32, buf)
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
