//! stable label values + metric name constants. names land in dashboards
//! so changes are public-API breaks; the const modules below are the
//! single source of truth for both the registry-side names and the
//! type-safe call sites in [`crate::Metrics`].

/// Stable metric names for the metrics actually exposed by [`crate::Metrics`].
/// Names land in dashboards, so the public surface here mirrors the facade
/// exactly; only metrics with a typed setter belong in this module.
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
    /// Gauge of unix-seconds at the moment the runtime swapped to the
    /// current manifest. Dashboards plot `time() - manifest_loaded_at_seconds`
    /// to detect stuck runtimes that have not picked up a publish in N hours.
    pub const MANIFEST_LOADED_AT_SECONDS: &str = "mars_manifest_loaded_at_seconds";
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

    /// Counter labelled by `kind` ("page" | "class" | "computed") and
    /// `outcome` ("hit" | "miss" | "eviction") tracking the decoded-page LRU
    /// cache in the runtime render path. Warm-cache renders are dominated by
    /// hit rate on this cache; the eviction count surfaces capacity pressure
    /// before the hit rate visibly drops.
    pub const DECODE_CACHE_REQUESTS_TOTAL: &str = "mars_decode_cache_requests_total";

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

    /// Histogram labelled by `layer` tracking per-layer render duration.
    /// Opt-in (cardinality risk for catalogs with thousands of layers); the
    /// metric is absent from `/metrics` when the registration flag is off.
    pub const LAYER_RENDER_SECONDS: &str = "mars_layer_render_seconds";

    /// Histogram of pages fetched per render request (sum across layers).
    /// The May 2026 perf review established paint p50→p95 spread is
    /// workload-driven; this surfaces the same signal at /metrics.
    pub const RENDER_PAGES_PER_REQUEST: &str = "mars_render_pages_per_request";

    /// Histogram labelled by `format` tracking encoded response byte size.
    /// Bytes-per-request moves with viewport pixel count, scene density and
    /// encode format choice; ship-time visibility helps catch regressions
    /// in any of those axes.
    pub const RENDER_RESPONSE_BYTES: &str = "mars_render_response_bytes";

    /// Per-protocol error counters keyed by `code` (the snake_case variant
    /// name of the protocol's error enum). Splits today's coarse
    /// `mars_request_total{status="4xx"}` bucket into actionable categories
    /// (e.g. `missing_param` vs `unsupported_format` vs `filter_parse_error`)
    /// so a spike in one bucket does not get lost in the aggregate. Label
    /// cardinality is bounded by the enum surface.
    pub const WMS_ERROR_TOTAL: &str = "mars_wms_error_total";
    pub const WMTS_ERROR_TOTAL: &str = "mars_wmts_error_total";
    pub const WFS_ERROR_TOTAL: &str = "mars_wfs_error_total";
    pub const OGC_FEATURES_ERROR_TOTAL: &str = "mars_ogc_features_error_total";
    pub const OGC_MAPS_ERROR_TOTAL: &str = "mars_ogc_maps_error_total";
    pub const OGC_TILES_ERROR_TOTAL: &str = "mars_ogc_tiles_error_total";
    pub const OGC_STYLES_ERROR_TOTAL: &str = "mars_ogc_styles_error_total";

    /// Counter labelled by `op` (see [`super::features_op`]), `collection`,
    /// and `status` (see [`super::status_class`]) tracking WFS + OGC API
    /// Features requests. One label vocabulary across both protocols so a
    /// single dashboard panel covers the whole feature-delivery surface.
    pub const FEATURES_REQUESTS_TOTAL: &str = "mars_features_requests_total";

    /// Histogram labelled by `collection` tracking the wall-clock duration of
    /// one feature query against the upstream PostgreSQL pool (the
    /// `FeatureSource::query_items` call). Excludes encode and HTTP framing.
    pub const FEATURES_QUERY_SECONDS: &str = "mars_features_query_seconds";

    /// Gauge of currently-checked-out PostgreSQL connections held by the
    /// feature-source pool. Pairs with [`FEATURES_QUERY_SECONDS`] to
    /// distinguish pool saturation from slow queries.
    pub const FEATURES_DB_POOL_IN_USE: &str = "mars_features_db_pool_in_use";

    /// Counter labelled by `collection` tracking total rows returned to
    /// clients across feature queries. Tracks payload weight independently
    /// of request count so dense collections show up next to chatty ones.
    pub const FEATURES_ROWS_RETURNED: &str = "mars_features_rows_returned";
}

/// Bounded label values for `mars_adapter_error_total{adapter}`. Adapter
/// crates should reference these constants rather than free-form strings so
/// label cardinality stays bounded.
pub mod adapter {
    pub const POSTGRES: &str = "postgres";
    pub const STORE_FS: &str = "store_fs";
    pub const STORE_S3: &str = "store_s3";
    pub const STORE_GCS: &str = "store_gcs";
    pub const STORE_AZURE: &str = "store_azure";
    pub const RENDER: &str = "render";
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
    /// Per-layer pixmap composite onto the request canvas. Observed once
    /// per request in the parallel render path.
    pub const COMPOSITE: &str = "composite";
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

/// Bounded label values for `mars_decode_cache_requests_total{kind}`. One
/// per cached decoded-section family in the runtime render path.
pub mod decode_cache_kind {
    /// page-level: `SpatialIndex` + per-slot `FeatureGeom` table for the
    /// geometry artifact addressed by `PageEntry::content_hash`.
    pub const PAGE: &str = "page";
    /// class sidecar: decoded `ClassResolver` (per-slot class index + style
    /// refs table).
    pub const CLASS: &str = "class";
    /// computed-attrs sidecar: decoded per-slot computed fill rgba.
    pub const COMPUTED: &str = "computed";
}

/// Bounded label values for `mars_decode_cache_requests_total{outcome}`.
pub mod decode_cache_outcome {
    pub const HIT: &str = "hit";
    pub const MISS: &str = "miss";
    pub const EVICTION: &str = "eviction";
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

/// Bounded label values for `mars_features_requests_total{op}`. Each value
/// names one logical operation across WFS 2.0 and OGC API - Features so a
/// single counter covers both protocols and dashboards do not have to know
/// which surface served the request.
pub mod features_op {
    // wfs 2.0
    pub const WFS_GET_CAPABILITIES: &str = "wfs_get_capabilities";
    pub const WFS_DESCRIBE_FEATURE_TYPE: &str = "wfs_describe_feature_type";
    pub const WFS_GET_FEATURE: &str = "wfs_get_feature";
    pub const WFS_GET_PROPERTY_VALUE: &str = "wfs_get_property_value";
    pub const WFS_LIST_STORED_QUERIES: &str = "wfs_list_stored_queries";
    pub const WFS_DESCRIBE_STORED_QUERIES: &str = "wfs_describe_stored_queries";
    // ogc api - features
    pub const OGC_FEATURES_LANDING: &str = "ogc_features_landing";
    pub const OGC_FEATURES_CONFORMANCE: &str = "ogc_features_conformance";
    pub const OGC_FEATURES_COLLECTIONS: &str = "ogc_features_collections";
    pub const OGC_FEATURES_COLLECTION: &str = "ogc_features_collection";
    pub const OGC_FEATURES_QUERYABLES: &str = "ogc_features_queryables";
    pub const OGC_FEATURES_SCHEMA: &str = "ogc_features_schema";
    pub const OGC_FEATURES_ITEMS: &str = "ogc_features_items";
    pub const OGC_FEATURES_ITEM: &str = "ogc_features_item";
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
