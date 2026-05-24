//! MARS observability primitives.
//!
//! Stable names for metrics (so dashboards survive code refactors), the
//! tracing-subscriber bootstrap, the JSON log formatter wiring, and the
//! Prometheus [`Metrics`] facade.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{KeyValue, global};
use opentelemetry_otlp::{Protocol, SpanExporter, WithExportConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use opentelemetry_semantic_conventions::resource as semconv_resource;
use prometheus::{Encoder, TextEncoder};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

mod inner;
mod metric_names;

use inner::MetricsInner;

pub use metric_names::{
    adapter, binding_rebuild_failure_reason, binding_rebuild_kind, cache_outcome, decode_cache_kind,
    decode_cache_outcome, features_op, metrics, paint_subsystem, rebalance_outcome, reject_reason, render_stage,
    status_class, store_op, truncate_reason,
};

#[derive(Debug, thiserror::Error)]
pub enum ObservabilityError {
    #[error("subscriber init error")]
    Subscriber(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("metrics registry error: {0}")]
    Registry(#[from] prometheus::Error),
    #[error("otlp exporter init error: {0}")]
    OtlpExporter(String),
}

/// OTLP tracing wiring. Built by the bin/composition root from
/// `config.observability.tracing` + `config.service.name` and handed to
/// [`init_tracing`]. This crate intentionally does not depend on
/// `mars-config`; the bins shape the values.
#[derive(Debug, Clone)]
pub struct OtlpSettings {
    /// Collector endpoint. Honoured as-is. Scheme decides transport:
    /// `http://` / `https://` => HTTP/protobuf; anything else (e.g. bare
    /// `host:4317`, `grpc://`) => tonic gRPC.
    pub endpoint: String,
    /// Head sampler ratio in `[0.0, 1.0]`. `None` => always-on. Clamped on
    /// init; values outside the range round to the nearest bound.
    pub sample_ratio: Option<f64>,
    /// `service.name` resource attribute on every span. Conventionally the
    /// MARS service slug (`cfg.service.name`).
    pub service_name: String,
    /// Optional `service.version` resource attribute. Defaults to the
    /// crate's `CARGO_PKG_VERSION` at init when `None`.
    pub service_version: Option<String>,
}

/// Initialise the global tracing subscriber.
///
/// `log_level` is read from `config.observability.log_level`; when present it
/// takes precedence over `RUST_LOG`. When both are absent the default is
/// `info`. JSON output when `json` is true (matches
/// `observability.log_format: json`).
///
/// When `otlp` is `Some`, the subscriber additionally bridges into an
/// OpenTelemetry tracer that exports spans to the configured collector;
/// existing `tracing::Span` instances (including the `req_id` span the HTTP
/// layer opens per request) propagate without further changes.
pub fn init_tracing(
    json: bool,
    log_level: Option<&str>,
    otlp: Option<&OtlpSettings>,
) -> Result<(), ObservabilityError> {
    let filter = if let Some(level) = log_level {
        EnvFilter::new(level)
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    };

    // each layer carries its own filter clone so the resulting boxed list
    // composes against `Registry` directly; layering an `EnvFilter` over the
    // base registry separately would force every subsequent layer to be
    // generic over the wrapped subscriber type, which the boxed otel layer
    // cannot satisfy.
    let fmt_layer: Box<dyn Layer<Registry> + Send + Sync> = if json {
        Box::new(
            tracing_subscriber::fmt::layer()
                .json()
                .with_filter(clone_filter(&filter)?),
        )
    } else {
        Box::new(tracing_subscriber::fmt::layer().with_filter(clone_filter(&filter)?))
    };
    let mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>> = vec![fmt_layer];
    if let Some(s) = otlp {
        layers.push(Box::new(install_otlp_provider(s)?.with_filter(filter)));
    }

    tracing_subscriber::registry()
        .with(layers)
        .try_init()
        .map_err(|e| ObservabilityError::Subscriber(Box::new(e)))
}

/// `EnvFilter` doesn't implement `Clone` directly; rebuild via the directive
/// string. `unwrap_or_else` keeps the fallback aligned with the same `info`
/// default the primary builder uses.
fn clone_filter(src: &EnvFilter) -> Result<EnvFilter, ObservabilityError> {
    let serialised = src.to_string();
    Ok(EnvFilter::try_new(serialised).unwrap_or_else(|_| EnvFilter::new("info")))
}

/// Install a global OTLP-backed `SdkTracerProvider` and return a tracing
/// layer that bridges `tracing::Span` instances into it. Picks transport
/// from the endpoint URL scheme.
fn install_otlp_provider(
    settings: &OtlpSettings,
) -> Result<tracing_opentelemetry::OpenTelemetryLayer<Registry, opentelemetry_sdk::trace::Tracer>, ObservabilityError> {
    let exporter = build_span_exporter(&settings.endpoint)?;

    let service_version = settings
        .service_version
        .clone()
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    let resource = Resource::builder()
        .with_attributes([
            KeyValue::new(semconv_resource::SERVICE_NAME, settings.service_name.clone()),
            KeyValue::new(semconv_resource::SERVICE_VERSION, service_version),
        ])
        .build();

    let sampler = match settings.sample_ratio {
        None => Sampler::AlwaysOn,
        Some(r) if r >= 1.0 => Sampler::AlwaysOn,
        Some(r) if r <= 0.0 => Sampler::AlwaysOff,
        Some(r) => Sampler::TraceIdRatioBased(r),
    };

    let provider = SdkTracerProvider::builder()
        .with_batch_exporter(exporter)
        .with_resource(resource)
        .with_sampler(sampler)
        .build();

    let tracer = provider.tracer("mars");
    // global provider keeps the batch processor alive for the process
    // lifetime; without this set, child crates calling `global::tracer`
    // would silently get a no-op tracer.
    global::set_tracer_provider(provider);

    Ok(tracing_opentelemetry::layer().with_tracer(tracer))
}

fn build_span_exporter(endpoint: &str) -> Result<SpanExporter, ObservabilityError> {
    let use_http = endpoint.starts_with("http://") || endpoint.starts_with("https://");
    let builder = if use_http {
        SpanExporter::builder()
            .with_http()
            .with_endpoint(endpoint)
            .with_protocol(Protocol::HttpBinary)
            .build()
    } else {
        SpanExporter::builder().with_tonic().with_endpoint(endpoint).build()
    };
    builder.map_err(|e| ObservabilityError::OtlpExporter(e.to_string()))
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

/// Construction-time options for [`Metrics`]. Controls registration of
/// metrics that are off by default because of cardinality risk. A metric
/// kept off here is absent from the `/metrics` exposition entirely (not
/// registered with the Prometheus registry); the corresponding emit calls
/// turn into cheap no-ops.
#[derive(Debug, Clone, Copy, Default)]
pub struct MetricsOptions {
    /// Register `mars_layer_render_seconds{layer}`. Off by default: with
    /// thousands of layers in a catalog the time-series count multiplies
    /// against every other layer label (and Prometheus retention costs go
    /// with it). Operators turn it on for diagnosis windows.
    pub per_layer_render_histogram: bool,
}

/// Strongly-typed Prometheus metrics facade. Cheap to clone (`Arc` inside).
///
/// Hides the underlying `Registry` and individual metric handles; callers can
/// only emit through the typed methods, which keeps label cardinality bounded.
#[derive(Clone)]
pub struct Metrics {
    inner: Arc<MetricsInner>,
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metrics").finish_non_exhaustive()
    }
}

impl Metrics {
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

    /// Set the manifest-loaded-at gauge to the current wall-clock time in
    /// unix-seconds. Co-located with `set_manifest_version` at every manifest
    /// swap so dashboards plotting `time() - manifest_loaded_at_seconds` see
    /// a fresh "age" reading on each activation.
    pub fn set_manifest_loaded_at_now(&self) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        self.inner.manifest_loaded_at_seconds.set(secs);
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
    /// drawn from `bench_case::current` (tokio task-local) with a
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

    /// Increment the decoded-page LRU outcome counter. `kind` MUST be one of
    /// the constants in [`decode_cache_kind`] and `outcome` one of
    /// [`decode_cache_outcome`].
    pub fn inc_decode_cache(&self, kind: &str, outcome: &str) {
        self.inner
            .decode_cache_requests_total
            .with_label_values(&[kind, outcome])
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

    /// Record one per-layer render duration. No-op when the per-layer
    /// histogram is disabled via [`MetricsOptions`]; callers do not need to
    /// gate the call themselves.
    pub fn observe_layer_render(&self, layer: &str, duration: std::time::Duration) {
        if let Some(h) = self.inner.layer_render_seconds.as_ref() {
            h.with_label_values(&[layer]).observe(duration.as_secs_f64());
        }
    }

    /// Record one encoded-response-bytes sample. `format` MUST be one of
    /// the values returned by `ImageFormat::metric_label()`.
    pub fn observe_render_response_bytes(&self, format: &str, n: usize) {
        self.inner
            .render_response_bytes
            .with_label_values(&[format])
            .observe(n as f64);
    }

    /// Increment the per-protocol error counter. `code` MUST be a stable,
    /// bounded-cardinality short string - the snake_case variant name of the
    /// protocol's error enum. Free-form strings (raw user input, `to_string`
    /// output) MUST NOT be passed here.
    pub fn inc_wms_error(&self, code: &str) {
        self.inner.wms_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_wmts_error(&self, code: &str) {
        self.inner.wmts_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_wfs_error(&self, code: &str) {
        self.inner.wfs_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_ogc_features_error(&self, code: &str) {
        self.inner.ogc_features_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_ogc_maps_error(&self, code: &str) {
        self.inner.ogc_maps_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_ogc_tiles_error(&self, code: &str) {
        self.inner.ogc_tiles_error_total.with_label_values(&[code]).inc();
    }

    /// See [`Self::inc_wms_error`].
    pub fn inc_ogc_styles_error(&self, code: &str) {
        self.inner.ogc_styles_error_total.with_label_values(&[code]).inc();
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
