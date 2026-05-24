//! `MetricsInner` storage + the `Metrics::new()` builder, split into
//! straight-line helpers by metric domain. observation methods live on
//! the public [`crate::Metrics`] facade in `lib.rs` and read flat fields
//! on `MetricsInner` directly; the per-domain DTOs here are scoped to
//! construction only and never escape this file.

use std::sync::Arc;

use prometheus::{Gauge, Histogram, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, IntGauge, Opts, Registry};

use crate::metrics;
use crate::{Metrics, MetricsOptions, ObservabilityError};

pub(crate) struct MetricsInner {
    pub(crate) registry: Registry,
    pub(crate) request_total: IntCounterVec,
    pub(crate) request_duration: HistogramVec,
    pub(crate) manifest_version: IntGauge,
    pub(crate) manifest_loaded_at_seconds: IntGauge,
    pub(crate) manifest_reject_total: IntCounterVec,
    pub(crate) compiler_change_events: IntCounter,
    pub(crate) compiler_dirty_cells: IntCounter,
    pub(crate) compiler_rebuild_duration: Histogram,
    pub(crate) compiler_window_lag: Gauge,
    pub(crate) compiler_publish_retries: IntCounter,
    pub(crate) compiler_sidecar_threshold_warnings: IntCounterVec,
    pub(crate) compiler_rebalance_runs: IntCounterVec,
    pub(crate) capabilities_rebuild_failures: IntCounter,
    pub(crate) label_seconds: Histogram,
    pub(crate) render_feature_unstyled: IntCounterVec,
    pub(crate) compiler_features_unmatched: IntCounterVec,
    pub(crate) adapter_error_total: IntCounterVec,
    pub(crate) compiler_binding_truncate: IntCounterVec,
    pub(crate) compiler_missing_page: IntCounterVec,
    pub(crate) compiler_binding_rebuild_failures: IntCounterVec,
    pub(crate) compiler_binding_rebuild_duration: HistogramVec,
    pub(crate) render_stage_seconds: HistogramVec,
    pub(crate) render_paint_subsystem_seconds: HistogramVec,
    pub(crate) local_cache_requests_total: IntCounterVec,
    pub(crate) decode_cache_requests_total: IntCounterVec,
    pub(crate) store_origin_request_seconds: HistogramVec,
    pub(crate) render_admission_wait_seconds: Histogram,
    pub(crate) render_in_flight_pixels: IntGauge,
    pub(crate) render_encode_seconds: HistogramVec,
    pub(crate) render_layers_per_request: Histogram,
    pub(crate) render_pages_per_request: Histogram,
    pub(crate) render_response_bytes: HistogramVec,
    /// Opt-in per-layer render histogram. `None` when
    /// `MetricsOptions::per_layer_render_histogram` is `false`; the metric is
    /// not registered at all so it is absent from `/metrics`.
    pub(crate) layer_render_seconds: Option<HistogramVec>,
    pub(crate) wms_error_total: IntCounterVec,
    pub(crate) wmts_error_total: IntCounterVec,
    pub(crate) wfs_error_total: IntCounterVec,
    pub(crate) ogc_features_error_total: IntCounterVec,
    pub(crate) ogc_maps_error_total: IntCounterVec,
    pub(crate) ogc_tiles_error_total: IntCounterVec,
    pub(crate) ogc_styles_error_total: IntCounterVec,
}

impl Metrics {
    /// Build a new metrics facade with a fresh registry and default options
    /// (all opt-in metrics disabled).
    pub fn new() -> Result<Self, ObservabilityError> {
        Self::new_with_options(MetricsOptions::default())
    }

    /// Build a new metrics facade with a fresh registry and explicit options.
    /// Opt-in metrics are registered (and therefore exposed at `/metrics`)
    /// only when their flag is set; this is the knob that keeps the per-layer
    /// histogram off for catalogs where the layer cardinality would balloon
    /// the time-series count.
    pub fn new_with_options(options: MetricsOptions) -> Result<Self, ObservabilityError> {
        let registry = Registry::new();
        let HttpAndManifest {
            request_total,
            request_duration,
            manifest_version,
            manifest_loaded_at_seconds,
            manifest_reject_total,
        } = build_http_and_manifest_metrics(&registry)?;
        let CompilerMetrics {
            compiler_change_events,
            compiler_dirty_cells,
            compiler_rebuild_duration,
            compiler_window_lag,
            compiler_publish_retries,
            compiler_sidecar_threshold_warnings,
            compiler_rebalance_runs,
            capabilities_rebuild_failures,
            label_seconds,
            compiler_features_unmatched,
            compiler_binding_truncate,
            compiler_missing_page,
            compiler_binding_rebuild_failures,
            compiler_binding_rebuild_duration,
        } = build_compiler_metrics(&registry)?;
        let ProtocolErrorMetrics {
            wms_error_total,
            wmts_error_total,
            wfs_error_total,
            ogc_features_error_total,
            ogc_maps_error_total,
            ogc_tiles_error_total,
            ogc_styles_error_total,
        } = build_protocol_error_metrics(&registry)?;
        let RenderMetrics {
            render_feature_unstyled,
            adapter_error_total,
            render_stage_seconds,
            render_paint_subsystem_seconds,
            local_cache_requests_total,
            decode_cache_requests_total,
            store_origin_request_seconds,
            render_admission_wait_seconds,
            render_in_flight_pixels,
            render_encode_seconds,
            render_layers_per_request,
            render_pages_per_request,
            render_response_bytes,
            layer_render_seconds,
        } = build_render_metrics(&registry, &options)?;

        // process collector: CPU, RSS, open FDs, start time. linux pulls
        // from /proc; non-linux registers but reports nothing.
        registry.register(Box::new(prometheus::process_collector::ProcessCollector::for_self()))?;

        Ok(Self {
            inner: Arc::new(MetricsInner {
                registry,
                request_total,
                request_duration,
                manifest_version,
                manifest_loaded_at_seconds,
                manifest_reject_total,
                compiler_change_events,
                compiler_dirty_cells,
                compiler_rebuild_duration,
                compiler_window_lag,
                compiler_publish_retries,
                compiler_sidecar_threshold_warnings,
                compiler_rebalance_runs,
                capabilities_rebuild_failures,
                label_seconds,
                render_feature_unstyled,
                compiler_features_unmatched,
                adapter_error_total,
                compiler_binding_truncate,
                compiler_missing_page,
                compiler_binding_rebuild_failures,
                compiler_binding_rebuild_duration,
                render_stage_seconds,
                render_paint_subsystem_seconds,
                local_cache_requests_total,
                decode_cache_requests_total,
                store_origin_request_seconds,
                render_admission_wait_seconds,
                render_in_flight_pixels,
                render_encode_seconds,
                render_layers_per_request,
                render_pages_per_request,
                render_response_bytes,
                layer_render_seconds,
                wms_error_total,
                wmts_error_total,
                wfs_error_total,
                ogc_features_error_total,
                ogc_maps_error_total,
                ogc_tiles_error_total,
                ogc_styles_error_total,
            }),
        })
    }
}

struct ProtocolErrorMetrics {
    wms_error_total: IntCounterVec,
    wmts_error_total: IntCounterVec,
    wfs_error_total: IntCounterVec,
    ogc_features_error_total: IntCounterVec,
    ogc_maps_error_total: IntCounterVec,
    ogc_tiles_error_total: IntCounterVec,
    ogc_styles_error_total: IntCounterVec,
}

fn build_protocol_error_metrics(registry: &Registry) -> Result<ProtocolErrorMetrics, ObservabilityError> {
    fn one(registry: &Registry, name: &str, help: &str) -> Result<IntCounterVec, ObservabilityError> {
        let c = IntCounterVec::new(Opts::new(name, help), &["code"])?;
        registry.register(Box::new(c.clone()))?;
        Ok(c)
    }
    Ok(ProtocolErrorMetrics {
        wms_error_total: one(
            registry,
            metrics::WMS_ERROR_TOTAL,
            "total WMS protocol errors labeled by error-variant code",
        )?,
        wmts_error_total: one(
            registry,
            metrics::WMTS_ERROR_TOTAL,
            "total WMTS protocol errors labeled by error-variant code",
        )?,
        wfs_error_total: one(
            registry,
            metrics::WFS_ERROR_TOTAL,
            "total WFS protocol errors labeled by error-variant code",
        )?,
        ogc_features_error_total: one(
            registry,
            metrics::OGC_FEATURES_ERROR_TOTAL,
            "total OGC API Features protocol errors labeled by error-variant code",
        )?,
        ogc_maps_error_total: one(
            registry,
            metrics::OGC_MAPS_ERROR_TOTAL,
            "total OGC API Maps protocol errors labeled by error-variant code",
        )?,
        ogc_tiles_error_total: one(
            registry,
            metrics::OGC_TILES_ERROR_TOTAL,
            "total OGC API Tiles protocol errors labeled by error-variant code",
        )?,
        ogc_styles_error_total: one(
            registry,
            metrics::OGC_STYLES_ERROR_TOTAL,
            "total OGC API Styles protocol errors labeled by error-variant code",
        )?,
    })
}

// per-domain construction DTOs: scoped to this file, exist only so the
// builder helpers can return named field bundles rather than 14-tuples.

struct HttpAndManifest {
    request_total: IntCounterVec,
    request_duration: HistogramVec,
    manifest_version: IntGauge,
    manifest_loaded_at_seconds: IntGauge,
    manifest_reject_total: IntCounterVec,
}

struct CompilerMetrics {
    compiler_change_events: IntCounter,
    compiler_dirty_cells: IntCounter,
    compiler_rebuild_duration: Histogram,
    compiler_window_lag: Gauge,
    compiler_publish_retries: IntCounter,
    compiler_sidecar_threshold_warnings: IntCounterVec,
    compiler_rebalance_runs: IntCounterVec,
    capabilities_rebuild_failures: IntCounter,
    label_seconds: Histogram,
    compiler_features_unmatched: IntCounterVec,
    compiler_binding_truncate: IntCounterVec,
    compiler_missing_page: IntCounterVec,
    compiler_binding_rebuild_failures: IntCounterVec,
    compiler_binding_rebuild_duration: HistogramVec,
}

struct RenderMetrics {
    render_feature_unstyled: IntCounterVec,
    adapter_error_total: IntCounterVec,
    render_stage_seconds: HistogramVec,
    render_paint_subsystem_seconds: HistogramVec,
    local_cache_requests_total: IntCounterVec,
    decode_cache_requests_total: IntCounterVec,
    store_origin_request_seconds: HistogramVec,
    render_admission_wait_seconds: Histogram,
    render_in_flight_pixels: IntGauge,
    render_encode_seconds: HistogramVec,
    render_layers_per_request: Histogram,
    render_pages_per_request: Histogram,
    render_response_bytes: HistogramVec,
    layer_render_seconds: Option<HistogramVec>,
}

fn build_http_and_manifest_metrics(registry: &Registry) -> Result<HttpAndManifest, ObservabilityError> {
    let request_total = IntCounterVec::new(
        Opts::new(metrics::REQUEST_TOTAL, "total HTTP requests"),
        &["interface", "status"],
    )?;
    // buckets cover sub-millisecond render to multi-second slow paths.
    let request_duration = HistogramVec::new(
        HistogramOpts::new(metrics::REQUEST_DURATION, "HTTP request duration in seconds").buckets(vec![
            0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
        ]),
        &["interface"],
    )?;
    let manifest_version = IntGauge::new(metrics::MANIFEST_VERSION, "active manifest version")?;
    let manifest_loaded_at_seconds = IntGauge::new(
        metrics::MANIFEST_LOADED_AT_SECONDS,
        "unix-seconds at the moment the runtime swapped to the current manifest",
    )?;
    let manifest_reject_total = IntCounterVec::new(
        Opts::new(
            metrics::MANIFEST_REJECT_TOTAL,
            "total manifest snapshots rejected by the runtime",
        ),
        &["reason"],
    )?;

    registry.register(Box::new(request_total.clone()))?;
    registry.register(Box::new(request_duration.clone()))?;
    registry.register(Box::new(manifest_version.clone()))?;
    registry.register(Box::new(manifest_loaded_at_seconds.clone()))?;
    registry.register(Box::new(manifest_reject_total.clone()))?;

    Ok(HttpAndManifest {
        request_total,
        request_duration,
        manifest_version,
        manifest_loaded_at_seconds,
        manifest_reject_total,
    })
}

fn build_compiler_metrics(registry: &Registry) -> Result<CompilerMetrics, ObservabilityError> {
    let compiler_change_events = IntCounter::new(
        metrics::COMPILER_CHANGE_EVENTS,
        "total compiler change events processed",
    )?;
    let compiler_dirty_cells = IntCounter::new(
        metrics::COMPILER_DIRTY_CELLS,
        "total cells marked dirty by the compiler",
    )?;
    let compiler_rebuild_duration = Histogram::with_opts(
        HistogramOpts::new(
            metrics::COMPILER_REBUILD_DURATION,
            "compiler rebuild duration in seconds",
        )
        .buckets(vec![0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0]),
    )?;
    let compiler_window_lag = Gauge::new(
        metrics::COMPILER_WINDOW_LAG,
        "compiler change feed window lag in seconds",
    )?;
    let compiler_publish_retries = IntCounter::new(
        metrics::COMPILER_PUBLISH_RETRIES,
        "total compiler publish retries on transient store errors",
    )?;
    let compiler_sidecar_threshold_warnings = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_SIDECAR_THRESHOLD_WARNINGS,
            "total page-membership sidecar size threshold warnings, labeled by binding",
        ),
        &["binding"],
    )?;
    let compiler_rebalance_runs = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_REBALANCE_RUNS,
            "total opportunistic rebalance ticks, labeled by outcome",
        ),
        &["outcome"],
    )?;
    let capabilities_rebuild_failures = IntCounter::new(
        metrics::CAPABILITIES_REBUILD_FAILURES,
        "total failures rebuilding the cached WMS capabilities document",
    )?;
    let label_seconds = Histogram::with_opts(
        HistogramOpts::new(metrics::LABEL_SECONDS, "label collision pass duration in seconds").buckets(vec![
            0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0,
        ]),
    )?;
    let compiler_features_unmatched = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_FEATURES_UNMATCHED,
            "total features dropped at compile time because no layer's class chain matched",
        ),
        &["binding"],
    )?;
    let compiler_binding_truncate = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_BINDING_TRUNCATE,
            "total truncate-class binding rebuilds during the incremental cycle, labeled by binding and reason",
        ),
        &["binding", "reason"],
    )?;
    let compiler_missing_page = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_MISSING_PAGE,
            "total change events whose hilbert key fell outside every page range, labeled by binding",
        ),
        &["binding"],
    )?;
    let compiler_binding_rebuild_failures = IntCounterVec::new(
        Opts::new(
            metrics::COMPILER_BINDING_REBUILD_FAILURES,
            "total per-binding rebuild failures isolated by the cycle, labeled by binding and reason",
        ),
        &["binding", "reason"],
    )?;
    let compiler_binding_rebuild_duration = HistogramVec::new(
        HistogramOpts::new(
            metrics::COMPILER_BINDING_REBUILD_DURATION,
            "per-binding rebuild duration in seconds, labeled by kind (truncate | incremental)",
        )
        .buckets(vec![0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0]),
        &["kind"],
    )?;

    registry.register(Box::new(compiler_change_events.clone()))?;
    registry.register(Box::new(compiler_dirty_cells.clone()))?;
    registry.register(Box::new(compiler_rebuild_duration.clone()))?;
    registry.register(Box::new(compiler_window_lag.clone()))?;
    registry.register(Box::new(compiler_publish_retries.clone()))?;
    registry.register(Box::new(compiler_sidecar_threshold_warnings.clone()))?;
    registry.register(Box::new(compiler_rebalance_runs.clone()))?;
    registry.register(Box::new(capabilities_rebuild_failures.clone()))?;
    registry.register(Box::new(label_seconds.clone()))?;
    registry.register(Box::new(compiler_features_unmatched.clone()))?;
    registry.register(Box::new(compiler_binding_truncate.clone()))?;
    registry.register(Box::new(compiler_missing_page.clone()))?;
    registry.register(Box::new(compiler_binding_rebuild_failures.clone()))?;
    registry.register(Box::new(compiler_binding_rebuild_duration.clone()))?;

    Ok(CompilerMetrics {
        compiler_change_events,
        compiler_dirty_cells,
        compiler_rebuild_duration,
        compiler_window_lag,
        compiler_publish_retries,
        compiler_sidecar_threshold_warnings,
        compiler_rebalance_runs,
        capabilities_rebuild_failures,
        label_seconds,
        compiler_features_unmatched,
        compiler_binding_truncate,
        compiler_missing_page,
        compiler_binding_rebuild_failures,
        compiler_binding_rebuild_duration,
    })
}

fn build_render_metrics(registry: &Registry, options: &MetricsOptions) -> Result<RenderMetrics, ObservabilityError> {
    let render_feature_unstyled = IntCounterVec::new(
        Opts::new(
            metrics::RENDER_FEATURE_UNSTYLED,
            "total features dropped at render time because their class chain resolved to no stylesheet entry",
        ),
        &["layer"],
    )?;
    let adapter_error_total = IntCounterVec::new(
        Opts::new(
            metrics::ADAPTER_ERROR_TOTAL,
            "total errors surfaced by adapter Backend variants, labelled by adapter and kind",
        ),
        &["adapter", "kind"],
    )?;
    // buckets cover sub-millisecond stage costs (parse, collide on small
    // label sets) up to the full request budget; same shape as
    // `request_duration` so cross-comparison stays apples-to-apples.
    let render_stage_seconds = HistogramVec::new(
        HistogramOpts::new(
            metrics::RENDER_STAGE_SECONDS,
            "render pipeline stage duration in seconds, labeled by stage",
        )
        .buckets(vec![
            0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0,
        ]),
        #[cfg(feature = "bench")]
        &["stage", "case"],
        #[cfg(not(feature = "bench"))]
        &["stage"],
    )?;
    // tighter low-end buckets than RENDER_STAGE_SECONDS because individual
    // draw calls are typically sub-millisecond; the same upper bound keeps
    // the two histograms comparable at the aggregate-paint level.
    let render_paint_subsystem_seconds = HistogramVec::new(
        HistogramOpts::new(
            metrics::RENDER_PAINT_SUBSYSTEM_SECONDS,
            "per-Surface-method draw-call duration in seconds, labeled by subsystem",
        )
        .buckets(vec![
            0.000_001, 0.000_005, 0.000_01, 0.000_05, 0.000_1, 0.000_5, 0.001, 0.005, 0.01, 0.05, 0.1,
        ]),
        &["subsystem"],
    )?;
    let local_cache_requests_total = IntCounterVec::new(
        Opts::new(
            metrics::LOCAL_CACHE_REQUESTS_TOTAL,
            "total local-cache get_or_fetch outcomes (hit | miss | error)",
        ),
        &["outcome"],
    )?;
    let decode_cache_requests_total = IntCounterVec::new(
        Opts::new(
            metrics::DECODE_CACHE_REQUESTS_TOTAL,
            "total decoded-page LRU outcomes (hit | miss | eviction) labelled by kind (page | class | computed)",
        ),
        &["kind", "outcome"],
    )?;
    // buckets cover sub-ms warm-cache fast paths through to multi-second
    // cold S3 fetches that exhaust the retry budget.
    let store_origin_request_seconds = HistogramVec::new(
        HistogramOpts::new(
            metrics::STORE_ORIGIN_REQUEST_SECONDS,
            "origin object-store request duration in seconds, labeled by adapter and op",
        )
        .buckets(vec![
            0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
        ]),
        &["adapter", "op"],
    )?;
    // tight low end so saturation onset is visible the moment the
    // semaphore starts queueing.
    let render_admission_wait_seconds = Histogram::with_opts(
        HistogramOpts::new(
            metrics::RENDER_ADMISSION_WAIT_SECONDS,
            "pixel-budget admission wait in seconds inside Runtime::render",
        )
        .buckets(vec![
            0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0,
        ]),
    )?;
    let render_in_flight_pixels = IntGauge::new(
        metrics::RENDER_IN_FLIGHT_PIXELS,
        "pixels currently held by in-flight renders",
    )?;
    // same buckets as the (removed) encode entry on render_stage_seconds
    // so dashboards switching over compare cleanly.
    let render_encode_seconds = HistogramVec::new(
        HistogramOpts::new(
            metrics::RENDER_ENCODE_SECONDS,
            "image encode duration in seconds, labeled by format",
        )
        .buckets(vec![
            0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0,
        ]),
        &["format"],
    )?;
    let render_layers_per_request = Histogram::with_opts(
        HistogramOpts::new(metrics::RENDER_LAYERS_PER_REQUEST, "layers per render request")
            .buckets(vec![1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0]),
    )?;
    let render_pages_per_request = Histogram::with_opts(
        HistogramOpts::new(
            metrics::RENDER_PAGES_PER_REQUEST,
            "pages fetched per render request, summed across layers",
        )
        .buckets(vec![1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0]),
    )?;
    // 1KB .. 16MB; covers tile-sized PNG/WebP up to fat oversize-area renders.
    let render_response_bytes = HistogramVec::new(
        HistogramOpts::new(
            metrics::RENDER_RESPONSE_BYTES,
            "encoded response size in bytes, labeled by format",
        )
        .buckets(vec![
            1_024.0,
            4_096.0,
            16_384.0,
            65_536.0,
            262_144.0,
            1_048_576.0,
            4_194_304.0,
            16_777_216.0,
        ]),
        &["format"],
    )?;

    registry.register(Box::new(render_feature_unstyled.clone()))?;
    registry.register(Box::new(adapter_error_total.clone()))?;
    registry.register(Box::new(render_stage_seconds.clone()))?;
    registry.register(Box::new(render_paint_subsystem_seconds.clone()))?;
    registry.register(Box::new(local_cache_requests_total.clone()))?;
    registry.register(Box::new(decode_cache_requests_total.clone()))?;
    registry.register(Box::new(store_origin_request_seconds.clone()))?;
    registry.register(Box::new(render_admission_wait_seconds.clone()))?;
    registry.register(Box::new(render_in_flight_pixels.clone()))?;
    registry.register(Box::new(render_encode_seconds.clone()))?;
    registry.register(Box::new(render_layers_per_request.clone()))?;
    registry.register(Box::new(render_pages_per_request.clone()))?;
    registry.register(Box::new(render_response_bytes.clone()))?;

    // opt-in: only register when the operator turned the flag on. same
    // bucket shape as render_stage_seconds so per-layer aggregates compare
    // apples-to-apples against the stage totals.
    let layer_render_seconds = if options.per_layer_render_histogram {
        let h = HistogramVec::new(
            HistogramOpts::new(
                metrics::LAYER_RENDER_SECONDS,
                "per-layer render duration in seconds, labeled by layer (opt-in; high cardinality)",
            )
            .buckets(vec![
                0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0,
            ]),
            &["layer"],
        )?;
        registry.register(Box::new(h.clone()))?;
        Some(h)
    } else {
        None
    };

    Ok(RenderMetrics {
        render_feature_unstyled,
        adapter_error_total,
        render_stage_seconds,
        render_paint_subsystem_seconds,
        local_cache_requests_total,
        decode_cache_requests_total,
        store_origin_request_seconds,
        render_admission_wait_seconds,
        render_in_flight_pixels,
        render_encode_seconds,
        render_layers_per_request,
        render_pages_per_request,
        render_response_bytes,
        layer_render_seconds,
    })
}
