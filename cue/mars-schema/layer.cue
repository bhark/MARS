package mars_schema

// layer definition. vector layers carry `sources`/`classes`/`label`; raster
// layers populate `raster:` and leave the vector fields empty.
#Layer: {
	// stable layer identifier.
	name: string
	// human-readable title.
	title?: string
	// long-form abstract. wire field is `abstract`.
	abstract?: string
	// geometry kind. raster picks the alternate body.
	type: "point" | "line" | "polygon" | "raster"
	// layer-wide scale window.
	scale?: #ScaleWindow
	// flat group string.
	group?: string
	// layer-wide bbox constraint in canonical crs units.
	bbox?: #Bbox
	// one or more source bindings (vector). raster layers leave empty.
	sources?: [...#SourceBinding]
	// class list, top-down first-match-wins.
	classes?: [...#Class]
	// optional label declaration.
	label?: #LayerLabel
	// label-survival policy across decimation levels.
	label_survival?: "independent" | "follow_geometry" | *"independent"
	// raster layer spec. required iff `type == "raster"`; rejected otherwise
	// (validated in rust).
	raster?: #RasterLayerSpec
	// per-layer wms-only extras.
	wms?: #LayerWms
	// per-layer ows metadata + gating.
	ows?: #LayerOws
	// gfi template body. identifier syntax `{attr}` matching mars_expr
	// template parser; validated in rust.
	template?: string
	// optional dimension declarations (TIME / ELEVATION / DIM_*). each
	// entry partitions the layer's pages along one axis. empty / absent
	// means dimension-free; layers with one or more entries surface
	// matching `<Dimension>` capabilities elements + WMS kvp parsing.
	dimensions?: [...#LayerDimension]
}

// per-layer dimension declaration. tagged on `name.kind`. `field` is the
// source-side attribute the compiler buckets rows on; must appear in the
// binding's `attributes` list (or be an alias the source can project).
#LayerDimension: {
	name:   #LayerDimensionName
	field:  string
	unit?:  string
	default: #LayerDimensionValue
	bucket: #BucketSpec
	resolve?: "exact" | "floor" | "nearest" | *"floor"
}

// dimension name tag.
#LayerDimensionName:
	{kind: "time"} |
	{kind: "elevation"} |
	{kind:        "custom", name: string}

// dimension value tag. `instant` carries an iso8601 utc timestamp string;
// `number` carries a finite f64; `text` carries an opaque token.
#LayerDimensionValue:
	{kind: "instant", value: string} |
	{kind: "number",  value: float} |
	{kind: "text",    value: string}

// bucket policy. `none` is unbucketed (categorical, low-cardinality only);
// `iso8601` is a duration on time dimensions; `step` is a numeric step on
// numeric dimensions.
#BucketSpec:
	{kind: "none"} |
	{kind: "iso8601", duration: string} |
	{kind:    "step", step: float & >0}

// half-open scale window with denominator bounds.
#ScaleWindow: {
	min?: int & >=0
	max?: int & >0
}

// inclusive bounding box in canonical crs units.
#Bbox: {
	min_x: float
	min_y: float
	max_x: float
	max_y: float
}

// fields common to every binding kind.
_#SourceBindingCommon: {
	// configured-source id. defaults to "default" for single-source configs.
	source?: string | *"default"
	// scale window this binding is active in.
	scale?: #ScaleWindow
	// scale band the binding routes against (folded into `scale` at validation).
	band?: string
	// exclusive upper bound on scale denominator inside the band.
	max_denom_exclusive?: int & >0
	// optional mars-expr filter ANDed into the source SELECT. validated in rust.
	filter?: string
	// identifier column.
	id_column?: string
	// materialised attribute columns.
	attributes?: [...string]
	// per-decimation-level rules. non-empty when set (validated in rust).
	levels?: [...#DecimationLevelConfig]
	// per-page byte-budget. > 0 when set.
	page_size_target_bytes?: int & >0
	// reconciliation cadence in cycles. > 0 when set.
	reconcile_every_cycles?: int & >0
	// sidecar size warn threshold, unit-suffixed (`8GiB`).
	sidecar_size_warn_bytes?: string
	// simplifier strategy.
	simplifier?: "naive" | *"naive"
	// out-of-page change-event policy.
	on_missing_page?: "warn" | "truncate" | "fail" | *"truncate"
}

// source binding for a vector layer. tagged on `kind:`.
#SourceBinding: #PostgisTableBinding | #PostgisSqlBinding | #VectorFileBinding

// postgis table binding. `kind: postgis_table`.
#PostgisTableBinding: {
	_#SourceBindingCommon
	kind: "postgis_table"
	// table reference: `table` or `schema.table`. validated in rust.
	from: string
	geometry_column: string
	// optional per-binding dsn override (snapshot-only for change-feed).
	dsn?: string
}

// postgis inline-SELECT binding. `kind: postgis_sql`. snapshot-only.
#PostgisSqlBinding: {
	_#SourceBindingCommon
	kind: "postgis_sql"
	// inline SELECT statement. validated in rust (must begin with SELECT).
	sql:             string
	geometry_column: string
	dsn?:            string
}

// vector-file binding. `kind: vectorfile`. `geometry_column` is absent: the
// decoder owns geometry extraction.
#VectorFileBinding: {
	_#SourceBindingCommon
	kind: "vectorfile"
	// object-store uri.
	uri: string
	// decoder format (snake_case to match the rust wire form).
	format: "flat_geobuf" | "geo_json" | "shapefile" | "geo_package"
	// source crs of the file's coordinates.
	source_crs: string
}

// per-decimation-level rules.
#DecimationLevelConfig: {
	level:              int & >=0 & <=255
	vertex_tolerance_m: float & >=0
	geometry_min_size_m: float & >=0
	label_min_priority:  int & >=0
}

// layer class.
#Class: {
	name: string
	// title shown in legends.
	title?: string
	// `when:` filter expression (mars-expr DSL). validated in rust.
	when?: string
	// per-class scale window.
	scale?: #ScaleWindow
	// style attachment.
	style: #ClassStyle
	// per-class label override.
	label?: #LayerLabel
	// "else" branch: matches only when no prior class did. mutually
	// exclusive with `when:` (validated in rust).
	is_else?: bool | *false
}

// style attachment for a class. tagged on `type:`.
#ClassStyle:
	#ClassStyleRef |
	#ClassStyleInline |
	#ClassStylePasses

// reference to a named style entry.
#ClassStyleRef: {
	type: "ref"
	name: string
}

// inline single-pass geometry style (`type: inline` plus flat #Style fields).
#ClassStyleInline: {
	#Style
	type: "inline"
}

// ordered multi-pass stack. non-empty (validated in rust).
#ClassStylePasses: {
	type: "passes"
	passes: [#Style, ...#Style]
}

// label declaration on a layer.
#LayerLabel: {
	style: #LabelStyleAttach
	// text template: `"{column}"`. parsed by mars-expr template parser.
	text: string
	// placement; omitted defers to layer-kind default.
	placement?: #Placement
}

// label style attachment. tagged on `type:`.
#LabelStyleAttach:
	#LabelStyleAttachRef |
	#LabelStyleAttachInline

#LabelStyleAttachRef: {
	type: "ref"
	name: string
}

#LabelStyleAttachInline: {
	#LabelStyle
	type: "inline"
}

// label placement strategy. tagged on `kind:`.
#Placement:
	#PlacementPoint |
	#PlacementLine |
	#PlacementPolygon

#PlacementPoint: {
	kind: "point"
}

#PlacementLine: {
	kind: "line"
	// repeat distance in source-crs units (metres in metric crs).
	repeat_m?: float & >0 | *250.0
	// reject candidates whose tangent rotates more than this across the run.
	max_angle_delta_deg?: float & >=0 | *25.0
	// orientation policy along the line.
	angle_mode?: "auto" | "follow" | *"auto"
}

#PlacementPolygon: {
	kind: "polygon"
	strategy?: "polylabel" | "centroid" | *"polylabel"
}

// raster layer body.
#RasterLayerSpec: {
	source: #RasterSourceBinding
	// per-layer opacity multiplier in [0, 1].
	opacity?: float & >=0 & <=1 | *1.0
}

// tile source binding for a raster layer.
#RasterSourceBinding: {
	// logical collection identifier the bin maps to a `RasterSource` impl.
	collection: string
	// opaque backend locator (url template, cog key, ...).
	locator: string
	// native crs of the source tiles.
	source_crs: string
	// tile edge length in pixels. defaults to 256.
	tile_size?: int & >0 | *256
	// inclusive maximum zoom level.
	max_level: int & >=0
}
