// Deployment
//
// "Where / how to run it" half of the service definition. Carries
// env-shaped
// state: source DSNs, artifact store endpoint, cache config,
// observability,
// runtime/compiler tuning, and the cluster-default reprojection
// allowlist.
package mars_schema_generated

import "list"

#Deployment: {
	@jsonschema(schema="https://json-schema.org/draft/2020-12/schema")

	// Artifact store and on-disk cache settings.
	artifacts!: #Artifacts

	// Compiler settings (incremental window, etc).
	compiler?: #Compiler

	// Observability settings.
	observability?: #Observability

	// Renderer / encoder settings.
	render?: #Render

	// Cluster-default reprojection allowlist. Narrowed by
	// [`RenderDefinition::reprojection`] at [`compose`] time via
	// intersection.
	reprojection?: #Reprojection

	// Configured data sources (DSN, change_feed, bootstrap, pool
	// tuning,
	// vectorfile cache_dir/polling).
	sources?: [...#Source]

	// Post-compile tile-export jobs (output paths are
	// deployment-shaped).
	tile_export?: [...#TileExport]

	// Local artifact cache config.
	#ArtifactCache: {
		// Max disk size as a unit-suffixed literal (`50GiB`).
		max_size!: string

		// Cache directory.
		path!: string

		// When true, the cache treats the content-hashed key path as
		// authority
		// and verifies each artifact only once per process via BLAKE3.
		// Cuts
		// hot-path cost on hits at the price of skipping bit-rot
		// detection
		// after the first verification.
		//
		// Default: true. Cache writes are atomic and content-addressed,
		// so a
		// per-hit rehash is safety theatre against bit-rot. Operators
		// concerned
		// about silent disk corruption can flip this off.
		trust_path_hash?: bool
		...
	}

	// Long-term artifact store config.
	#ArtifactStore: {
		// Azure storage-account name. Required for `type: azure` unless
		// `use_emulator` is set.
		account?: null | string

		// Permit plaintext (non-TLS) `http://` endpoints for object
		// stores. Off
		// by default; required to allow `http://` so a typo in production
		// cannot
		// silently drop TLS. Useful for local minio/moto fixtures only.
		allow_http?: bool

		// When true, fall back to non-atomic manifest publish if the
		// backend
		// does not support conditional put. Defaults to false (fail
		// loudly).
		allow_non_atomic_publish?: bool

		// Bucket name for object stores.
		bucket?: null | string

		// Backend-specific compatibility profile. When set, normalises
		// the
		// individual flags above to the values the named backend requires
		// (see `apply_compatibility_profile`). Authoritative on apply:
		// the
		// profile wins over any value previously deserialised into the
		// individual flags so the chosen profile is internally
		// consistent.
		compatibility?: matchN(>=1, [#StoreCompatibility, null])

		// Override conditional-put behaviour in the object_store S3
		// client.
		// `etag` (default) uses If-Match / If-None-Match. `disabled`
		// turns
		// conditional puts off entirely, which is needed for backends
		// such as
		// Garage that do not enforce these headers.
		conditional_put?: null | string

		// Azure container name. Required for `type: azure`. (`bucket`
		// stays
		// the s3/gcs term; azure keeps its native `container` here so the
		// schema reads naturally per backend.)
		container?: null | string

		// Endpoint URL for object stores.
		endpoint?: null | string

		// Filesystem path for `type: fs`.
		path?: null | string

		// Key prefix for object stores.
		prefix?: null | string

		// GCS service-account JSON key file path. Overrides the default
		// credential chain (env / ADC / metadata) when set.
		service_account_path?: null | string

		// Store kind (`s3`, `fs`, ...).
		type!: string

		// Azure-only: target the local Azurite emulator instead of real
		// Azure.
		// Mutually exclusive with `account` (overrides it when set).
		use_emulator?: bool
		...
	}

	// Artifact storage configuration.
	#Artifacts: {
		// Local on-disk cache.
		cache!: #ArtifactCache

		// Long-term artifact store.
		store!: #ArtifactStore
		...
	}

	// What to do when one binding's rebuild fails inside an
	// incremental
	// cycle. Affects only the incremental-cycle path; snapshot and
	// rebalance
	// still surface failures verbatim.
	//
	// Under [`BindingFailurePolicy::Isolate`] (default), a failed
	// binding's
	// prior pages remain in the published manifest. The
	// source_version IS
	// still advanced (the change feed is per-cycle, not per-binding),
	// so
	// events for the failed binding are lost relative to the
	// in-process
	// view - drift accumulates until the next reconciliation cycle
	// repairs
	// it (capped by `compiler.reconcile_max_age` when set).
	#BindingFailurePolicy: matchN(1, ["isolate", "fail_cycle"])

	// Catalog-provisioning surface. Names and schemas listed here are
	// exactly
	// what `mars setup` will CREATE and what `mars teardown` will
	// DROP. The
	// publication and slot names themselves live on [`ChangeFeed`] so
	// the
	// subscriber and bootstrap cannot drift.
	#Bootstrap: {
		// Login role to provision with REPLICATION + SELECT on the listed
		// schemas.
		role!: string

		// Schemas whose tables are published. Must be non-empty.
		schemas!: [...string]
		...
	}

	// Change-feed configuration.
	#ChangeFeed: {
		// Per-cluster WAL retention ceiling for the slot, as a byte-size
		// literal
		// (e.g. `16GiB`). Maps to PostgreSQL's server-level
		// `max_slot_wal_keep_size`
		// GUC (PG >= 13): once a lagging slot's retained WAL exceeds this
		// bound,
		// PostgreSQL invalidates the slot instead of letting `pg_wal`
		// grow
		// unbounded and filling the source disk. There is no per-slot
		// equivalent,
		// so bootstrap sets this cluster-wide via `ALTER SYSTEM` when it
		// has
		// superuser, and otherwise surfaces it as a `mars setup`
		// recommendation.
		// Defaults to [`DEFAULT_MAX_SLOT_WAL_KEEP`] when unset.
		max_slot_wal_keep?: null | string

		// Polling interval for the polling fallback.
		poll_interval?: null | string

		// Logical replication publication name.
		publication?: null | string

		// Logical replication slot name.
		slot?: null | string

		// Change-feed kind (e.g. `pgoutput`, `polling`).
		type!: string
		...
	}

	// Configuration knobs for the COG raster source adapter. COG
	// locators are
	// usually `s3://` / `gs://` / `https://` and need no extra knobs;
	// this
	// struct exists to surface the `allow_http` opt-in for plain
	// `http://`
	// upstreams, mirroring the `vectorfile.allow_http` precedent on
	// the
	// vector-file source.
	#CogClient: {
		// Allow plain `http://` COG locators (no TLS). Defaults to false;
		// only
		// set to true if the operator explicitly intends to fetch tiles
		// over
		// an unencrypted channel.
		allow_http?: bool
		...
	}

	// Compiler settings.
	#Compiler: {
		// What to do when one binding's rebuild fails mid-cycle. The
		// default
		// ([`BindingFailurePolicy::Isolate`]) keeps the failure local
		// (logs,
		// meters, leaves the binding's prior pages in the published
		// manifest,
		// continues with other bindings); `FailCycle` makes the first
		// failure
		// abort the whole cycle. See [`BindingFailurePolicy`] for the
		// trade-offs.
		binding_failure_policy?: #BindingFailurePolicy

		// Number of bindings compiled concurrently. Governs both the
		// snapshot
		// pipeline (whole-binding compile) and the incremental cycle's
		// per-binding rebuild dispatch (truncate-class and incremental
		// rebuilds inside one cycle). Each in-flight binding holds one
		// pooled source connection (`REPEATABLE READ` for snapshot's
		// `CompileSession`, a short-lived checkout for incremental
		// `stream_rows_by_id`), so `source.pool.max_size` must allow at
		// least this many concurrent checkouts plus headroom for sidecar
		// /
		// object-store I/O. Snapshot and cycle never co-execute, so one
		// budget covers both. Also sizes the pass-2 spill open-file
		// budget,
		// which scales with this value.
		//
		// When unset, the compiler self-sizes it to
		// `min(available_parallelism(), smallest postgis source pool
		// max_size)`.
		// An explicit value below that optimum is honored verbatim
		// (operators
		// deliberately throttling DB load); an explicit value *above* the
		// smallest pool ceiling is clamped down to that ceiling with a
		// warning
		// rather than failing the config. Setting it explicitly to `0` is
		// a
		// config error (use `None` to auto-size instead).
		compile_binding_parallelism?: null | int & >=0

		// Hard ceiling on transient compile-scratch disk usage summed
		// across
		// all in-flight bindings. When unset the governor admits up to a
		// generous fallback (64 GiB) so existing deployments behave as
		// before; setting this lower makes the disk-spill paths
		// backpressure
		// rather than ENOSPC. Unit-suffixed byte literal (`32GiB`).
		compile_disk_budget_bytes?: null | string

		// Soft trigger threshold for pass-2 disk spill, per binding. Pass
		// 2
		// streams the whole table once per binding and buckets rows into
		// the
		// planned pages; pages eager-flush on completion. When the summed
		// footprint of partially-filled in-memory pages crosses this
		// threshold, the compiler spills all current partial buffers to
		// per-page files under [`compile_spill_dir`] and continues. Pages
		// that complete before the trigger fires never touch disk.
		// Unit-suffixed byte literal (`256MiB`).
		//
		// [`compile_spill_dir`]: Self::compile_spill_dir
		compile_in_flight_pages_budget_bytes?: string

		// Hard ceiling on pass-2 RAM allocation, summed across the whole
		// compile pipeline (all in-flight bindings). When unset, the
		// compiler
		// self-sizes against the active cgroup memory limit: 70% of the
		// limit
		// minus a 512 MiB OS / runtime reservation. Outside a cgroup the
		// fallback is 2 GiB. Unit-suffixed byte literal (`4GiB`).
		//
		// Treat as "throughput knob": setting this lower makes pass 2
		// spill
		// more aggressively to disk; it never crashes the process.
		compile_memory_budget_bytes?: null | string

		// Per-page hydrated-row working-set ceiling enforced during
		// pass-2
		// page assembly (rebuild and bootstrap-from-plan). Crossing this
		// ceiling trips [`CompilerError::ScratchBudgetExceeded`].
		// Unit-suffixed byte literal (`256MiB`).
		//
		// [`CompilerError::ScratchBudgetExceeded`]:
		// https://docs.rs/mars-compiler
		compile_page_working_set_bytes?: string

		// Hard ceiling on pass-1 page-planner allocation
		// (`row_count × size_of::<PlanRow>()`). Crossing this ceiling
		// trips
		// [`CompilerError::BootstrapPlanTooLarge`] before the planner
		// allocates beyond it. Unit-suffixed byte literal (`8GiB`).
		//
		// [`CompilerError::BootstrapPlanTooLarge`]:
		// https://docs.rs/mars-compiler
		compile_plan_budget_bytes?: string

		// Directory used as scratch for pass-2 disk spill files. Each
		// binding
		// gets a uniquely-named subdirectory underneath, removed at
		// session
		// end (success or failure). When unset, resolves to
		// `${TMPDIR}/mars-compile-spill`. The directory must be writable
		// and
		// have headroom for the worst-case spilled hydrated payload
		// across
		// concurrent bindings - typical sizing is a few GiB per spilling
		// binding, multiplied by [`compile_binding_parallelism`].
		//
		// [`compile_binding_parallelism`]:
		// Self::compile_binding_parallelism
		compile_spill_dir?: null | string

		// Optional directory that supplies bitmap files referenced from
		// styles
		// as `FillPaint::Image { name }`. The compiler bundles them into
		// the
		// manifest's `image_artifact` so the runtime resolves the names
		// without out-of-band coordination. When unset, configs that
		// reference
		// image fills fail compile with a typed error.
		images_dir?: null | string

		// Per-binding ceiling on the dirty-page set produced by one
		// incremental
		// cycle. When a binding's incremental-dirty page count exceeds
		// the
		// ceiling (e.g. under WAL replay storms or after a long compiler
		// outage), the binding is escalated to a single truncate-class
		// rebuild
		// instead of N per-page rebuilds. Same end state, bounded work.
		// `None` disables the ceiling; setting it explicitly to `0` is a
		// config
		// error (use `None` instead).
		incremental_dirty_page_ceiling_per_binding?: null | int & >=0

		// Opportunistic rebalance settings (split / merge under size or
		// bbox-dilation drift).
		rebalance?: #Rebalance

		// Wall-clock floor on reconciliation cadence: if the last
		// successful
		// reconcile for a binding is older than this, force a reconcile
		// on the
		// next cycle regardless of `reconcile_every_cycles`. Caps drift
		// after
		// leader churn / restart, which resets the in-memory cycle
		// counter.
		// Unit-suffixed duration (`2h`, `30min`). `None` disables the
		// floor.
		reconcile_max_age?: null | string

		// Window over which incremental change events are batched before
		// publishing a manifest. Unit-suffixed duration (`5min`, `30s`).
		window?: string
		...
	}

	// PNG encoder preset. `fast` keeps fdeflate's ultra-fast path
	// paired with
	// the upstream adaptive filter heuristic - sub-millisecond encode
	// for
	// typical tile sizes. `balanced` and `compact` switch to
	// `Filter::NoFilter`
	// (which the adaptive heuristic cannot select but is optimal for
	// vector-rendered map content) and crank deflate, trading encode
	// CPU
	// for noticeably smaller payloads. Choose `balanced` or `compact`
	// when
	// CDN egress dominates the cost profile.
	#Compression: matchN(1, ["fast", "balanced", "compact"])

	// CRS authority code, e.g. `EPSG:25832`. dedup axis.
	#CrsCode: string

	// stable layer identifier inside a service. dedup axis.
	#LayerId: string

	// Observability settings.
	#Observability: {
		// Opt-in escape hatch: allow `debug_pprof_listen` to bind a
		// non-loopback
		// address. Off by default; setting `true` emits a WARN log at
		// startup
		// naming the explicit policy override. Use only when an external
		// network
		// policy or auth layer in front of MARS gates access to the pprof
		// port.
		debug_pprof_allow_non_loopback?: bool

		// Debug profiling listen address (e.g. `127.0.0.1:9095`). When
		// `Some` and
		// the binary is built with the `pprof` cargo feature, the runtime
		// binds
		// a second listener exposing `/debug/pprof/profile` and
		// `/debug/pprof/flamegraph`. Validation refuses non-loopback
		// addresses
		// unless `debug_pprof_allow_non_loopback` is set; pprof reveals
		// stack
		// traces and memory layouts, so the default keeps it
		// cluster-internal.
		debug_pprof_listen?: null | string

		// `json` or `text`.
		log_format?: null | string

		// `info`, `debug`, ...
		log_level?: null | string

		// Prometheus listen address.
		metrics_listen?: null | string

		// Register `mars_layer_render_seconds{layer}`. Off by default:
		// layer is
		// an unbounded label and dense catalogs balloon the time-series
		// count.
		// Enable for a diagnosis window, not as a steady-state setting.
		per_layer_render_histogram?: bool

		// OTLP tracing config.
		tracing?: matchN(>=1, [#TracingConfig, null])
		...
	}

	// Configuration knobs for the PMTiles raster source adapter.
	// Mirrors the
	// `cog_client` shape — PMTiles locators are usually `s3://` /
	// `gs://` /
	// `https://` and need no extra knobs; this struct exists to
	// surface the
	// `allow_http` opt-in for plain `http://` upstreams.
	#PmtilesClient: {
		// Allow plain `http://` PMTiles locators (no TLS). Defaults to
		// false;
		// only set to true if the operator explicitly intends to fetch
		// tiles
		// over an unencrypted channel.
		allow_http?: bool
		...
	}

	// PostGIS-backed source configuration.
	#PostgisBackend: {
		// Optional catalog-provisioning surface consumed by `mars setup`
		// /
		// `mars teardown`. When set, names and schemas declared here are
		// the
		// single source of truth across deployment shapes (CLI,
		// operator-driven
		// bootstrap Job, manual SQL).
		bootstrap?: matchN(>=1, [#Bootstrap, null])

		// Optional change-feed configuration.
		change_feed?: matchN(>=1, [#ChangeFeed, null])

		// Database connection string.
		dsn!: string

		// Connection-pool tuning. Defaults are conservative and
		// adapter-specific.
		pool?: #SourcePool
		...
	}

	// Opportunistic rebalance settings. Rebalance is
	// decoupled from the hot edit path; it runs at most once per
	// binding per
	// maintenance window or on operator command.
	#Rebalance: {
		// Whether the periodic rebalance window is active. Off by default
		// (opportunistic-only; operator command path remains usable).
		enabled?: bool

		// Cadence of the rebalance window. Unit-suffixed duration (`1d`,
		// `12h`).
		window?: string
		...
	}

	// Renderer / encoder configuration.
	#Render: {
		// Object-store client knobs for COG raster sources. One adapter
		// is
		// shared across every COG-backed raster collection in the
		// process.
		cog_client?: #CogClient

		// PNG encoder preset. `fast` (default) prioritises encode
		// latency;
		// `balanced` and `compact` trade higher encode CPU for noticeably
		// smaller payloads.
		compression?: #Compression

		// CPU thread pool size for encode. Partitioned from
		// `render_pool_size`
		// so a slow PNG / WebP encode does not starve paint workers under
		// load.
		// `0` (the default) auto-sizes to `max(1, available_parallelism()
		// / 2)`
		// clamped to 4 threads.
		encode_pool_size?: int & >=0

		// JPEG quality, 1-100. Defaults to 85.
		jpeg_quality?: int & <=255 & >=0

		// Maximum number of page artifacts fetched concurrently per layer
		// during a single render. The render and GFI paths preserve
		// page-key
		// order across the fetch fan-out, so this caps in-flight store /
		// cache pressure without affecting determinism. Must be `>= 1`.
		page_fetch_concurrency?: int & >=0

		// Total in-flight raw-pixmap memory budget across all concurrent
		// renders,
		// expressed as a unit-suffixed byte literal (`512MiB`). The
		// runtime
		// converts to a permit count of pixels (bytes / 4) and a render
		// reserves
		// `width * height` permits for its lifetime. When unset, the
		// runtime
		// self-sizes against the active cgroup memory limit: 40% of the
		// limit
		// minus a 256 MiB reservation. Outside a cgroup the fallback is
		// 512 MiB.
		pixel_budget?: null | string

		// Object-store client knobs for PMTiles raster sources. One
		// adapter is
		// shared across every PMTiles-backed raster collection in the
		// process.
		pmtiles_client?: #PmtilesClient

		// CPU thread pool size for paint. Runs on a dedicated rayon pool
		// so the
		// tokio async workers stay free for I/O while the rasteriser is
		// busy.
		// `0` (the default) self-sizes via
		// `std::thread::available_parallelism()`.
		render_pool_size?: int & >=0

		// HTTP client knobs for XYZ raster sources. One client is shared
		// across
		// every XYZ-backed raster collection in the process.
		xyz_client?: #XyzClient
		...
	}

	// Reprojection allowlist.
	#Reprojection: {
		// Allowed CRS authority codes.
		allowlist?: [...#CrsCode]
		...
	}

	// One configured data source. Multiple sources can coexist in the
	// same
	// service (e.g. a postgis source alongside a vectorfile source)
	// and each
	// layer binding picks which one feeds it via
	// [`super::layer::SourceBinding::source`].
	#Source: matchN(1, [#PostgisBackend & {
		type!: "postgis"
		...
	}, #VectorFileBackend & {
		type!: "vector_file"
		...
	}]) & {
		// Stable identifier referenced by per-layer bindings. Must be
		// unique
		// across the `sources:` list. Defaults to [`DEFAULT_SOURCE_ID`]
		// when
		// the YAML omits it (single-source configs).
		id?: #SourceId

		// CRS the source delivers to the compiler. For file-based sources
		// whose
		// on-disk CRS differs from this, the adapter is expected to
		// reproject
		// before emitting WKB.
		native_crs!: #CrsCode
		...
	}

	// Stable identifier for a configured source. Each entry in
	// `Config.sources`
	// carries a unique `id`; per-layer bindings reference it to route
	// to the
	// right backend.
	#SourceId: string

	// Connection-pool tuning surface for source adapters. All fields
	// are optional;
	// adapters fall back to library defaults when a value is not set.
	#SourcePool: {
		// Replication-only: max time the worker will wait for the
		// consumer to
		// accept a committed batch. Stalls past this budget abort the
		// subscription
		// so the upstream slot does not pin pg WAL indefinitely.
		batch_send_timeout_secs?: null | int & >=0

		// Bound on concurrent in-flight queries pipelined on a single
		// connection
		// when fetching a batch of cells. Adapters apply a small default
		// when unset.
		fetch_concurrency?: null | int & >=0

		// Maximum number of connections held by the pool.
		max_size?: null | int & >=0

		// Recycle (idle) timeout in seconds; an idle connection past this
		// age is
		// discarded on next checkout.
		recycle_timeout_secs?: null | int & >=0

		// Per-statement timeout in milliseconds; applied via `SET
		// statement_timeout`
		// on every checkout.
		statement_timeout_ms?: null | int & >=0
		...
	}

	// Named compatibility profile for object-store backends that
	// diverge from
	// strict S3 semantics. Selecting a profile is shorthand for the
	// canonical
	// flag tuple the backend needs (no per-flag fiddling required).
	#StoreCompatibility: "garage"

	// Post-compile tile-export job. Each entry renders one layer's
	// pyramid over
	// a bbox + zoom range against a declared tile-matrix-set and
	// streams the
	// tiles into a single-file sink (MBTiles / PMTiles). Purely
	// additive: a
	// config without `tile_export` behaves exactly as before.
	#TileExport: {
		// Extent to cover, in the TMS CRS, as `[min_x, min_y, max_x,
		// max_y]`.
		bbox!: list.MaxItems(4) & [...number] & [_, _, _, _, ...]

		// Encoded tile format. Defaults to PNG.
		format?: #TileExportFormat

		// Layer to render. Must be declared in `layers`.
		layer!: #LayerId

		// Human-readable name; lands verbatim in the sink metadata.
		name!: string

		// Output file path for the sink (clobbered if it exists).
		output!: string

		// Sink backend the pyramid is written to.
		sink!: #TileExportSink

		// Tile-matrix-set id from `tile_matrix_sets`. Supplies CRS,
		// origin, tile
		// size, and per-level scale denominators the pyramid walk needs.
		tile_matrix_set!: string

		// Inclusive zoom range `[lo, hi]`; both levels must exist in the
		// TMS.
		zoom!: list.MaxItems(2) & [...int & >=0] & [_, _, ...]
		...
	}

	// Encoded tile format for an export. Mirrors the renderer's
	// [`ImageFormat`]
	// but carries a snake_case wire form so configs read naturally;
	// the domain
	// enum derives no `JsonSchema`, so a config-local type keeps the
	// schema gate
	// happy without leaking a derive into `mars-types`.
	#TileExportFormat: matchN(1, ["png", "png8", "jpeg", "webp"])

	// Single-file tile-archive backend a [`TileExport`] writes to.
	#TileExportSink: matchN(1, ["mbtiles", "pmtiles"])

	// OTLP tracing configuration.
	#TracingConfig: {
		// OTLP collector endpoint.
		endpoint!: string

		// Sample rate.
		sample_rate?: null | number

		// Tracing kind (`otlp`).
		type!: string
		...
	}

	// Vector-file source configuration. The actual files are
	// addressed per
	// binding via `uri:` / `format:` / `source_crs:`; this block
	// carries only
	// adapter-wide settings (cache location, polling cadence).
	#VectorFileBackend: {
		// Allow plain `http://` URIs through the HTTP backend. Defaults
		// to
		// false: object_store's HttpBuilder rejects http URIs unless this
		// is
		// explicitly opted into, mirroring the secure-by-default posture
		// operators expect. Set to true for internal-network file servers
		// that do not terminate TLS.
		allow_http?: bool

		// Local on-disk cache root. Keyed by (uri, etag); repeated
		// compile
		// passes reuse cached bodies. Required.
		cache_dir!: string

		// Cache size cap. Unit-suffixed byte literal (e.g. `"8GiB"`).
		// None =
		// uncapped (cache grows until full disk).
		cache_max_size?: null | string

		// Polling interval for the etag-based change feed. When set, the
		// adapter HEADs each tracked URI on this cadence and emits a
		// `Rebind`
		// event when the etag changes. None disables the change feed
		// (snapshot-only).
		poll_interval?: null | string
		...
	}

	// HTTP client configuration for the XYZ raster source adapter.
	// The adapter
	// itself imposes no defaults; the bin's composition root reads
	// these values
	// and feeds them into the `reqwest::ClientBuilder`. Durations are
	// humantime
	// strings (`"30s"`, `"1min"`); the empty string falls back to the
	// default.
	#XyzClient: {
		// TCP / TLS connect timeout. Defaults to `10s`.
		connect_timeout?: string

		// End-to-end request timeout (sent -> body received). Defaults to
		// `30s`.
		timeout?: string

		// User-Agent header sent on every tile request. Public XYZ
		// servers (OSM,
		// Stadia, ...) typically require an identifying UA and may 429 /
		// 403 a
		// missing one. Defaults to `"mars-tile-fetcher/<crate-version>"`.
		user_agent?: string
		...
	}
	...
}
