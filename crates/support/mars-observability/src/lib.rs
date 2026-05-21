//! MARS observability primitives.
//!
//! Stable names for metrics (so dashboards survive code refactors), the
//! tracing-subscriber bootstrap, the JSON log formatter wiring, and the
//! Prometheus [`Metrics`] facade.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use prometheus::{
    Encoder, Gauge, Histogram, HistogramOpts, HistogramVec, IntCounter, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};
use tracing_subscriber::EnvFilter;

#[derive(Debug, thiserror::Error)]
pub enum ObservabilityError {
    #[error("subscriber init error")]
    Subscriber(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("metrics registry error: {0}")]
    Registry(#[from] prometheus::Error),
}

/// Stable metric names for the metrics actually exposed by [`Metrics`]. Names
/// land in dashboards, so the public surface here mirrors the facade exactly;
/// only metrics with a typed setter belong in this module.
pub mod metrics {
    pub const REQUEST_TOTAL: &str = "mars_request_total";
    pub const REQUEST_DURATION: &str = "mars_request_duration_seconds";

    pub const LABEL_SECONDS: &str = "mars_label_seconds";

    pub const COMPILER_CHANGE_EVENTS: &str = "mars_compiler_change_events_total";
    pub const COMPILER_DIRTY_CELLS: &str = "mars_compiler_dirty_cells_total";
    pub const COMPILER_REBUILD_DURATION: &str = "mars_compiler_rebuild_duration_seconds";
    pub const COMPILER_WINDOW_LAG: &str = "mars_compiler_window_lag_seconds";
    pub const COMPILER_PUBLISH_RETRIES: &str = "mars_compiler_publish_retries_total";
    pub const COMPILER_SIDECAR_THRESHOLD_WARNINGS: &str = "mars_compiler_sidecar_threshold_warnings_total";
    /// Counter labelled by `outcome` ("ok" | "error") tracking opportunistic
    /// rebalance ticks driven by `compiler.rebalance.window`.
    pub const COMPILER_REBALANCE_RUNS: &str = "mars_compiler_rebalance_runs_total";
    pub const CAPABILITIES_REBUILD_FAILURES: &str = "mars_capabilities_rebuild_failures_total";
    pub const MANIFEST_VERSION: &str = "mars_manifest_version";
    pub const MANIFEST_REJECT_TOTAL: &str = "mars_manifest_reject_total";

    /// Counter labelled by `layer` tracking features whose class chain failed
    /// to resolve a stylesheet entry; the runtime drops them rather than
    /// painting a diagnostic fallback colour.
    pub const RENDER_FEATURE_UNSTYLED: &str = "mars_render_feature_unstyled_total";

    /// Counter labelled by `binding` tracking features dropped by the compiler
    /// at emit time because no layer's class chain matched. these features
    /// would otherwise bloat the geometry payload and increment
    /// `mars_render_feature_unstyled_total` on every render pass.
    pub const COMPILER_FEATURES_UNMATCHED: &str = "mars_compiler_features_unmatched_total";

    /// Counter labelled by `adapter` (e.g. "postgres", "store_fs", "store_s3",
    /// "render") and `kind` (a stable, short, adapter-defined label - typically
    /// the `what` field of the adapter's `Backend` error variant).
    pub const ADAPTER_ERROR_TOTAL: &str = "mars_adapter_error_total";

    /// Counter labelled by `binding` and `reason` tracking forced
    /// truncate-class rebuilds of a binding during the incremental cycle.
    pub const COMPILER_BINDING_TRUNCATE: &str = "mars_compiler_binding_truncate_total";

    /// Counter labelled by `binding` tracking change-feed events whose
    /// hilbert key fell outside every page range (i.e. centroid outside the
    /// bootstrap `combined_bbox`). Surfaces the silent-drift risk fixed by
    /// `MissingPagePolicy`.
    pub const COMPILER_MISSING_PAGE: &str = "mars_compiler_missing_page_total";

    /// Counter labelled by `binding` and `reason` tracking per-binding
    /// rebuild failures isolated by `BindingFailurePolicy::Isolate`. A
    /// running count indicates a binding repeatedly failing in isolation;
    /// alert on the rate.
    pub const COMPILER_BINDING_REBUILD_FAILURES: &str = "mars_compiler_binding_rebuild_failures_total";

    /// Histogram labelled by `kind` (truncate | incremental) tracking the
    /// wall-clock duration of one per-binding rebuild inside the cycle.
    /// Compared against `mars_compiler_rebuild_duration_seconds` (cycle
    /// total) it tells operators whether slow cycles are a parallelism
    /// shortage or an individual-binding cost.
    pub const COMPILER_BINDING_REBUILD_DURATION: &str = "mars_compiler_binding_rebuild_duration_seconds";

    /// Histogram labelled by `stage` tracking the wall-clock duration of one
    /// render pipeline stage. Stages map to the spans emitted by the render
    /// path (`parse`, `fetch`, `decode`, `collide`, `paint`,
    /// `render_total`). Encode lives on [`RENDER_ENCODE_SECONDS`] so the
    /// `format` label stays out of the general stage histogram.
    pub const RENDER_STAGE_SECONDS: &str = "mars_render_stage_seconds";

    /// Histogram labelled by `subsystem` tracking the wall-clock duration of
    /// a single draw call inside the rasteriser. Splits the aggregate `paint`
    /// stage into fill_stroke / label / follow_label / symbol / pattern /
    /// raster so regressions in one path show up at /metrics without needing
    /// a flamegraph. Cardinality stays bounded (six fixed labels).
    pub const RENDER_PAINT_SUBSYSTEM_SECONDS: &str = "mars_render_paint_subsystem_seconds";

    /// Counter labelled by `outcome` ("hit" | "miss" | "error") tracking
    /// `LocalCache` outcomes. Lets operators tell a cold pod (mostly miss)
    /// from a warm one (mostly hit) without log parsing.
    pub const LOCAL_CACHE_REQUESTS_TOTAL: &str = "mars_local_cache_requests_total";

    /// Histogram labelled by `adapter` and `op` tracking the wall-clock
    /// duration of one origin (upstream object-store) request. Observed
    /// across the retry loop so the histogram reflects client-observed
    /// latency, not just the last attempt.
    pub const STORE_ORIGIN_REQUEST_SECONDS: &str = "mars_store_origin_request_seconds";

    /// Histogram of pixel-budget admission wait inside `Runtime::render`.
    /// Time spent waiting on the render semaphore is observed here so that
    /// `RENDER_STAGE_SECONDS{stage="render_total"}` keeps its
    /// backpressure-free contract.
    pub const RENDER_ADMISSION_WAIT_SECONDS: &str = "mars_render_admission_wait_seconds";

    /// Gauge of pixels currently held by in-flight renders. Increments by
    /// `width*height` on permit acquire and decrements when the permit
    /// drops. Pairs with [`RENDER_ADMISSION_WAIT_SECONDS`] to visualise
    /// saturation against the configured pixel budget.
    pub const RENDER_IN_FLIGHT_PIXELS: &str = "mars_render_in_flight_pixels";

    /// Histogram labelled by `format` ("png" | "jpeg" | "webp") tracking
    /// encode duration. Split out from the general stage histogram so a
    /// format-specific regression cannot hide inside an aggregate bucket.
    pub const RENDER_ENCODE_SECONDS: &str = "mars_render_encode_seconds";

    /// Histogram of layers per render request. Distribution shape lets
    /// operators correlate cost incidents to workload composition without
    /// re-deriving it from logs.
    pub const RENDER_LAYERS_PER_REQUEST: &str = "mars_render_layers_per_request";

    /// Histogram of pages fetched per render request (sum across layers).
    /// The May 2026 perf review established paint p50→p95 spread is
    /// workload-driven; this surfaces the same signal at /metrics.
    pub const RENDER_PAGES_PER_REQUEST: &str = "mars_render_pages_per_request";

    /// Histogram labelled by `format` tracking encoded response byte size.
    /// Bytes-per-request moves with viewport pixel count, scene density and
    /// encode format choice; ship-time visibility helps catch regressions
    /// in any of those axes.
    pub const RENDER_RESPONSE_BYTES: &str = "mars_render_response_bytes";
}

/// Bounded label values for `mars_adapter_error_total{adapter}`. Adapter
/// crates should reference these constants rather than free-form strings so
/// label cardinality stays bounded.
pub mod adapter {
    pub const POSTGRES: &str = "postgres";
    pub const STORE_FS: &str = "store_fs";
    pub const STORE_S3: &str = "store_s3";
    pub const RENDER: &str = "render";
}

/// Initialise the global tracing subscriber.
///
/// `log_level` is read from `config.observability.log_level`; when present it
/// takes precedence over `RUST_LOG`. When both are absent the default is
/// `info`. JSON output when `json` is true (matches
/// `observability.log_format: json`).
pub fn init_tracing(json: bool, log_level: Option<&str>) -> Result<(), ObservabilityError> {
    let filter = if let Some(level) = log_level {
        EnvFilter::new(level)
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    };
    let result = if json {
        tracing_subscriber::fmt().with_env_filter(filter).json().try_init()
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).try_init()
    };
    result.map_err(ObservabilityError::Subscriber)
}

/// Resolve the tokio worker-thread count for a service binary. Reads the
/// `TOKIO_WORKER_THREADS` env var (the same name tokio honours when no
/// explicit `.worker_threads()` is set on the builder); falls back to `4`.
///
/// Paint + encode now run on a dedicated rayon pool, so the tokio runtime
/// is left with I/O, fetch and decode — none of which scale with cpu count
/// the way paint did. Sizing tokio to `available_parallelism()` (the tokio
/// default) on the same host as a rayon pool of equal size oversubscribes
/// the cores 2x; capping tokio at 4 keeps the async side responsive without
/// fighting the rasteriser for cycles. Operators that need a different
/// count set the env var.
pub fn tokio_worker_threads() -> usize {
    std::env::var("TOKIO_WORKER_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(4)
}

/// Bounded label values for `mars_render_stage_seconds{stage}`. Stage names
/// mirror the spans emitted by the render path so a flamegraph and the
/// histograms read against the same vocabulary.
pub mod render_stage {
    /// WMS / WMTS KVP parse + viewport resolve. Combined because the prepare
    /// step runs synchronously inside `parse_request` and the split is
    /// negligible in practice.
    pub const PARSE: &str = "parse";
    /// One page fetch through the local cache (mmap-friendly). Observed
    /// per-page so high-N stays high N.
    pub const FETCH: &str = "fetch";
    /// One page decode + style resolution. Observed per-page.
    pub const DECODE: &str = "decode";
    /// Label collision pass over all per-layer labels. Observed once
    /// per request.
    pub const COLLIDE: &str = "collide";
    /// tiny-skia rasterisation. Observed once per request.
    pub const PAINT: &str = "paint";
    /// runtime.render entry-to-exit including per-layer fan-out, but
    /// excluding semaphore admission wait (see
    /// `mars_render_admission_wait_seconds`).
    pub const RENDER_TOTAL: &str = "render_total";
}

/// Bounded label values for `mars_local_cache_requests_total{outcome}`.
pub mod cache_outcome {
    pub const HIT: &str = "hit";
    pub const MISS: &str = "miss";
    pub const ERROR: &str = "error";
}

/// Bounded label values for `mars_store_origin_request_seconds{op}`. Only
/// operations the runtime actually exercises against an origin store are
/// listed; add entries here lockstep with new `ObjectStore` methods.
pub mod store_op {
    pub const GET: &str = "get";
    pub const PUT: &str = "put";
    pub const LIST: &str = "list";
    pub const DELETE: &str = "delete";
}

/// Bench-only case-label propagation for `mars_render_stage_seconds`.
///
/// The bench harness scopes each iteration in [`scope`] so observations made
/// on the tokio task tree pick up the case label. Observations made on the
/// rayon render pool fall back to a thread-local: the dispatch site (in
/// `mars-runtime`) calls [`current`] before crossing the pool boundary and
/// re-installs the value on the worker via [`set_thread_local`].
#[cfg(feature = "bench")]
pub mod bench_case {
    use std::cell::RefCell;

    tokio::task_local! {
        static TASK_CASE: String;
    }

    thread_local! {
        static THREAD_CASE: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Wrap `fut` in a tokio task-local scope so observations under it
    /// inherit `case`. Awaits within the same task carry the scope across
    /// suspension points; observations on the rayon pool need the
    /// thread-local bridge (`current` + `set_thread_local`).
    pub async fn scope<F: std::future::Future>(case: String, fut: F) -> F::Output {
        TASK_CASE.scope(case, fut).await
    }

    /// Best-effort lookup of the currently-active bench case. Returns the
    /// tokio task-local when set, else the rayon thread-local, else `None`.
    #[must_use]
    pub fn current() -> Option<String> {
        if let Ok(v) = TASK_CASE.try_with(|s| s.clone()) {
            return Some(v);
        }
        THREAD_CASE.with(|c| c.borrow().clone())
    }

    /// Install (or clear) the bench case on the calling thread. Used by
    /// dispatchers that cross the tokio -> rayon boundary so observations on
    /// the rayon worker still attribute correctly. Always pair a `Some`
    /// install with a `None` clear before the worker is returned to the pool
    /// or future observations will leak labels.
    pub fn set_thread_local(case: Option<String>) {
        THREAD_CASE.with(|c| *c.borrow_mut() = case);
    }
}

/// Bounded label values for `mars_render_paint_subsystem_seconds{subsystem}`.
/// Each maps to exactly one `Surface` method in the rasteriser adapter, so a
/// regression in stroke-heavy renders can be spotted without splitting the
/// aggregate `paint` stage histogram.
pub mod paint_subsystem {
    /// `Surface::draw_path` - fill + stroke of one path (combined; tiny-skia
    /// handles them as one render-target traversal).
    pub const FILL_STROKE: &str = "fill_stroke";
    /// `Surface::draw_label` - upright glyph run at an anchor.
    pub const LABEL: &str = "label";
    /// `Surface::draw_follow_label` - per-glyph polyline-following label.
    pub const FOLLOW_LABEL: &str = "follow_label";
    /// `Surface::draw_symbol` - point-anchored marker symbol.
    pub const SYMBOL: &str = "symbol";
    /// `Surface::draw_pattern` - non-procedural fill (image / svg pattern).
    pub const PATTERN: &str = "pattern";
    /// `Surface::draw_raster` - composite a decoded raster tile.
    pub const RASTER: &str = "raster";
}

/// Bounded label values for `mars_manifest_reject_total{reason}`. Keeps
/// cardinality flat regardless of the underlying error string.
pub mod reject_reason {
    pub const BACKWARDS_VERSION: &str = "backwards_version";
    pub const UNSUPPORTED_FORMAT_VERSION: &str = "unsupported_format_version";
    pub const PARSE_ERROR: &str = "parse_error";
    pub const INVALID_SNAPSHOT: &str = "invalid_snapshot";
    pub const VALIDATION_ERROR: &str = "validation_error";
    pub const HASH_MISMATCH: &str = "hash_mismatch";
    pub const IO_ERROR: &str = "io_error";
}

/// Bounded label values for `mars_compiler_rebalance_runs_total{outcome}`.
pub mod rebalance_outcome {
    pub const OK: &str = "ok";
    pub const ERROR: &str = "error";
}

/// Bounded label values for `mars_compiler_binding_truncate_total{reason}`.
/// Every truncate the compiler issues during a cycle must classify under
/// one of these labels so cardinality stays flat.
pub mod truncate_reason {
    /// source emitted `ChangeEvent::Truncate` for the binding.
    pub const CHANGE_EVENT: &str = "change_event";
    /// the dirty-page set for this binding exceeded the configured
    /// per-binding ceiling, so the cycle escalated to a single rebuild.
    pub const DIRTY_CEILING: &str = "dirty_ceiling";
    /// a hilbert key fell outside every page range and
    /// `MissingPagePolicy::Truncate` resolved the gap by re-deriving the
    /// binding from source.
    pub const MISSING_PAGE: &str = "missing_page";
}

/// Bounded label values for
/// `mars_compiler_binding_rebuild_duration_seconds{kind}`. A binding
/// rebuild is either a full truncate (delegating to the unified compile
/// pipeline) or an incremental refresh against the prior page set.
pub mod binding_rebuild_kind {
    pub const TRUNCATE: &str = "truncate";
    pub const INCREMENTAL: &str = "incremental";
}

/// Bounded label values for
/// `mars_compiler_binding_rebuild_failures_total{reason}`. Reason is the
/// short kind of the `CompilerError` variant that propagated.
pub mod binding_rebuild_failure_reason {
    pub const SOURCE: &str = "source";
    pub const STORE: &str = "store";
    pub const COMPILE: &str = "compile";
    pub const OTHER: &str = "other";
    /// the source flagged the binding as degraded for this cycle (failed
    /// preflight on a rebind, absent from the publication, etc.); the
    /// cycle skipped its rebuild and preserved prior pages.
    pub const BINDING_UNHEALTHY: &str = "binding_unhealthy";
}

/// Bucket an HTTP status into one of `2xx/3xx/4xx/5xx/other`. We deliberately
/// drop the exact code from the metric label to keep cardinality bounded:
/// emitting raw status codes multiplies by interface (and any future label),
/// which is the canonical Prometheus footgun. Specific codes belong in logs
/// and traces, not in metric labels.
pub mod status_class {
    pub const C2XX: &str = "2xx";
    pub const C3XX: &str = "3xx";
    pub const C4XX: &str = "4xx";
    pub const C5XX: &str = "5xx";
    pub const OTHER: &str = "other";

    pub fn bucket(status: u16) -> &'static str {
        match status {
            200..=299 => C2XX,
            300..=399 => C3XX,
            400..=499 => C4XX,
            500..=599 => C5XX,
            _ => OTHER,
        }
    }
}

/// Strongly-typed Prometheus metrics facade. Cheap to clone (`Arc` inside).
///
/// Hides the underlying `Registry` and individual metric handles; callers can
/// only emit through the typed methods, which keeps label cardinality bounded.
#[derive(Clone)]
pub struct Metrics {
    inner: Arc<MetricsInner>,
}

struct MetricsInner {
    registry: Registry,
    request_total: IntCounterVec,
    request_duration: HistogramVec,
    manifest_version: IntGauge,
    manifest_reject_total: IntCounterVec,
    compiler_change_events: IntCounter,
    compiler_dirty_cells: IntCounter,
    compiler_rebuild_duration: Histogram,
    compiler_window_lag: Gauge,
    compiler_publish_retries: IntCounter,
    compiler_sidecar_threshold_warnings: IntCounterVec,
    compiler_rebalance_runs: IntCounterVec,
    capabilities_rebuild_failures: IntCounter,
    label_seconds: Histogram,
    render_feature_unstyled: IntCounterVec,
    compiler_features_unmatched: IntCounterVec,
    adapter_error_total: IntCounterVec,
    compiler_binding_truncate: IntCounterVec,
    compiler_missing_page: IntCounterVec,
    compiler_binding_rebuild_failures: IntCounterVec,
    compiler_binding_rebuild_duration: HistogramVec,
    render_stage_seconds: HistogramVec,
    render_paint_subsystem_seconds: HistogramVec,
    local_cache_requests_total: IntCounterVec,
    store_origin_request_seconds: HistogramVec,
    render_admission_wait_seconds: Histogram,
    render_in_flight_pixels: IntGauge,
    render_encode_seconds: HistogramVec,
    render_layers_per_request: Histogram,
    render_pages_per_request: Histogram,
    render_response_bytes: HistogramVec,
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metrics").finish_non_exhaustive()
    }
}

impl Metrics {
    /// Build a new metrics facade with a fresh registry.
    pub fn new() -> Result<Self, ObservabilityError> {
        let registry = Registry::new();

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
        let manifest_reject_total = IntCounterVec::new(
            Opts::new(
                metrics::MANIFEST_REJECT_TOTAL,
                "total manifest snapshots rejected by the runtime",
            ),
            &["reason"],
        )?;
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
        let render_feature_unstyled = IntCounterVec::new(
            Opts::new(
                metrics::RENDER_FEATURE_UNSTYLED,
                "total features dropped at render time because their class chain resolved to no stylesheet entry",
            ),
            &["layer"],
        )?;
        let compiler_features_unmatched = IntCounterVec::new(
            Opts::new(
                metrics::COMPILER_FEATURES_UNMATCHED,
                "total features dropped at compile time because no layer's class chain matched",
            ),
            &["binding"],
        )?;
        let adapter_error_total = IntCounterVec::new(
            Opts::new(
                metrics::ADAPTER_ERROR_TOTAL,
                "total errors surfaced by adapter Backend variants, labelled by adapter and kind",
            ),
            &["adapter", "kind"],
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

        registry.register(Box::new(request_total.clone()))?;
        registry.register(Box::new(request_duration.clone()))?;
        registry.register(Box::new(manifest_version.clone()))?;
        registry.register(Box::new(manifest_reject_total.clone()))?;
        registry.register(Box::new(compiler_change_events.clone()))?;
        registry.register(Box::new(compiler_dirty_cells.clone()))?;
        registry.register(Box::new(compiler_rebuild_duration.clone()))?;
        registry.register(Box::new(compiler_window_lag.clone()))?;
        registry.register(Box::new(compiler_publish_retries.clone()))?;
        registry.register(Box::new(compiler_sidecar_threshold_warnings.clone()))?;
        registry.register(Box::new(compiler_rebalance_runs.clone()))?;
        registry.register(Box::new(capabilities_rebuild_failures.clone()))?;
        registry.register(Box::new(label_seconds.clone()))?;
        registry.register(Box::new(render_feature_unstyled.clone()))?;
        registry.register(Box::new(compiler_features_unmatched.clone()))?;
        registry.register(Box::new(adapter_error_total.clone()))?;
        registry.register(Box::new(compiler_binding_truncate.clone()))?;
        registry.register(Box::new(compiler_missing_page.clone()))?;
        registry.register(Box::new(compiler_binding_rebuild_failures.clone()))?;
        registry.register(Box::new(compiler_binding_rebuild_duration.clone()))?;
        registry.register(Box::new(render_stage_seconds.clone()))?;
        registry.register(Box::new(render_paint_subsystem_seconds.clone()))?;
        registry.register(Box::new(local_cache_requests_total.clone()))?;
        registry.register(Box::new(store_origin_request_seconds.clone()))?;
        registry.register(Box::new(render_admission_wait_seconds.clone()))?;
        registry.register(Box::new(render_in_flight_pixels.clone()))?;
        registry.register(Box::new(render_encode_seconds.clone()))?;
        registry.register(Box::new(render_layers_per_request.clone()))?;
        registry.register(Box::new(render_pages_per_request.clone()))?;
        registry.register(Box::new(render_response_bytes.clone()))?;
        // process collector: CPU, RSS, open FDs, start time. linux pulls
        // from /proc; non-linux registers but reports nothing.
        registry.register(Box::new(prometheus::process_collector::ProcessCollector::for_self()))?;

        Ok(Self {
            inner: Arc::new(MetricsInner {
                registry,
                request_total,
                request_duration,
                manifest_version,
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
                store_origin_request_seconds,
                render_admission_wait_seconds,
                render_in_flight_pixels,
                render_encode_seconds,
                render_layers_per_request,
                render_pages_per_request,
                render_response_bytes,
            }),
        })
    }

    /// Record one completed HTTP request.
    pub fn observe_request(&self, interface: &str, status: u16, duration: Duration) {
        self.inner
            .request_total
            .with_label_values(&[interface, status_class::bucket(status)])
            .inc();
        self.inner
            .request_duration
            .with_label_values(&[interface])
            .observe(duration.as_secs_f64());
    }

    /// Set the active manifest version gauge.
    pub fn set_manifest_version(&self, version: u64) {
        // gauge is i64 internally; manifest versions are monotonic and small in
        // practice, but saturate on overflow rather than wrap.
        let v = i64::try_from(version).unwrap_or(i64::MAX);
        self.inner.manifest_version.set(v);
    }

    /// Increment the manifest reject counter for `reason`. Use the constants
    /// in [`reject_reason`] so labels stay bounded.
    pub fn inc_manifest_reject(&self, reason: &str) {
        self.inner.manifest_reject_total.with_label_values(&[reason]).inc();
    }

    /// Increment the compiler change-event counter.
    pub fn inc_compiler_change_events(&self) {
        self.inner.compiler_change_events.inc();
    }

    /// Increment the compiler dirty-cell counter by `n`.
    pub fn inc_compiler_dirty_cells(&self, n: u64) {
        self.inner.compiler_dirty_cells.inc_by(n);
    }

    /// Record one compiler rebuild duration.
    pub fn observe_compiler_rebuild_duration(&self, duration: Duration) {
        self.inner.compiler_rebuild_duration.observe(duration.as_secs_f64());
    }

    /// Set the compiler change-feed window lag gauge.
    pub fn set_compiler_window_lag(&self, duration: Duration) {
        self.inner.compiler_window_lag.set(duration.as_secs_f64());
    }

    /// Increment the compiler publish-retry counter.
    pub fn inc_compiler_publish_retries(&self) {
        self.inner.compiler_publish_retries.inc();
    }

    /// Increment the page-membership sidecar threshold-warning counter for
    /// `binding`. Operators see this metric when the encoded sidecar
    /// crosses the configured size warning threshold.
    pub fn inc_compiler_sidecar_threshold_warning(&self, binding: &str) {
        self.inner
            .compiler_sidecar_threshold_warnings
            .with_label_values(&[binding])
            .inc();
    }

    /// Increment the opportunistic-rebalance run counter. `outcome` is
    /// `"ok"` on success (including no-op publishes) and `"error"` when the
    /// run returns an error. Use the constants in
    /// [`rebalance_outcome`] to keep label cardinality bounded.
    pub fn inc_compiler_rebalance_run(&self, outcome: &str) {
        self.inner.compiler_rebalance_runs.with_label_values(&[outcome]).inc();
    }

    /// Increment the binding-truncate counter for `(binding, reason)`. Use
    /// the constants in [`truncate_reason`] so label cardinality is bounded.
    pub fn inc_compiler_binding_truncate(&self, binding: &str, reason: &str) {
        self.inner
            .compiler_binding_truncate
            .with_label_values(&[binding, reason])
            .inc();
    }

    /// Increment the missing-page counter for `binding`.
    pub fn inc_compiler_missing_page(&self, binding: &str) {
        self.inner.compiler_missing_page.with_label_values(&[binding]).inc();
    }

    /// Increment the per-binding rebuild-failure counter for
    /// `(binding, reason)`. Use the constants in
    /// [`binding_rebuild_failure_reason`] to keep label cardinality bounded.
    pub fn inc_compiler_binding_rebuild_failure(&self, binding: &str, reason: &str) {
        self.inner
            .compiler_binding_rebuild_failures
            .with_label_values(&[binding, reason])
            .inc();
    }

    /// Record one per-binding rebuild duration. `kind` is one of the
    /// constants in [`binding_rebuild_kind`]. Observed for both success
    /// and failure paths so concurrent throughput is measurable
    /// regardless of `BindingFailurePolicy`.
    pub fn observe_compiler_binding_rebuild_duration(&self, kind: &str, duration: Duration) {
        self.inner
            .compiler_binding_rebuild_duration
            .with_label_values(&[kind])
            .observe(duration.as_secs_f64());
    }

    /// Increment the capabilities rebuild failure counter.
    pub fn inc_capabilities_rebuild_failures(&self) {
        self.inner.capabilities_rebuild_failures.inc();
    }

    /// Record one label collision-pass duration.
    pub fn observe_label_seconds(&self, duration: Duration) {
        self.inner.label_seconds.observe(duration.as_secs_f64());
    }

    /// Record one render-pipeline stage duration. `stage` MUST be one of the
    /// constants in [`render_stage`] so label cardinality stays bounded.
    ///
    /// Under the `bench` feature an additional `case` label is attached,
    /// drawn from [`bench_case::current`] (tokio task-local) with a
    /// thread-local fallback for observations made on the rayon pool.
    /// Unset case resolves to `"default"`.
    pub fn observe_render_stage(&self, stage: &str, duration: Duration) {
        #[cfg(feature = "bench")]
        {
            let case = bench_case::current().unwrap_or_else(|| "default".to_owned());
            self.inner
                .render_stage_seconds
                .with_label_values(&[stage, case.as_str()])
                .observe(duration.as_secs_f64());
        }
        #[cfg(not(feature = "bench"))]
        {
            self.inner
                .render_stage_seconds
                .with_label_values(&[stage])
                .observe(duration.as_secs_f64());
        }
    }

    /// Record one paint-subsystem draw-call duration. `subsystem` MUST be one
    /// of the constants in [`paint_subsystem`] so label cardinality stays
    /// bounded. Called per `Surface` method invocation in the rasteriser.
    pub fn observe_paint_subsystem(&self, subsystem: &str, duration: Duration) {
        self.inner
            .render_paint_subsystem_seconds
            .with_label_values(&[subsystem])
            .observe(duration.as_secs_f64());
    }

    /// Increment the unstyled-feature counter for `layer`. Called when a
    /// feature's class chain resolves to no stylesheet entry; the runtime
    /// drops the feature rather than painting a diagnostic colour.
    pub fn inc_render_feature_unstyled(&self, layer: &str, n: u64) {
        self.inner.render_feature_unstyled.with_label_values(&[layer]).inc_by(n);
    }

    /// Increment the compiler unmatched-feature counter for `binding`. Called
    /// when a row is dropped at emit time because no layer's class chain
    /// matched it; keeps the geometry payload tight and avoids paying the
    /// `feature_unstyled` cost on every subsequent render.
    pub fn inc_compiler_features_unmatched(&self, binding: &str, n: u64) {
        self.inner
            .compiler_features_unmatched
            .with_label_values(&[binding])
            .inc_by(n);
    }

    /// Increment the adapter error counter. `adapter` is a stable short label
    /// from [`adapter`]; `kind` is a stable adapter-defined short string,
    /// typically the `what` carried by the adapter's `Backend` error variant.
    /// Both labels MUST be bounded-cardinality strings - never raw error
    /// messages or anything sourced from user input.
    pub fn inc_adapter_error(&self, adapter: &str, kind: &str) {
        self.inner.adapter_error_total.with_label_values(&[adapter, kind]).inc();
    }

    /// Increment the local-cache outcome counter. Use the constants in
    /// [`cache_outcome`] to keep label cardinality bounded.
    pub fn inc_local_cache_request(&self, outcome: &str) {
        self.inner
            .local_cache_requests_total
            .with_label_values(&[outcome])
            .inc();
    }

    /// Record one origin (upstream object-store) request duration. Adapter
    /// and op MUST come from [`adapter`] and [`store_op`] respectively.
    pub fn observe_store_origin_request(&self, adapter: &str, op: &str, duration: Duration) {
        self.inner
            .store_origin_request_seconds
            .with_label_values(&[adapter, op])
            .observe(duration.as_secs_f64());
    }

    /// Record one pixel-budget admission wait inside `Runtime::render`.
    pub fn observe_render_admission_wait(&self, duration: Duration) {
        self.inner.render_admission_wait_seconds.observe(duration.as_secs_f64());
    }

    /// Bump the in-flight pixels gauge by `n`. Pair every `add` with a
    /// matching `sub` via an RAII guard so the gauge can't leak.
    pub fn add_render_in_flight_pixels(&self, n: i64) {
        self.inner.render_in_flight_pixels.add(n);
    }

    /// Decrement the in-flight pixels gauge by `n`.
    pub fn sub_render_in_flight_pixels(&self, n: i64) {
        self.inner.render_in_flight_pixels.sub(n);
    }

    /// Record one encode duration. `format` MUST be one of the values
    /// returned by `ImageFormat::metric_label()`.
    pub fn observe_render_encode(&self, format: &str, duration: Duration) {
        self.inner
            .render_encode_seconds
            .with_label_values(&[format])
            .observe(duration.as_secs_f64());
    }

    /// Record one layers-per-request sample.
    pub fn observe_render_layers_per_request(&self, n: usize) {
        self.inner.render_layers_per_request.observe(n as f64);
    }

    /// Record one pages-per-request sample (sum across layers).
    pub fn observe_render_pages_per_request(&self, n: usize) {
        self.inner.render_pages_per_request.observe(n as f64);
    }

    /// Record one encoded-response-bytes sample. `format` MUST be one of
    /// the values returned by `ImageFormat::metric_label()`.
    pub fn observe_render_response_bytes(&self, format: &str, n: usize) {
        self.inner
            .render_response_bytes
            .with_label_values(&[format])
            .observe(n as f64);
    }

    /// Encode the current registry as Prometheus text exposition format.
    pub fn encode_text(&self) -> Result<String, ObservabilityError> {
        let encoder = TextEncoder::new();
        let mut buf = Vec::new();
        encoder.encode(&self.inner.registry.gather(), &mut buf)?;
        String::from_utf8(buf).map_err(|e| ObservabilityError::Registry(prometheus::Error::Msg(e.to_string())))
    }
}

#[cfg(test)]
mod tests;
