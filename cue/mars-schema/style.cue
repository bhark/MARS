package mars_schema

// named style entry as seen on the wire. tagged on `type:` (label | line |
// polygon | point | passes). geometry kinds share the same flat #Style shape;
// `passes` carries an ordered list; `label` has its own #LabelStyle body.
#StyleEntry:
	#StyleEntryLabel |
	#StyleEntryLine |
	#StyleEntryPolygon |
	#StyleEntryPoint |
	#StyleEntryPasses

#StyleEntryLabel: {
	#LabelStyle
	type: "label"
}

#StyleEntryLine: {
	#Style
	type: "line"
	// line styles use stroke, not fill. tiny-skia would implicitly close an
	// open polyline and fill the enclosed region; bottom here makes that a
	// load-time error instead of a render-time disaster.
	fill?: _|_
}

#StyleEntryPolygon: {
	#Style
	type: "polygon"
}

#StyleEntryPoint: {
	#Style
	type: "point"
}

#StyleEntryPasses: {
	type: "passes"
	passes: [#Style, ...#Style]
}

// geometry style (polygon / line / point fill+stroke). all fields optional.
// numeric ranges that rust enforces (finite, positive base sizes) are
// reproduced where expressible.
#Style: {
	// either a literal fill paint or a value expression that resolves to a
	// colour at render time. wire form is untagged: whichever variant matches
	// is the one selected.
	fill?:             #FillPaint | #ValueExpr
	stroke?:           #Colour
	stroke_width?:     #ScaledSize
	stroke_dasharray?: [...float & >=0]
	stroke_linecap?:  #LineCap
	stroke_linejoin?: #LineJoin
	marker?:          #MarkerSymbol
	// alpha multiplier in [0, 1].
	opacity?: float & >=0 & <=1
	// perpendicular stroke offset in pixels.
	stroke_offset_px?:    float
	stroke_gap?:          #StrokeGap
	geom_transform?:      "start" | "end" | "vertices"
	// minimum feature pixel-bbox extent threshold. positive when set.
	min_feature_size_px?: float & >0
	blend_mode?:          #BlendMode
}

// label-typed style.
#LabelStyle: {
	font_family: string
	font_size:   #ScaledSize
	fill:        #Colour
	halo?:       #Halo
	// label priority. wire type is u16; validated 0..=65535 here.
	priority?: int & >=0 & <=65535 | *0
	// min spacing between this label's bbox and every other placed label's bbox.
	min_distance?: float & >=0 | *0
	position?:     #AnchorPosition
	// offset in pixels [dx, dy].
	offset_px?: [float, float]
	// rotation in degrees ccw. either a number or `"[col]"` attribute ref.
	angle?:    #NumericField
	partials?: bool | *false
	force?:    bool | *false
	// pixel wrap budget driving greedy word-wrap. omit for no wrap; explicit
	// `\n` always breaks regardless.
	wrap_width?: float & >0
	// horizontal alignment of lines within the block.
	align?: #TextAlign
	// line-height multiplier; `1.0` is the natural font line height.
	line_spacing?: float & >0 | *1.0
}

// horizontal alignment of lines within a multi-line label block.
#TextAlign: "left" | "center" | "right" | "justify"

// label halo.
#Halo: {
	// accept either `colour` or `color`; rust supports both via serde alias.
	// schema lists the canonical spelling; consumers may also use `color`.
	colour: #Colour
	// halo width in pixels. positive when set; rust validates finite.
	width: float & >=0
}

// anchor position keyword.
#AnchorPosition:
	"ul" | "uc" | "ur" |
	"cl" | "cc" | "cr" |
	"ll" | "lc" | "lr" |
	"auto"

// line cap keyword.
#LineCap: "butt" | "round" | "square"

// line join keyword.
#LineJoin: "miter" | "round" | "bevel"

// per-pass compositing operator. `source-over` is the default and may be
// omitted from authored configs. wire form is kebab-case (matches rust serde).
#BlendMode: "source-over" | "multiply" | "screen" | "overlay" | "darken" | "lighten"

// per-stamp rotation policy for marker-along-line. `tangent` (default) orients
// each stamp to the local tangent; `tangent_reverse` flips 180°; `{static: deg}`
// uses a fixed rotation. exact validation lives in rust.
#MarkerAngleMode: "tangent" | "tangent_reverse" | {static: number}

// stroke-along-line marker repeat policy.
#StrokeGap: {
	// arc-length between successive stamps in pixels. >0 (validated in rust).
	interval_px: float & >0
	// arc-length offset from path start to first stamp. >=0 (validated in rust).
	initial_px?: float & >=0 | *0
	// per-stamp rotation. defaults to `tangent` in rust.
	angle_mode?: #MarkerAngleMode
}

// hex colour `#rrggbb` or `#rrggbbaa`. wire is a lowercase hex string;
// pattern intentionally permissive so authoring tools can accept upper-case
// pre-normalisation. exact validation lives in rust.
#Colour: =~"^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$"

// polygon fill paint. either a bare hex string (solid) or a tagged map.
#FillPaint:
	#Colour |
	#FillPaintSolid |
	#FillPaintHatch |
	#FillPaintImage |
	#FillPaintLinearGradient |
	#FillPaintRadialGradient

// tagged solid (legacy form: bare `#Colour` string above is the canonical wire).
#FillPaintSolid: {
	kind:   "solid"
	colour: #Colour
}

// hatched fill.
#FillPaintHatch: {
	kind: "hatch"
	// spacing in pixels. > 0 (validated in rust).
	spacing: float & >0
	// hatch angle in degrees. finite (validated in rust).
	angle_deg: float
	// line width in pixels. > 0 (validated in rust).
	line_width: float & >0
	colour:     #Colour
}

// tiled image pattern.
#FillPaintImage: {
	kind: "image"
	// keys into renderer-side image registry. resolved via compiler `images_dir`.
	name: string
}

// linear gradient. `start`/`end` are bbox-relative [x, y] in [0, 1]; rust
// clamps/sorts stops at lower-time so out-of-range authoring still renders.
#FillPaintLinearGradient: {
	kind:  "linear_gradient"
	stops: [...#GradientStop]
	start: [float, float]
	end:   [float, float]
}

// radial gradient. `center` bbox-relative; `radius` scales by the longer
// bbox extent at render time. mirrors svg `objectBoundingBox` units.
#FillPaintRadialGradient: {
	kind:   "radial_gradient"
	stops:  [...#GradientStop]
	center: [float, float]
	radius: float
}

// one gradient colour stop.
#GradientStop: {
	offset: float
	colour: #Colour
}

// pixel size with optional clamp + linear scaling with the scale denom.
// accepted wire forms: bare number, `"[col]"` attribute ref, or tagged map.
#ScaledSize:
	float |
	int |
	=~"^\\[[A-Za-z_][A-Za-z0-9_]*\\]$" |
	#ScaledSizeMap

#ScaledSizeMap: {
	// authored base in pixels. positive-finite when no attribute (validated rust).
	base_px?: float
	min_px?:  float & >=0
	max_px?:  float & >=0
	ref_denom?: int & >0
	// attribute column ident: `[A-Za-z_][A-Za-z0-9_]*`. validated in rust.
	attribute?: string
}

// numeric style field: literal or `[col]` attribute reference.
#NumericField:
	float |
	int |
	=~"^\\[[A-Za-z_][A-Za-z0-9_]*\\]$" |
	#NumericFieldStatic |
	#NumericFieldAttribute

#NumericFieldStatic: {
	kind:  "static"
	value: float
}

#NumericFieldAttribute: {
	kind:   "attribute"
	column: string
}

// point marker symbol. shape-tagged on `kind:`; common knobs (`size`,
// `angle`) live alongside.
#MarkerSymbol:
	#MarkerCircle |
	#MarkerSquare |
	#MarkerTriangle |
	#MarkerCross |
	#MarkerX |
	#MarkerPin |
	#MarkerVectorShape |
	#MarkerGlyph

_#MarkerCommon: {
	size?:  #ScaledSize
	angle?: #NumericField
}

#MarkerCircle: {
	_#MarkerCommon
	kind: "circle"
}

#MarkerSquare: {
	_#MarkerCommon
	kind: "square"
}

#MarkerTriangle: {
	_#MarkerCommon
	kind: "triangle"
}

#MarkerCross: {
	_#MarkerCommon
	kind: "cross"
}

#MarkerX: {
	_#MarkerCommon
	kind: "x"
}

#MarkerPin: {
	_#MarkerCommon
	kind: "pin"
}

#MarkerVectorShape: {
	_#MarkerCommon
	kind: "vector_shape"
	// vertices in `[0,1] x [0,1]` local frame.
	points: [...[float, float]]
	// local-frame anchor mapping to the feature anchor. defaults to centre.
	anchor?: [float, float] | *[0.5, 0.5]
	// true for filled polygon, false for open polyline stroke.
	filled?: bool | *true
}

#MarkerGlyph: {
	_#MarkerCommon
	kind:        "glyph"
	font_family: string
	// glyph character (or grapheme cluster). non-empty (validated in rust).
	ch: string
}

// value-producing expression (mars-expr ValueExpr). serde derives the default
// externally-tagged shape: `{"<Variant>": <body>}`. used inside #FillSpec to
// let style attributes be a function of feature attributes.
#ValueExpr:
	{Literal: #ExprLiteral} |
	{Ident: string} |
	{Categorize: {
		value: #ValueExpr
		breaks: [...[#ExprLiteral, #ExprLiteral]]
		default: #ExprLiteral
	}} |
	{Interpolate: {
		value: #ValueExpr
		mode:  "Linear" | "Cubic"
		stops: [...[#ExprLiteral, #ExprLiteral]]
	}} |
	{Recode: {
		value: #ValueExpr
		cases: [...[#ExprLiteral, #ExprLiteral]]
		default: #ExprLiteral
	}}

// literal value used inside expressions. externally tagged like ValueExpr.
// the `Null` variant is `{"Null": null}` because rust's unit variants serde
// as the tag name alone is only the case for tag = "type" enums; the default
// derive emits the bare tag string, e.g. `"Null"`. cue handles both shapes.
#ExprLiteral:
	"Null" |
	{Bool: bool} |
	{Int: int} |
	{Float: float} |
	{String: string}
