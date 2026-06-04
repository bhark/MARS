// Config
//
// Top-level service configuration. Wire-format target for
// `Config::load`
// and the runtime-facing struct consumed by `bin/mars`. Also the
// composition
// target of `compose(RenderDefinition, Deployment)`.
package mars_schema_generated

import "list"

#Config: {
	@jsonschema(schema="https://json-schema.org/draft/2020-12/schema")

	// Artifact store and on-disk cache settings.
	artifacts!: #Artifacts

	// Compiler settings (incremental window, etc).
	compiler?: #Compiler

	// External interface toggles (WMS / WMTS / final tile cache).
	interfaces!: #Interfaces

	// Layer definitions.
	layers?: [...#Layer]

	// Observability settings.
	observability?: #Observability

	// Renderer / encoder settings.
	render?: #Render

	// Reprojection allowlist.
	reprojection?: #Reprojection

	// Scale-band definitions used by the compiler.
	scales!: #Scales

	// Service identity and capabilities metadata.
	service!: #ServiceMeta

	// Configured data sources. Each carries a unique id; per-layer
	// bindings
	// reference it to pick the backend that feeds them. Multiple
	// sources of
	// different (or the same) kind may coexist - e.g. a postgis
	// source for
	// CDC-friendly tables alongside a vectorfile source pulling
	// FlatGeobuf
	// from an object store.
	sources?: [...#Source]

	// Named styles, keyed by reference name.
	styles?: [string]: #StyleEntry

	// Post-compile tile-export jobs. Empty (the default) leaves
	// behaviour
	// unchanged; each entry pre-renders a layer's pyramid into a
	// single-file
	// sink (MBTiles / PMTiles).
	tile_export?: [...#TileExport]

	// Named tile-matrix-set definitions for WMTS.
	tile_matrix_sets?: [string]: #TileMatrixSet

	// Postal address fields. Matches MapServer `ows_address*` keys
	// 1:1.
	#Address: {
		city?:              string
		country?:           string
		postcode?:          string
		state_or_province?: string
		street?:            string
		type?:              string
		...
	}

	// Anchor position keyword for a label bbox. Names where the
	// geometry's
	// representative point sits on the label's bbox: `Uc`
	// (upper-centre)
	// anchors the bbox's top-centre to the point, so the label
	// appears below.
	// `Auto` defers selection to the collision pass which tries the
	// eight
	// perimeter positions in mapserver order. Mirrors mapserver's
	// `POSITION`.
	#AnchorPosition: "ul" | "uc" | "ur" | "cl" | "cc" | "cr" | "ll" | "lc" | "lr" | "auto"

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

	// `<Attribution>` block for a layer. All fields optional.
	#Attribution: {
		logo?: matchN(>=1, [#LogoUrl, null])
		online_resource?: null | string
		title?:           string
		...
	}

	// `(name, href)` pair for `<AuthorityURL>` elements. Used at both
	// the
	// service/root-layer scope (via [`ServiceWms::authorities`]) and
	// per-layer
	// scope (via [`super::LayerOws::authorities`]).
	#AuthorityRef: {
		href!: string
		name!: string
		...
	}

	// Single scale band entry.
	#Band: {
		// Exclusive upper bound on the scale denominator covered by this
		// band:
		// the threshold itself falls into the next band.
		max_denom_exclusive!: int & >=0

		// Band name.
		name!: string
		...
	}

	#Bbox: {
		max_x!: number
		max_y!: number
		min_x!: number
		min_y!: number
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

	// Per-pass compositing operator. Mirrors mapserver's `COMPOSITE
	// COMPOP`
	// scalar. `SourceOver` is the canonical "draw on top" default and
	// is
	// omitted from authored YAML. The renderer maps these onto the
	// underlying
	// rasteriser's blend-mode enum (tiny-skia today).
	#BlendMode: "source-over" | "multiply" | "screen" | "overlay" | "darken" | "lighten"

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

	// bucket policy for a dimension. each policy projects to a SQL
	// bucket
	// expression in the source adapter and to a per-bucket page-set
	// in the
	// compiler.
	#BucketSpec: matchN(1, [{
		kind!: "none"
		...
	}, {
		// duration string. validated at config-load time.
		duration!: string
		kind!:     "iso8601"
		...
	}, {
		kind!: "step"

		// finite, > 0.
		step!: number
		...
	}])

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

	// Channel selection: source-raster band -> rasteriser channel.
	//
	// SLD names bands by string; we keep the authored name and let
	// the source
	// adapter resolve it. For RGB sources `Rgb` selects three bands;
	// for
	// single-band sources `Gray` picks one (typically interpreted via
	// a
	// `ColorMap`).
	#ChannelSelection: matchN(1, [{
		kind!:   "gray"
		source!: string
		...
	}, {
		blue!:  string
		green!: string
		kind!:  "rgb"
		red!:   string
		...
	}])

	// Layer class.
	#Class: {
		// "Else" branch: fires only when no prior class (in source order)
		// matched. mutually exclusive with `when:` (validator rejects
		// classes
		// that set both). Mirrors MapServer's `CLASS EXPRESSION /./` /
		// `EXPRESSION "*"` idiom and SLD's `ElseFilter`. omitted on the
		// wire
		// when false so existing configs and golden fixtures stay
		// byte-identical.
		is_else?: bool

		// Per-class label override. When a class matches, this label
		// fully
		// replaces the layer-level `Layer.label` for the matched feature.
		// Classes without a label fall back to `Layer.label`. Mirrors
		// MapServer
		// CLASS-level LABEL blocks.
		label?: matchN(>=1, [#LayerLabel, null])

		// Class identifier.
		name!: string

		// Per-class scale window. Mirrors MapServer CLASS MINSCALEDENOM /
		// MAXSCALEDENOM: a class is active only when the rendering scale
		// denominator falls in `[min, max)`. When unset the class follows
		// the
		// layer's own scale window.
		scale?: matchN(>=1, [#ScaleWindow, null])

		// Style: either a `{ ref: name }` or an inline geometry style.
		style!: #ClassStyle

		// Title shown in legends.
		title?: string

		// `when:` filter expression. Parsed by [`mars_expr::parse`].
		when?: null | string
		...
	}

	// Style attachment for a class. Wire form is internally tagged on
	// `type:`:
	// `type: ref` for a named reference, `type: inline` for a single
	// embedded
	// style, `type: passes` for an ordered multi-pass stack.
	// Single-pass and
	// `Inline` are equivalent on the render path; `Passes` declares
	// an explicit
	// ordered list (fill + stroke + marker etc.) that the runtime
	// emits one
	// `DrawOp` per pass in declared order.
	#ClassStyle: matchN(1, [{
		// Name of the style entry referenced.
		name!: string
		type!: "ref"
		...
	}, #Style & {
		type!: "inline"
		...
	}, {
		// Ordered list of style passes emitted per feature.
		passes!: [...#Style]
		type!: "passes"
		...
	}])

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

	// Colour ramp: ordered stops over a scalar pixel value. The
	// renderer reads
	// the source pixel value (after `ChannelSelection` +
	// `ContrastEnhancement`),
	// finds the bracketing stops, and produces the output colour
	// according to
	// `mode`.
	//
	// `stops` is kept in author-supplied order; the renderer expects
	// ascending
	// `value` and treats out-of-order or duplicate stops as authoring
	// errors.
	#ColorMap: {
		mode!: #ColorMapMode
		stops!: [...#ColorMapStop]
		...
	}

	// How values between two stops are coloured.
	#ColorMapMode: matchN(1, ["ramp", "intervals", "values"])

	// One stop on a [`ColorMap`]. `opacity` defaults to `1.0`; when
	// authored
	// it overrides the stop colour's own alpha so SLD's per-entry
	// opacity
	// composes with the symbol-wide `opacity` predictably.
	#ColorMapStop: {
		colour!:  #Colour
		label?:   null | string
		opacity?: null | number
		value!:   number
		...
	}

	// Colour parsed from one of:
	// - `#rrggbb` / `#rrggbbaa`
	// - css3 named colours (case-insensitive, e.g. `red`,
	// `SteelBlue`)
	// - `rgb(r, g, b)` / `rgba(r, g, b, a)` with components 0-255 or
	// 0-100%, a in 0..=1
	// - `hsl(h, s%, l%)` / `hsla(h, s%, l%, a)` with h in degrees, a
	// in 0..=1
	//
	// Serialises back to the canonical `#rrggbb` form when alpha is
	// opaque,
	// `#rrggbbaa` otherwise.
	#Colour: string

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

	// Full operator contact block. All fields optional; empty fields
	// drop out of
	// the emitted XML. Mirrors MapServer's `ows_contact*` /
	// `ows_address*` keys.
	#ContactInfo: {
		address?:      #Address
		email?:        string
		fax?:          string
		organization?: string
		person?:       string
		phone?:        string
		position?:     string
		...
	}

	// SLD `ContrastEnhancement`. `Normalize` stretches the dynamic
	// range to
	// `[0, 1]`; `Histogram` is a histogram-equalisation hint; `Gamma`
	// applies
	// `out = in^(1/gamma)`. Authored `Normalize`/`Histogram` carry no
	// extra
	// parameters at the SLD layer; `Gamma` carries one positive
	// scalar.
	#ContrastEnhancement: matchN(1, [{
		kind!: "normalize"
		...
	}, {
		kind!: "histogram"
		...
	}, {
		kind!:  "gamma"
		value!: number
		...
	}])

	// CORS policy. `allow_origins = ["*"]` advertises a wildcard
	// origin;
	// otherwise the listed exact origins are reflected when the
	// request
	// `Origin` header matches.
	#CorsConfig: {
		// HTTP methods exposed to cross-origin requests. Defaults to GET
		// and
		// HEAD which is what WMS / WMTS need.
		allow_methods?: [...string]

		// Permitted origins. Use `["*"]` for a wildcard policy or an
		// explicit
		// list of `scheme://host[:port]` strings. Empty = effectively no
		// origins allowed; configure `interfaces.cors: null` to disable
		// instead.
		allow_origins!: [...string]

		// `Access-Control-Max-Age` value in seconds. `None` omits the
		// header
		// (browsers fall back to their own default, typically 5 seconds).
		max_age_seconds?: null | int & >=0
		...
	}

	// CRS authority code, e.g. `EPSG:25832`. dedup axis.
	#CrsCode: string

	// Per-decimation-level rules driving page emission for one
	// binding.
	// Each level produces a render set (geometry pruned by
	// `geometry_min_size_m`, simplified to `vertex_tolerance_m`) and
	// a label
	// set (candidates retained at or above `label_min_priority`).
	#DecimationLevelConfig: {
		// Drop features whose bbox-diagonal is below this threshold at
		// this level.
		geometry_min_size_m!: number

		// Retain label candidates at or above this priority at this
		// level.
		label_min_priority!: int & >=0

		// Decimation level index. Level 0 is the raw (canonical)
		// materialisation.
		level!: int & <=255 & >=0

		// Douglas-Peucker tolerance in canonical CRS units (metres for
		// the
		// metric CRSes mars-runtime requires).
		vertex_tolerance_m!: number
		...
	}

	// Polygon fill paint. `Solid` is a bare hex string on the wire;
	// `Hatch`,
	// `Image`, and the gradient variants are tagged maps. Dispatch is
	// exhaustive on purpose so a new variant breaks the build at
	// every match
	// site (see `docs/EXTENDING.md` principle 2).
	//
	// Procedural variants (`Solid`, `Hatch`, `LinearGradient`,
	// `RadialGradient`)
	// reach the renderer through `DrawOp::Path` and the `fill/`
	// dispatcher.
	// Non-procedural variants (`Image`, future `Svg`) reach the
	// renderer through
	// `DrawOp::Pattern` and the `pattern/` dispatcher; the runtime is
	// responsible
	// for picking the right DrawOp variant per fill paint.
	//
	// Gradient endpoint coordinates are normalised to the path's
	// axis-aligned
	// bounding box: `(0,0)` = top-left, `(1,1)` = bottom-right.
	// Radial gradients
	// scale `radius` by the bbox's longer extent. This matches SVG's
	// `gradientUnits="objectBoundingBox"` so authored configs are
	// independent of
	// the polygon's pixel size.
	#FillPaint: matchN(>=1, [string, #FillPaintSchemaTagged])

	#FillPaintSchemaTagged: matchN(1, [{
		colour!: #Colour
		kind!:   "solid"
		...
	}, {
		angle_deg!:  number
		colour!:     #Colour
		kind!:       "hatch"
		line_width!: number
		spacing!:    number
		...
	}, {
		kind!: "image"
		name!: string
		...
	}, {
		end!: list.MaxItems(2) & [...number] & [_, _, ...]
		kind!: "linear_gradient"
		start!: list.MaxItems(2) & [...number] & [_, _, ...]
		stops!: [...#GradientStop]
		...
	}, {
		center!: list.MaxItems(2) & [...number] & [_, _, ...]
		kind!:   "radial_gradient"
		radius!: number
		stops!: [...#GradientStop]
		...
	}])

	// Either a baked-in fill paint or a value expression that
	// resolves to a
	// colour at render time. Untagged serde: the wire form is
	// whichever variant
	// matches, so existing literal-fill configs stay byte-identical.
	#FillSpec: matchN(>=1, [#FillPaint, {
		[string]: string
	}])

	// Font discovery configuration. Controls which directories the
	// renderer
	// scans for TrueType faces, and whether the vendored DejaVu Sans
	// fallback
	// is registered last so labels never depend on system fontconfig.
	#Fonts: {
		// When true, append the vendored DejaVu Sans fallback. Defaults
		// to true.
		bundle_default?: bool

		// Directories to walk for `.ttf` / `.otf` faces.
		paths?: [...string]
		...
	}

	// Geometry transform applied at render time. Mirrors mapserver's
	// `GEOMTRANSFORM` for the vertex-extraction subset. The runtime
	// derives a
	// synthetic point set from the input geometry and stamps
	// `Style::marker`
	// (when set) at each derived position; line/polygon paint is
	// suppressed.
	#GeomTransform: matchN(1, ["start", "end", "vertices"])

	// One colour stop on a gradient. `offset` is in `[0.0, 1.0]`; the
	// renderer
	// clamps and sorts stops at lower-time so out-of-range or
	// unordered authored
	// values still produce a stable shader.
	#GradientStop: {
		colour!: #Colour
		offset!: number
		...
	}

	#Halo: {
		colour!: #Colour
		width!:  number
		...
	}

	// `(authority, value)` pair for `<Identifier
	// authority="...">value</Identifier>`.
	#IdentifierRef: {
		authority!: string
		value!:     string
		...
	}

	// `ows_include_items` policy controlling which attributes flow
	// into
	// GetFeatureInfo (and future WFS) output. Default is `All`.
	#IncludeItems: {
		mode?: #IncludeMode

		// Attribute names; only meaningful when `mode == Explicit`.
		names?: [...string]
		...
	}

	#IncludeMode: "all" | "none" | "explicit"

	// External interface toggles.
	#Interfaces: {
		// HTTP CORS policy. Absent disables CORS (today's behaviour);
		// present
		// mounts the configured origin / method allowlist on every route.
		cors?: matchN(>=1, [#CorsConfig, null])

		// OGC API - Features endpoint config.
		ogc_features?: #OgcFeaturesConfig

		// OGC API - Maps endpoint config.
		ogc_maps?: matchN(>=1, [#OgcMapsConfig, null])

		// OGC API - Styles endpoint config.
		ogc_styles?: matchN(>=1, [#OgcStylesConfig, null])

		// OGC API - Tiles endpoint config.
		ogc_tiles?: matchN(>=1, [#OgcTilesConfig, null])

		// Optional in-process per-IP rate limit. Absent (the default)
		// disables
		// the layer entirely. Intended as a runaway-client safety net; an
		// authenticating TLS ingress remains the primary throttle.
		rate_limit?: matchN(>=1, [#RateLimitConfig, null])

		// Final tile cache config.
		tile_cache?: matchN(>=1, [#TileCacheConfig, null])

		// WFS 2.0 endpoint config.
		wfs?: #WfsConfig

		// WMS endpoint config.
		wms?: matchN(>=1, [#WmsConfig, null])

		// WMTS endpoint config.
		wmts?: matchN(>=1, [#WmtsConfig, null])
		...
	}

	// Label-typed style.
	#LabelStyle: {
		// Horizontal alignment of lines within the multi-line block bbox.
		align?: #TextAlign

		// Label rotation in degrees, counter-clockwise. `None` defers to
		// the
		// placement-derived angle (zero for points/polygons, tangent for
		// lines).
		// `Some(NumericField::Static)` is a fixed rotation;
		// `Some(Attribute)`
		// sources the angle from a per-feature column at render time.
		// Mirrors
		// mapserver's `ANGLE <deg>` / `ANGLE [col]`.
		angle?: matchN(>=1, [#NumericField, null])
		fill!:        #Colour
		font_family!: string

		// Font size in pixels. `ScaledSize` so authored sizes can
		// attenuate
		// with the scale denom (LABEL.MINSIZE / MAXSIZE /
		// SYMBOLSCALEDENOM);
		// the renderer consumes the resolved `f32` via
		// `ResolvedLabelStyle`.
		font_size!: #ScaledSize

		// Skip the collision pass for this label - it is always placed,
		// and
		// remains a collision obstacle for lower-priority labels behind
		// it.
		// Mirrors mapserver's `FORCE`.
		force?: bool
		halo?: matchN(>=1, [#Halo, null])

		// Multiplier applied to the natural line height (`ascent +
		// descent`)
		// to determine the vertical stride between successive baselines.
		line_spacing?: number

		// Minimum spacing between this label's bbox and every other
		// placed
		// label's bbox, in pixels. Inflates the collision footprint; the
		// larger of the two neighbours' min_distance wins per pair.
		// Mirrors
		// mapserver's `MINDISTANCE` (post-7.2 pixel semantics).
		min_distance?: number

		// Offset in pixels applied after `position`. Canvas-frame for
		// axis-aligned labels, label-local frame (rotates with the run)
		// for
		// labels with a non-zero angle. Mirrors mapserver's `OFFSET dx
		// dy`.
		offset_px?: list.MaxItems(2) & [_, _, ...] & [number, number, ...]

		// When `false`, drop labels whose bbox extends past the canvas
		// edge.
		// Defaults to `false` to match mapserver's `PARTIALS` default.
		partials?: bool

		// Anchor keyword positioning the bbox relative to the geometry's
		// representative point. `Auto` defers to the collision pass which
		// walks the eight perimeter positions in mapserver order. Mirrors
		// mapserver's `POSITION`.
		position?: #AnchorPosition
		priority?: int & <=65535 & >=0

		// Maximum block width in pixels. When set, the text shaper
		// greedily
		// breaks on word boundaries to keep every line within
		// `wrap_width`.
		// `None` disables wrapping; explicit `\n` in the evaluated
		// template
		// always breaks regardless of this setting.
		wrap_width?: null | number
		...
	}

	// Style attachment for a label. Wire form mirrors
	// [`super::ClassStyle`]:
	// `type: ref` plus `name`, or `type: inline` plus all
	// `LabelStyle` fields flat.
	#LabelStyleAttach: matchN(1, [{
		// Name of the label style referenced.
		name!: string
		type!: "ref"
		...
	}, #LabelStyle & {
		type!: "inline"
		...
	}])

	// Per-layer label-survival policy across decimation levels.
	// at low zoom we may prune a feature's geometry but still want
	// its label. The
	// default `Independent` keeps the label candidate alive even when
	// geometry is
	// dropped at this level (prevents the floating town-name
	// regression).
	// `FollowGeometry` is the strict mode for layers where a label
	// without its
	// geometry is meaningless.
	#LabelSurvival: matchN(1, ["independent", "follow_geometry"])

	// Layer definition. Carries identity, geometry binding and
	// rendering data;
	// WMS-protocol metadata and per-operation gating live on
	// [`Self::wms`].
	#Layer: {
		// Long-form abstract.
		abstract?: string

		// Optional layer-wide bounding-box constraint.
		bbox?: matchN(>=1, [#Bbox, null])

		// Class list, top-down first-match-wins.
		classes?: [...#Class]

		// Optional dimension declarations (TIME / ELEVATION / DIM_*).
		// Each
		// entry partitions the layer's pages along one axis and surfaces
		// a
		// matching `<Dimension>` element in WMS capabilities plus a KVP
		// parameter on requests. Dimension-free layers leave this empty
		// and
		// behave exactly as before; emission is suppressed so existing
		// (dimension-free) layer JSON stays byte-identical.
		dimensions?: [...#LayerDimension]

		// Optional flat group string.
		group?: null | string

		// Optional label declaration.
		label?: matchN(>=1, [#LayerLabel, null])

		// Label-survival policy across decimation levels. Default
		// `Independent`
		// (label retained even when geometry is pruned at the level).
		label_survival?: #LabelSurvival

		// Stable layer identifier.
		name!: #LayerId

		// Per-layer OWS metadata + cross-protocol request gating.
		// Defaults to
		// an empty, permissive block when omitted.
		ows?: #LayerOws

		// Raster layer spec. Required when `kind == "raster"`; rejected
		// otherwise. Mutually exclusive with `sources`, `classes`, and
		// `label`.
		raster?: matchN(>=1, [#RasterLayerSpec, null])

		// Layer-wide scale window.
		scale?: matchN(>=1, [#ScaleWindow, null])

		// One or more source bindings. Required for vector layers; raster
		// layers
		// must leave this empty (their tile source lives under
		// `raster:`).
		sources?: [...#SourceBinding]

		// Optional per-feature template body for GetFeatureInfo
		// responses.
		// When set, every hit in this layer is rendered with the template
		// and
		// the rendered string replaces the default key/value table in
		// `text/plain` and `text/html` (and surfaces as a `"rendered"`
		// field
		// alongside `attrs` in `application/json`). Mirrors MapServer
		// `TEMPLATE "path.html"`. Identifier syntax is `{attr}`, matching
		// the
		// label-text template parser ([`mars_expr::parse_template`]).
		template?: null | string

		// Human-readable layer title.
		title?: string

		// Geometry kind (`polygon`, `line`, `point`).
		type!: string

		// Per-layer WMS metadata and request gating. Defaults to an
		// empty,
		// permissive block when omitted.
		wms?: #LayerWms
		...
	}

	// one dimension declaration. `name` identifies the WMS axis
	// (`TIME`,
	// `ELEVATION`, or `DIM_<name>`); `field` is the source-side
	// attribute the
	// compiler buckets rows on; `bucket` is the partitioning rule;
	// `default` is
	// the value the runtime falls back to when the WMS request omits
	// the
	// dimension; `resolve` controls the floor/exact/nearest pick when
	// the
	// requested value is not a bucket boundary.
	#LayerDimension: {
		// bucket policy. drives the SQL `date_trunc` / numeric step the
		// source
		// adapter projects per row and the bucket set advertised in
		// capabilities.
		bucket!: #BucketSpec

		// default value the runtime substitutes when the WMS request
		// omits
		// this dimension.
		default!: #LayerDimensionValue

		// source attribute the compiler buckets rows on. must appear in
		// the
		// binding's `attributes` list or be an alias the source can
		// project.
		field!: string

		// dimension name. `time`, `elevation`, or `custom: <name>` for
		// DIM_*.
		name!: #LayerDimensionName

		// pick policy when the WMS request value lands between bucket
		// boundaries. defaults to `floor` (matches WMS time conventions).
		resolve?: #ResolveMode

		// optional `units=` override surfaced through capabilities. when
		// omitted, defaults match the dimension kind: `ISO8601` for time,
		// `m`
		// for elevation, empty string for custom.
		unit?: null | string
		...
	}

	// wire form of [`DimensionName`]. authors write `name: time` (or
	// `elevation` / `custom: <name>`); the parser maps to the typed
	// domain
	// enum.
	#LayerDimensionName: matchN(1, ["time" | "elevation", close({
		custom!: string
	})])

	// wire form of [`DimensionValue`]. tagged so the parser steers
	// strings vs
	// numbers vs instants explicitly - YAML's loose typing would
	// otherwise
	// guess wrong on borderline tokens (e.g. `2026-05-23T14:00:00Z`
	// parsed as
	// a string is fine but `0` could be an instant or a number).
	#LayerDimensionValue: matchN(1, [{
		kind!:  "instant"
		value!: string
		...
	}, {
		kind!:  "number"
		value!: number
		...
	}, {
		kind!:  "text"
		value!: string
		...
	}])

	// stable layer identifier inside a service. dedup axis.
	#LayerId: string

	// Label declaration on a layer.
	#LayerLabel: {
		// Placement rules. When omitted, the layer geometry kind drives
		// the
		// default (see [`mars_style::default_placement`]).
		placement?: matchN(>=1, [#Placement, null])

		// Reference or inline label style.
		style!: #LabelStyleAttach

		// Text template (`"{column}"`).
		text!: string
		...
	}

	// Per-layer OWS metadata + cross-protocol request gating. Fields
	// here are
	// shared across every OWS-family protocol; WMS-only extras
	// (opaque,
	// advertised CRS list, GFI legacy opt-in) live on
	// [`super::LayerWms`].
	#LayerOws: {
		// MapServer `wms_attribution_*` block surfaced as `<Attribution>`
		// on the
		// layer.
		attribution?: matchN(>=1, [#Attribution, null])

		// Per-layer `<AuthorityURL>` entries. Override the service-level
		// set on
		// a per-layer basis.
		authorities?: [...#AuthorityRef]

		// Per-layer `<Identifier>` entries (1.3.0 inherits these from the
		// root
		// layer by default; per-layer entries override).
		identifiers?: [...#IdentifierRef]

		// MapServer `ows_include_items`: which attributes flow into
		// GetFeatureInfo (and future WFS) output. Default = `All`.
		include_items?: #IncludeItems

		// Per-layer keywords surfaced into both WMS `<KeywordList>` and
		// WMTS
		// `ows:Keywords`. Empty = element omitted.
		keywords?: [...string]

		// `wms_metadataurl_*` entries surfaced as `<MetadataURL>` blocks
		// on the
		// layer. Each entry pairs a content type with a format and href.
		metadata_urls?: [...#MetadataUrl]

		// Per-operation allow/deny gating. Absence of a key means the
		// operation's default-allow applies (with a single exception for
		// `WmsGetFeatureInfo`, which falls back to
		// [`super::LayerWms::enable_get_feature_info`] for back-compat).
		request_gating?: close({
			ogc_features_create_item?:      bool
			ogc_features_delete_item?:      bool
			ogc_features_get_collection?:   bool
			ogc_features_get_collections?:  bool
			ogc_features_get_item?:         bool
			ogc_features_get_items?:        bool
			ogc_features_get_landing?:      bool
			ogc_features_get_queryables?:   bool
			ogc_features_get_schema?:       bool
			ogc_features_replace_item?:     bool
			ogc_features_update_item?:      bool
			ogc_maps_get_map?:              bool
			ogc_styles_get_style?:          bool
			ogc_styles_get_style_metadata?: bool
			ogc_styles_get_styles?:         bool
			ogc_tiles_get_collection?:      bool
			ogc_tiles_get_feature_info?:    bool
			ogc_tiles_get_tile?:            bool
			wfs_describe_feature_type?:     bool
			wfs_describe_stored_queries?:   bool
			wfs_get_capabilities?:          bool
			wfs_get_feature?:               bool
			wfs_get_property_value?:        bool
			wfs_list_stored_queries?:       bool
			wms_describe_layer?:            bool
			wms_get_capabilities?:          bool
			wms_get_feature_info?:          bool
			wms_get_legend_graphic?:        bool
			wms_get_map?:                   bool
			wms_get_styles?:                bool
			wmts_get_capabilities?:         bool
			wmts_get_feature_info?:         bool
			wmts_get_tile?:                 bool
		})
		...
	}

	// Per-layer WMS-only extras. Cross-protocol metadata (keywords,
	// metadata
	// URLs, authorities, identifiers, attribution, include-items,
	// per-op
	// gating) lives on [`super::LayerOws`] instead. This block
	// carries the
	// fields whose semantics are WMS-specific: `<Opaque>`, the
	// per-layer
	// `<CRS>` list, and the legacy GFI opt-in.
	#LayerWms: {
		// Per-layer advertised CRS list. None = inherit
		// `service.wms.advertised_crs`
		// (in 1.3.0 layers inherit root-layer CRSes when this is empty).
		advertised_crs?: null | [...string]

		// Whether GFI is permitted on this layer when no explicit
		// `ows.request_gating.wms_get_feature_info` override is set.
		// Legacy
		// opt-in default kept because GFI's spec-default is deny; new
		// configs
		// should prefer the explicit OWS gating form.
		enable_get_feature_info?: bool

		// MapServer `wms_opaque`. When true the layer is advertised as
		// non-transparent (clients composite it as a base layer).
		opaque?: bool
		...
	}

	// How a `Placement::Line` orients each placed label relative to
	// the line's
	// local tangent.
	#LineAngleMode: matchN(1, ["auto", "follow"])

	#LineCap: "butt" | "round" | "square"

	#LineJoin: "miter" | "round" | "bevel"

	// `<LogoURL format="..." width="..." height="..."><OnlineResource
	// ../></LogoURL>`
	// surfaced from MapServer `wms_attribution_logourl_*` keys.
	#LogoUrl: {
		format!: string
		height?: null | int & >=0
		href!:   string
		width?:  null | int & >=0
		...
	}

	// Per-stamp rotation policy for [`StrokeGap`]. `Tangent`
	// (default) rotates
	// each marker to the path's local tangent direction;
	// `TangentReverse`
	// rotates by 180 degrees relative to it (markers pointing against
	// flow);
	// `Static(deg)` ignores the tangent and uses a fixed rotation in
	// degrees.
	#MarkerAngleMode: matchN(1, ["tangent" | "tangent_reverse", close({
		static!: number
	})])

	// Point marker symbol: a shape (`MarkerShape`) plus a pixel size.
	// The wire
	// form is a flat tagged map (`kind: <shape>`, `size: <f32>`, plus
	// shape-
	// specific fields) so existing configs and goldens stay
	// diff-clean across
	// the shape extraction. Glyph defaults `size` to 12; everything
	// else to 6.
	// `size` is a `ScaledSize` so authored markers can attenuate with
	// the
	// scale denom; bare-`f32` wire forms remain accepted via
	// `ScaledSize`'s
	// serde.
	#MarkerSymbol: {
		anchor?: null | list.MaxItems(2) & [_, _, ...] & [number, number, ...]
		angle?: matchN(>=1, [#NumericField, null])
		ch?:          null | string
		filled?:      null | bool
		font_family?: null | string
		kind!:        string
		name?:        null | string
		points?: null | [...list.MaxItems(2) & [_, _, ...] & [number, number, ...]]
		size?: matchN(>=1, [#ScaledSize, null])
		...
	}

	// `<MetadataURL>` entry for a layer. `type_` carries the
	// content-spec
	// (e.g., `"ISO19115:2003"`, `"FGDC:1998"`), `format` the MIME
	// type of the
	// linked document, and `href` the URL. Mirrors MapServer
	// `wms_metadataurl_type` / `_format` / `_href` triples.
	#MetadataUrl: {
		format!: string
		href!:   string
		type!:   string
		...
	}

	// Policy for an incremental change event whose hilbert key falls
	// outside
	// every page range. This happens when a feature's centroid sits
	// outside
	// the bootstrap `combined_bbox` of its binding - inserts at the
	// edge of
	// the world, source-side coordinate drift, geometry-column
	// reprojection
	// gone wrong.
	//
	// The default is [`MissingPagePolicy::Truncate`] because it
	// restores
	// correctness immediately. `Warn` is retained as the historical
	// behaviour for environments that can tolerate up to one
	// reconcile cycle
	// of drift. `Fail` is for strict environments where any drift is
	// an
	// incident.
	#MissingPagePolicy: matchN(1, ["warn", "truncate", "fail"])

	// XML namespace declaration for qualifying WFS FeatureType names.
	#NamespaceConfig: {
		// Namespace prefix that qualifies FeatureType names (e.g. `ex` in
		// `ex:Roads`).
		prefix!: string

		// Namespace URI bound to `prefix` in capabilities /
		// DescribeFeatureType.
		uri!: string
		...
	}

	// Numeric source: a static literal, or a column reference
	// resolved at
	// render time.
	#NumericField: matchN(>=1, [number, string, #NumericFieldSchemaTagged])

	#NumericFieldSchemaTagged: matchN(1, [{
		kind!:  "static"
		value!: number
		...
	}, {
		column!: string
		kind!:   "attribute"
		...
	}])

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

	// OGC API - Features endpoint configuration. Modern JSON/REST
	// sibling of
	// `WfsConfig`; coexists indefinitely so both protocols share the
	// same
	// `FeatureSource` but expose independent toggles.
	#OgcFeaturesConfig: {
		// Default count when a request omits `limit=`.
		count_default?: int & >=0
		count_matched?: bool

		// Additional declared CRS surfaced on collections beyond the
		// binding's
		// native CRS. Empty = native-only.
		declared_crs?: [...string]

		// MIME format used when a request omits `f=`. Must also appear in
		// `formats` when set.
		default_format?: null | string

		// Whether the endpoint is mounted.
		enabled?: bool

		// Supported MIME formats.
		formats?: [...string]

		// Toggle for the HTML representation (Features Part 1 HTML
		// conformance).
		html?: bool

		// `Cache-Control: max-age=...` value on items responses.
		items_cache_max_age_seconds?: int & >=0

		// Hard upper bound on features returned in a single response.
		max_features?: int & >=0

		// `Cache-Control: max-age=...` value on landing / collections /
		// conformance responses.
		metadata_cache_max_age_seconds?: int & >=0
		...
	}

	// OGC API - Maps endpoint configuration. Modern dynamic-viewport
	// sibling of
	// WMS GetMap; shares the `RenderPlan` path but exposes the OGC
	// API request
	// shape with independent format / dimension / cache toggles.
	#OgcMapsConfig: {
		// MIME format used when a request omits `f=`. Must also appear in
		// `formats` when set.
		default_format?: null | string

		// Whether the endpoint is mounted.
		enabled!: bool

		// Supported MIME formats.
		formats?: [...string]

		// `Cache-Control: max-age=...` value on map image responses.
		map_cache_max_age_seconds?: int & >=0

		// Maximum number of collections per dataset map request. None =
		// unlimited.
		// Mirrors `WmsConfig::max_layers` semantics for the
		// `GET /ogc/maps/map?collections=a,b,c` dataset endpoint.
		max_collections?: null | int & >=0

		// Maximum width or height in pixels per request. Adapter default
		// applies
		// when unset.
		max_image_dimension?: null | int & >=0

		// Maximum `width * height` per request. Adapter default applies
		// when
		// unset.
		max_pixels?: null | int & >=0

		// `Cache-Control: max-age=...` value on metadata responses.
		metadata_cache_max_age_seconds?: int & >=0

		// When true and a request omits `f=`, the edge negotiates
		// `image/webp`
		// whenever the `Accept` header advertises it and webp is in
		// `formats`.
		prefer_webp_when_accepted?: bool
		...
	}

	// OGC API - Styles endpoint configuration. Exposes
	// `Config.styles` as
	// discoverable resources; render paths are unaffected (styles
	// drive layer
	// classes, not their own endpoints).
	#OgcStylesConfig: {
		// Whether the endpoint is mounted.
		enabled!: bool

		// Allowlist of style ids surfaced to clients. Empty = expose
		// every style
		// defined in `Config.styles`.
		exposed_styles?: [...string]

		// `Cache-Control: max-age=...` value on metadata responses (the
		// only
		// response kind this protocol serves).
		metadata_cache_max_age_seconds?: int & >=0
		...
	}

	// OGC API - Tiles endpoint configuration. Modern JSON-first
	// sibling of
	// `WmtsConfig`; coexists indefinitely so the two protocols share
	// renders
	// but expose independent toggles.
	#OgcTilesConfig: {
		// MIME format used when a request omits `f=`. Must also appear in
		// `formats` when set.
		default_format?: null | string

		// Whether the endpoint is mounted.
		enabled!: bool

		// Supported MIME formats.
		formats?: [...string]

		// `Cache-Control: max-age=...` value on metadata responses.
		metadata_cache_max_age_seconds?: int & >=0

		// When true and a request omits `f=`, the edge negotiates
		// `image/webp`
		// whenever the `Accept` header advertises it and webp is in
		// `formats`.
		prefer_webp_when_accepted?: bool

		// `Cache-Control: max-age=...` value on tile responses.
		tile_cache_max_age_seconds?: int & >=0

		// Tile matrix set names exposed.
		tile_matrix_sets?: [...string]
		...
	}

	// Label placement strategy.
	#Placement: matchN(1, [{
		kind!: "point"
		...
	}, {
		// How to orient labels along the line. `Auto` rotates the whole
		// run as a block at the sample's local tangent; `Follow` rotates
		// each glyph to its own local tangent. Mirrors mapserver's
		// `ANGLE AUTO` vs `ANGLE FOLLOW`.
		angle_mode?: #LineAngleMode
		kind!:       "line"

		// Reject candidates whose tangent rotates by more than this
		// across
		// the label's footprint, in degrees.
		max_angle_delta_deg?: number

		// Repeat distance in source-CRS units (metres in projected CRSs).
		repeat_m?: number
		...
	}, {
		kind!: "polygon"

		// Anchor selection strategy.
		strategy?: #PolygonStrategy
		...
	}])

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

	// Polygon-label anchor strategy.
	#PolygonStrategy: matchN(1, ["polylabel", "centroid"])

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

	// Raster backend discriminator. Each variant maps to one adapter
	// crate
	// in `crates/adapters/`. The wire form is a lowercase string so
	// YAML
	// reads naturally (`backend: cog`).
	#RasterBackend: matchN(1, ["xyz", "cog", "mbtiles", "pmtiles"])

	// Raster layer body. Carries the tile source binding plus
	// per-layer
	// compositing knobs. The `locator` is opaque at this layer; the
	// adapter
	// chosen by the bin interprets it (URL template, COG key, etc.).
	#RasterLayerSpec: {
		// Per-layer opacity multiplier in `[0.0, 1.0]`. Defaults to
		// `1.0`.
		opacity?: number

		// Tile source binding.
		source!: #RasterSourceBinding

		// Optional symbology for typed (non-`u8`) scalar tiles: a colour
		// ramp
		// the runtime samples to fold raw samples into RGBA. When absent
		// the
		// runtime falls back to a min/max linear stretch to grayscale.
		symbol?: matchN(>=1, [#RasterSymbol, null])
		...
	}

	// Tile source binding for a raster layer. Maps the layer's
	// collection id
	// onto a backend-side locator interpreted by whichever
	// `RasterSource`
	// adapter the bin registers for that collection.
	#RasterSourceBinding: {
		// Adapter that interprets [`Self::locator`]. Defaults to
		// [`RasterBackend::Xyz`] for back-compatibility with
		// single-adapter
		// configs written before COG support landed.
		backend?: #RasterBackend

		// Logical collection identifier the bin maps to a `RasterSource`
		// impl.
		collection!: #SourceCollectionId

		// Opaque backend locator. Format depends on `backend`:
		// XYZ takes a slippy-map URL template (`{z}/{x}/{y}`); COG and
		// PMTiles
		// take an object-store URI (`s3://`, `gs://`, `file://`,
		// `https://`);
		// MBTiles takes a `file://` URI to a local `.mbtiles` archive.
		locator!: string

		// Inclusive maximum zoom level the source publishes.
		max_level!: int & >=0

		// Native CRS of the source tiles.
		source_crs!: #CrsCode

		// Tile edge length in pixels. Defaults to 256 (slippy-map
		// convention).
		tile_size?: int & >=0
		...
	}

	// Authored raster styling. `None` fields mean "leave the source
	// pixels as
	// they came". the renderer applies fields in a fixed order:
	// channel selection -> contrast enhancement -> colour map ->
	// opacity.
	#RasterSymbol: {
		// How to fold multi-band source pixels into the rasteriser's RGBA
		// working space.
		channel_selection?: matchN(>=1, [#ChannelSelection, null])

		// Colour ramp / classification table.
		color_map?: matchN(>=1, [#ColorMap, null])

		// Pre-colour-map contrast stretch.
		contrast_enhancement?: matchN(>=1, [#ContrastEnhancement, null])

		// Per-symbol alpha multiplier in `[0.0, 1.0]`. composed with the
		// source
		// raster's own alpha and any per-stop opacity in `color_map`.
		opacity?: null | number
		...
	}

	// Per-IP token-bucket rate limit applied as a tower middleware.
	// The bucket
	// refills at `per_ip_rps` tokens per second; up to `burst_size`
	// requests
	// from the same client IP may pass back-to-back before the
	// limiter kicks
	// in. Exceeding the bucket yields `429 Too Many Requests` with a
	// `Retry-After` header populated by the underlying governor.
	//
	// Client IP is taken from the connection peer; behind a reverse
	// proxy the
	// peer is the proxy itself, so this layer makes most sense either
	// when
	// `mars` is exposed directly or when the ingress is itself the
	// protection
	// boundary and this is an additional safety net against per-pod
	// runaway.
	#RateLimitConfig: {
		// Maximum burst length before the limiter starts shedding. A
		// value of
		// `per_ip_rps` allows ~1 second of bursting; tune higher for
		// spiky
		// clients.
		burst_size?: int & >=0

		// Sustained token replenishment rate, in requests per second per
		// IP.
		per_ip_rps?: int & >=0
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

	// pick policy for a dimension request whose value lies between
	// buckets.
	#ResolveMode: matchN(1, ["exact", "floor", "nearest"])

	// Half-open scale window with denominator bounds. Shared by
	// [`Layer`],
	// [`Class`] and [`SourceBinding`].
	#ScaleWindow: {
		// Exclusive upper bound on scale denominator.
		max?: null | int & >=0

		// Inclusive lower bound on scale denominator.
		min?: null | int & >=0
		...
	}

	// Pixel size that linearly attenuates with the current scale
	// denominator,
	// optionally clamped to `[min_px, max_px]`. Resolves to a
	// concrete `f32` at
	// render time.
	#ScaledSize: matchN(>=1, [number, string, #ScaledSizeSchemaMap])

	#ScaledSizeSchemaMap: {
		attribute?: null | string
		base_px?:   number
		max_px?:    null | number
		min_px?:    null | number
		ref_denom?: null | int & >=0
		...
	}

	// Scale-band table.
	#Scales: {
		// Bands ordered fine-to-coarse.
		bands!: [...#Band]
		...
	}

	// Per-operation advertised format lists. Each list is consulted
	// by the WMS
	// capabilities emitter; empty falls back to legacy resolution
	// (the
	// renderable list from `interfaces.wms.formats` for
	// GetMap/GetLegendGraphic,
	// the hardcoded info-formats constant for GetFeatureInfo).
	// MapServer keys:
	// `wms_getmap_formatlist`, `wms_feature_info_mime_type`,
	// `wms_getlegendgraphic_formatlist`.
	#ServiceFormats: {
		get_feature_info?: [...string]
		get_legend_graphic?: [...string]
		get_map?: [...string]
		...
	}

	// Service identity. Carries the stable name, human-readable
	// title/abstract,
	// operator contact and rendering settings; capabilities-shaped
	// metadata
	// lives on [`Self::ows`] (cross-protocol) and [`Self::wms`]
	// (WMS-only).
	#ServiceMeta: {
		// Long-form abstract.
		abstract?: string

		// Full contact block. Empty fields are omitted from the emitted
		// XML.
		// Email here takes precedence over [`Self::contact_email`] when
		// set.
		contact?: #ContactInfo

		// Operator contact email. Kept as a top-level shorthand for the
		// common
		// case; subsumed by [`Self::contact`] when a full contact block
		// is set.
		contact_email?: string

		// Font discovery for label rendering.
		fonts?: #Fonts

		// Trust policy for ingress-forwarded headers (`Forwarded` /
		// `X-Forwarded-*`).
		// Defaults trust loopback + private-network peers; ops only touch
		// this
		// for DMZ / hostNetwork deployments where the immediate peer is
		// not in
		// a private range.
		forwarded_headers_trust?: #TrustPolicyConfig

		// Service slug used in URLs and manifest paths.
		name!: string

		// OWS metadata shared across capabilities-emitting protocols
		// (WMS, WMTS,
		// future WCS/WFS). Default-empty when omitted.
		ows?: #ServiceOws

		// Verbatim public-base-URL override. When set, capabilities emit
		// hrefs
		// against this exact URL instead of synthesising one from
		// forwarded
		// headers / the request URI. Reserved for CDN / signed-URL
		// deployments
		// where MARS cannot derive the correct base. Format:
		// `scheme://host[:port][/prefix]`.
		public_url_override?: null | string

		// DPI used to compute the scale denominator from a request's
		// `(bbox, width)`. Affects WMS layer routing against
		// `MAXSCALEDENOM`-
		// equivalent thresholds in `scales.bands` and per-source `scale`
		// windows. Defaults to **96**, matching MapServer's `RESOLUTION
		// 96`
		// convention and typical web display assumptions; the OGC
		// reference
		// is 90.7142857 (0.28 mm/pixel). WMTS scale denominators are
		// spec-
		// fixed at the OGC reference and ignore this field.
		scale_dpi?: number

		// Human-readable title shown in capabilities documents.
		title?: string

		// WMS-only service metadata. Default-empty when omitted.
		wms?: #ServiceWms
		...
	}

	// Service-level OWS metadata. Surfaced into both WMS and WMTS
	// capabilities.
	//
	// Public-URL configuration lives on [`crate::ServiceMeta`]
	// instead - it
	// applies uniformly to every protocol the service exposes, so
	// colocating
	// it under `service.ows` would mislead readers into thinking it
	// was an
	// OWS-only knob.
	#ServiceOws: {
		// Free-text access-constraints clause, MapServer
		// `ows_accessconstraints`.
		access_constraints?: null | string

		// XML processing-instruction `encoding="..."`. None = "UTF-8".
		encoding?: null | string

		// Free-text fees clause, MapServer `ows_fees`. None = element
		// omitted.
		fees?: null | string

		// Service-level keywords surfaced in WMS `<KeywordList>` and WMTS
		// `ows:Keywords`. Empty = element omitted.
		keywords?: [...string]
		...
	}

	// Service-level WMS-only metadata. Anything WMTS or other
	// OWS-family
	// protocols also consume lives on [`super::ServiceOws`] instead.
	#ServiceWms: {
		// Service-level advertised CRS list (`ows_srs` / `wms_srs`).
		// Per-layer
		// `LayerWms::advertised_crs` overrides this. Empty = fall back to
		// native_crs only.
		advertised_crs?: [...string]

		// `ows_authorityurl_*` pairs surfaced as root-layer
		// `<AuthorityURL>` in
		// WMS 1.3.0 capabilities.
		authorities?: [...#AuthorityRef]

		// MapServer `ows_bbox_extended`: when true, WMS 1.3.0 GetMap
		// accepts and
		// emits BBOX with explicit CRS axis ordering hints.
		bbox_extended?: bool

		// Per-operation advertised format lists. Each list is empty by
		// default;
		// emitters fall back to legacy behavior (interfaces.wms.formats
		// for
		// GetMap/GetLegendGraphic, hardcoded INFO_FORMATS for
		// GetFeatureInfo).
		formats?: #ServiceFormats

		// `ows_identifier_*` pairs surfaced as root-layer `<Identifier>`
		// in
		// WMS 1.3.0 capabilities.
		identifiers?: [...#IdentifierRef]

		// MapServer `wms_sld_enabled`. False = MARS does not advertise
		// SLD
		// support (current default - MARS has no SLD implementation).
		sld_enabled?: bool
		...
	}

	// Geometry simplifier strategy. The strategy is per-binding
	// because it
	// reflects *how* simplification is performed; per-level
	// *aggressiveness*
	// is already controlled by
	// [`DecimationLevelConfig::vertex_tolerance_m`].
	//
	// Kept as an enum (rather than a marker struct) so additional
	// strategies
	// can land without reshaping the binding surface.
	#SimplifierKind: "naive"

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

	// Source binding for a layer. Points at one of the configured
	// [`super::super::source::Source`] entries via [`Self::source`];
	// the
	// kind-specific payload (postgis-table, postgis-sql, vectorfile)
	// lives
	// under [`Self::kind`] and is selected by the `kind:`
	// discriminator on the
	// wire.
	#SourceBinding: matchN(1, [{
		// Optional per-binding DSN override. Snapshot queries route to
		// this
		// DSN; logical-replication ownership stays on the source-scope
		// `dsn`, so override bindings are snapshot-only for change-feed
		// purposes.
		dsn?: null | string

		// Table reference (`table` or `schema.table`).
		from!: string

		// Geometry column on the table.
		geometry_column!: string
		kind!:            "postgis_table"
		...
	}, {
		// Optional per-binding DSN override. See
		// [`BindingKind::PostgisTable::dsn`] for semantics.
		dsn?: null | string

		// Geometry column on the SELECT projection.
		geometry_column!: string
		kind!:            "postgis_sql"

		// SELECT statement driving the binding.
		sql!: string
		...
	}, {
		// Decoder selecting how the bytes are parsed.
		format!: #VectorFileFormat
		kind!:   "vectorfile"

		// Source CRS of the vector file's coordinates.
		source_crs!: #CrsCode

		// Object-store URI of the vector file.
		uri!: string
		...
	}]) & {
		// Materialised attribute columns.
		attributes?: [...string]

		// Scale band this binding routes against. Bands are routing
		// rules, not
		// substrate axes. At config validation,
		// `band` is folded into `scale` as the half-open denominator
		// interval
		// `[prev_max, this_max)` derived from `scales.bands`, intersected
		// with
		// any explicit `scale` bound. The renderer's binding picker reads
		// only
		// `scale`; setting both `band` and a disjoint `scale` is
		// rejected.
		band?: null | string

		// Optional binding-level filter expression (mars-expr DSL). When
		// set,
		// the compiler ANDs this into the source SELECT so artifacts only
		// materialise rows the filter accepts. Mirrors MapServer DATA
		// inline
		// subquery WHERE / SCALEToken-driven WHERE. Identifiers must be
		// declared in `attributes` (or be `id_column`).
		filter?: null | string

		// Identifier column.
		id_column?: null | string

		// Per-decimation-level decimation rules for this binding. When
		// unset,
		// the compiler defaults to a single level-0 (raw)
		// materialisation.
		// The snapshot emits one page set per level,
		// pruned by `geometry_min_size_m` and simplified to
		// `vertex_tolerance_m`.
		levels?: null | [...#DecimationLevelConfig]

		// Exclusive upper bound on scale denominator for this tier within
		// its
		// band. When multiple sources share the same `band`, they form an
		// ordered
		// tier-set sorted by `max_denom_exclusive` ascending. The
		// effective
		// half-open window per tier is `[prev_max, this_max)` intersected
		// with
		// the band window and any explicit `scale`. Omit on the last tier
		// to
		// inherit the band cap. A single source with no
		// `max_denom_exclusive`
		// covers the whole band (back-compat shorthand).
		max_denom_exclusive?: null | int & >=0

		// Policy for change events whose hilbert key falls outside every
		// page
		// range (i.e. the feature's centroid lies outside the bootstrap
		// `combined_bbox`). `None` resolves to the substrate default
		// ([`MissingPagePolicy::Truncate`]). See [`MissingPagePolicy`]
		// for the
		// trade-offs.
		on_missing_page?: matchN(>=1, [#MissingPagePolicy, null])

		// Byte-budget target per page artifact. None resolves to the
		// substrate
		// default (~5 MiB).
		page_size_target_bytes?: null | int & >=0

		// Cadence (in incremental cycles) of the full-source feature-id
		// reconciliation pass that heals drift from missed change events
		// (slot rewinds, pgoutput gaps). Page-membership sidecar.
		// `None` resolves to the substrate default (24).
		reconcile_every_cycles?: null | int & >=0

		// Scale window this binding is active in.
		scale?: matchN(>=1, [#ScaleWindow, null])

		// Sidecar size threshold past which `REPLICA IDENTITY FULL`
		// should be
		// mandated for this binding. Operators see a runbook-pointing
		// warning
		// when the encoded sidecar exceeds this size. Unit-suffixed byte
		// literal (`8GiB`). `None` resolves to the substrate default.
		sidecar_size_warn_bytes?: null | string

		// Geometry simplifier strategy applied at decimation time. `None`
		// resolves to [`SimplifierKind::Naive`] (Douglas-Peucker per
		// part).
		// Kept as an enum so additional strategies can plug in without
		// reshaping the binding surface.
		simplifier?: matchN(>=1, [#SimplifierKind, null])

		// Identifier of the configured source that feeds this binding.
		// Must
		// resolve against the service-level `sources:` list. Defaults to
		// [`DEFAULT_SOURCE_ID`] so single-source configs don't need to
		// name
		// their one source.
		source?: #SourceId
		...
	}

	// stable identifier for a source collection (logical name shared
	// between
	// the binding, change feed, and compiled artifact metadata).
	#SourceCollectionId: string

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

	// Stroke-along-line marker repeat policy. Used by line/polyline
	// strokes
	// that want to stamp a marker glyph along the path (e.g. arrow
	// shafts).
	// mapserver maps `GAP` -> `interval_px` (negative gap is treated
	// as
	// `|gap|`; the sign carries direction in mapserver but is not
	// modelled
	// here) and `INITIALGAP` -> `initial_px`. mirrors sld's
	// `GraphicStroke`
	// rotation knob via `angle_mode`.
	#StrokeGap: {
		// How each stamp orients relative to the local tangent. Default
		// is
		// `Tangent` so existing configs paint arrows pointing along flow.
		angle_mode?: #MarkerAngleMode

		// Arc-length offset from the path's start to the first stamp.
		initial_px?: number

		// Arc-length distance between successive marker stamps in pixels.
		interval_px!: number
		...
	}

	// Polygon / line / point fill+stroke style.
	#Style: {
		// Compositing operator for this pass. `None` means inherit the
		// rasteriser default (source-over). mirrors mapserver's
		// `COMPOSITE COMPOP <name>`.
		blend_mode?: matchN(>=1, [#BlendMode, null])
		fill?: matchN(>=1, [#FillSpec, null])

		// Derive a synthetic point set from the input geometry before
		// render.
		// `None` means "render the geometry as is". mirrors mapserver's
		// `GEOMTRANSFORM` (start | end | vertices subset).
		geom_transform?: matchN(>=1, [#GeomTransform, null])

		// Point marker. Only meaningful when this style applies to a
		// point
		// geometry; the runtime ignores it for line/polygon dispatch.
		marker?: matchN(>=1, [#MarkerSymbol, null])

		// Suppress this pass when the feature's pixel-space bbox extent
		// (the
		// longer of width / height in pixels) falls below this threshold.
		// Applied per-pass before the renderer is invoked. Mirrors
		// mapserver's
		// `MINFEATURESIZE`.
		min_feature_size_px?: null | number

		// Style-wide alpha multiplier in `[0.0, 1.0]`. Applies to fill,
		// stroke,
		// marker, and label colours so partial transparency expressed at
		// the
		// style level composes with each paint's own colour alpha.
		// mirrors
		// mapserver's `COMPOSITE OPACITY <n>`.
		opacity?: null | number
		stroke?: matchN(>=1, [#Colour, null])

		// Per-segment polyline colours. When set together with
		// `stroke_dasharray`, the renderer emits one stroke pass per
		// colour with
		// phase shifted by `k * cycle_len / N` so the N colours
		// distribute
		// evenly across the dash cycle (typical use: 2-colour railway
		// pattern
		// over a `[on, off]` dasharray). Ignored when `stroke_dasharray`
		// is
		// unset. Backward compatible: unset means single-colour stroke as
		// before.
		stroke_dash_colors?: null | [...#Colour]
		stroke_dasharray?: null | [...number]

		// Phase offset into the dash cycle in pixels. Forwarded to
		// tiny-skia's
		// `StrokeDash::new` dash_offset. ignored when `stroke_dasharray`
		// is unset.
		// mirrors svg `stroke-dashoffset`.
		stroke_dashoffset_px?: null | number

		// Marker stamp policy along the path. Each stamp uses
		// `Style::marker`
		// rotated to the local tangent. mirrors mapserver's `GAP` /
		// `INITIALGAP`.
		stroke_gap?: matchN(>=1, [#StrokeGap, null])
		stroke_linecap?: matchN(>=1, [#LineCap, null])
		stroke_linejoin?: matchN(>=1, [#LineJoin, null])

		// Perpendicular stroke offset in pixels, positive = right of
		// direction
		// of travel. Used for parallel double-strokes (railway
		// centrelines,
		// road bevels). Closed paths reject the offset with a warning -
		// self-intersection is acceptable for v1 on tight corners.
		// mirrors
		// mapserver's `OFFSET <x> -99`.
		stroke_offset_px?: null | number

		// Stroke width in pixels. `ScaledSize` so authored widths can
		// attenuate
		// with the scale denom (MINWIDTH / MAXWIDTH / SYMBOLSCALEDENOM);
		// the
		// renderer consumes the resolved `f32` via `ResolvedStyle`.
		stroke_width?: matchN(>=1, [#ScaledSize, null])
		...
	}

	// Style entry as seen on the YAML wire. The `type:` field
	// discriminates
	// (`line | polygon | point | label | passes`); geometry kinds all
	// share
	// the same flat single-pass shape, `passes` carries an ordered
	// multi-pass
	// stack, and `label` has its own field set.
	#StyleEntry: matchN(1, [#LabelStyle & {
		type!: "label"
		...
	}, #Style & {
		type!: "line"
		...
	}, #Style & {
		type!: "polygon"
		...
	}, #Style & {
		type!: "point"
		...
	}, {
		// Ordered list of style passes emitted per feature.
		passes!: [...#Style]
		type!: "passes"
		...
	}])

	// Horizontal alignment of lines within a multi-line label block.
	// Mirrors
	// CSS `text-align`; `Justify` distributes extra space between
	// words on
	// every line except the last.
	#TextAlign: "left" | "center" | "right" | "justify"

	// Final tile cache configuration.
	#TileCacheConfig: {
		// Whether the tile cache is enabled.
		enabled!: bool

		// Max disk size (unit-suffixed).
		max_size!: string

		// Cache directory.
		path!: string
		...
	}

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

	// Single tile-matrix level.
	#TileMatrixLevel: {
		// Zoom-level index.
		id!: int & >=0

		// Height of the matrix in tiles. See `matrix_width`.
		matrix_height?: int & >=0

		// Width of the matrix in tiles. Required by OGC WMTS 1.0.0
		// (07-057r7
		// §6.1) and surfaced verbatim in `Capabilities`. Defaults to 1 so
		// the
		// minimum-viable single-tile setup needs no boilerplate.
		matrix_width?: int & >=0

		// Scale denominator at this level.
		scale_denominator!: number
		...
	}

	// Tile-matrix-set definition.
	#TileMatrixSet: {
		// CRS the matrix set is defined in.
		crs!: #CrsCode

		// Per-level definitions.
		levels!: [...#TileMatrixLevel]

		// Tile pixel dimensions.
		tile_size!: list.MaxItems(2) & [...int & >=0] & [_, _, ...]

		// Top-left corner in CRS units.
		top_left!: list.MaxItems(2) & [...number] & [_, _, ...]
		...
	}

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

	// Wire-shaped trust policy. Parsed into the resolved policy by
	// the
	// composition root (bin/mars), which is where `ipnet` parsing
	// lives -
	// keeping `mars-config` free of network-stack deps.
	#TrustPolicyConfig: {
		// Extra CIDRs to trust on top of the baked-in private-network
		// defaults.
		// IPv4 or IPv6, in `prefix/length` form. Empty for the common
		// case.
		additional_cidrs?: [...string]

		// When false, forwarded headers are ignored unconditionally.
		// Defaults
		// to `true` (i.e. honour headers from trusted peers).
		enabled?: bool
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

	// Format hint for a vectorfile binding. Inferable from the URI
	// extension
	// at translation time; explicit on the wire so binding-time
	// errors point
	// at config, not at adapter probes.
	#VectorFileFormat: matchN(1, ["flat_geobuf", "geo_json", "shapefile", "geo_package", "geo_parquet"])

	// WFS 2.0 endpoint configuration. Vector feature delivery via the
	// legacy
	// XML/KVP OWS protocol; peer of `OgcFeaturesConfig` which exposes
	// the same
	// features over the modern JSON/REST OGC API.
	#WfsConfig: {
		// Default count when a request omits `count=`.
		count_default?: int & >=0

		// Additional declared CRS surfaced in capabilities beyond the
		// binding's
		// native CRS. Empty = native-only.
		declared_crs?: [...string]

		// MIME format used when a request omits `outputFormat=`. Must
		// also appear
		// in `formats` when set.
		default_format?: null | string

		// Optional XML namespace used to qualify FeatureType names in WFS
		// responses.
		default_namespace?: matchN(>=1, [#NamespaceConfig, null])

		// Whether the endpoint is mounted.
		enabled?: bool

		// Supported MIME formats.
		formats?: [...string]

		// Hard upper bound on features returned in a single response;
		// requests
		// asking for more are clamped down at the protocol edge.
		max_features?: int & >=0

		// Supported WFS versions.
		versions?: [...string]
		...
	}

	// WMS endpoint configuration.
	#WmsConfig: {
		// MIME format used when a request omits `FORMAT=`. Unset
		// preserves the
		// strict-WMS behaviour (`MissingParam("format")`). Must also
		// appear in
		// `formats`. Lets operators pin a default for clients that do not
		// send
		// FORMAT explicitly.
		default_format?: null | string

		// Whether the endpoint is mounted.
		enabled!: bool

		// Supported MIME formats.
		formats?: [...string]

		// Optional `host:port` to bind the WMS HTTP edge on. When unset
		// the bin
		// falls back to `MARS_HTTP_LISTEN` and finally `0.0.0.0:8080`.
		listen?: null | string

		// Maximum width or height in pixels per GetMap request. Adapter
		// default
		// applies when unset.
		max_image_dimension?: null | int & >=0

		// Maximum `width * height` per GetMap request. Adapter default
		// applies
		// when unset.
		max_pixels?: null | int & >=0

		// When true and the request omits `FORMAT=`, the edge negotiates
		// `image/webp` whenever the `Accept` header advertises it and
		// webp is
		// in `formats`. Overrides `default_format` for that single
		// request.
		// Lets operators A/B webp-by-default against existing PNG
		// traffic.
		prefer_webp_when_accepted?: bool

		// Supported WMS versions.
		versions?: [...string]
		...
	}

	// WMTS endpoint configuration.
	#WmtsConfig: {
		// MIME format used when a KVP GetTile omits `FORMAT=`. Unset
		// preserves
		// the strict behaviour. REST GetTile carries the format in the
		// URL
		// extension and is unaffected.
		default_format?: null | string

		// Whether the endpoint is mounted.
		enabled!: bool

		// Supported MIME formats.
		formats?: [...string]

		// When true and a KVP GetTile omits `FORMAT=`, the edge
		// negotiates
		// `image/webp` whenever the `Accept` header advertises it and
		// webp is
		// in `formats`.
		prefer_webp_when_accepted?: bool

		// Tile matrix set names exposed.
		tile_matrix_sets?: [...string]

		// Supported WMTS versions.
		versions?: [...string]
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
