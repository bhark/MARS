//! serde-derived AST for OGC SLD 1.0.0 / 1.1.0 and SE 1.1.0.
//!
//! Purely structural - no lowering, no interpretation. Downstream `lower::*`
//! modules walk this tree.
//!
//! Namespace handling is best-effort: the input XML is pre-walked with
//! [`quick_xml::Reader`] and every element/attribute name is rewritten to its
//! local part. CssParameter (SLD 1.0) and SvgParameter (SE 1.1) collapse to a
//! single element name during the same pass. This keeps the derived structs
//! free of per-version aliases and absorbs the wild namespace inconsistency of
//! real-world authoring tools.

// fields/variants are consumed by lower::* modules landing in A2-A9; A1 ships
// the structural surface ahead of those consumers.
#![allow(dead_code)]

use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::Writer;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::name::QName;
use serde::Deserialize;

use crate::error::SldError;

/// Parse SLD XML into a structural AST. Strips namespace prefixes and
/// normalises SvgParameter -> CssParameter before deserialising.
pub(crate) fn parse_ast(xml: &str) -> Result<SldAst, SldError> {
    let normalised = strip_prefixes(xml)?;
    let ast: SldAst = quick_xml::de::from_str(&normalised)?;
    Ok(ast)
}

// xml normalisation: strip namespace prefixes from element + attribute names
// and rewrite SvgParameter -> CssParameter so both spec versions hit one
// derive path. emits to a string buffer (sld documents are kilobytes, not
// megabytes).
pub(super) fn strip_prefixes(xml: &str) -> Result<String, SldError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::with_capacity(xml.len())));

    loop {
        match reader.read_event().map_err(|e| SldError::Malformed(e.to_string()))? {
            Event::Eof => break,
            Event::Start(e) => {
                let rewritten = rewrite_start(&e)?;
                writer
                    .write_event(Event::Start(rewritten))
                    .map_err(|e| SldError::Malformed(e.to_string()))?;
            }
            Event::Empty(e) => {
                let rewritten = rewrite_start(&e)?;
                writer
                    .write_event(Event::Empty(rewritten))
                    .map_err(|e| SldError::Malformed(e.to_string()))?;
            }
            Event::End(e) => {
                let local = local_name_str(e.name());
                let normalised = canonical_local_name(&local);
                writer
                    .write_event(Event::End(BytesEnd::new(normalised.into_owned())))
                    .map_err(|e| SldError::Malformed(e.to_string()))?;
            }
            other => {
                writer
                    .write_event(other)
                    .map_err(|e| SldError::Malformed(e.to_string()))?;
            }
        }
    }

    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| SldError::Malformed(format!("utf8: {e}")))
}

fn rewrite_start<'a>(e: &BytesStart<'a>) -> Result<BytesStart<'static>, SldError> {
    let local = local_name_str(e.name());
    let normalised = canonical_local_name(&local);
    let mut out = BytesStart::new(normalised.into_owned());

    for attr in e.attributes() {
        let attr = attr.map_err(|err| SldError::Malformed(err.to_string()))?;
        let key_full = std::str::from_utf8(attr.key.as_ref())
            .map_err(|err| SldError::Malformed(format!("attr key utf8: {err}")))?;
        // drop namespace declarations; the dispatcher no longer needs them
        if key_full == "xmlns" || key_full.starts_with("xmlns:") {
            continue;
        }
        let local_key = local_name_str(attr.key);
        let value = std::str::from_utf8(attr.value.as_ref())
            .map_err(|err| SldError::Malformed(format!("attr value utf8: {err}")))?
            .to_string();
        out.push_attribute((local_key.as_ref(), value.as_str()));
    }
    Ok(out)
}

fn local_name_str<'a>(name: QName<'a>) -> std::borrow::Cow<'a, str> {
    let local = name.local_name();
    String::from_utf8_lossy(local.as_ref()).into_owned().into()
}

// collapses spec-variant synonyms into one canonical element name. SvgParameter
// (SE 1.1) is identical in shape to CssParameter (SLD 1.0); folding here keeps
// the AST single-pathed.
fn canonical_local_name(name: &str) -> std::borrow::Cow<'_, str> {
    match name {
        "SvgParameter" => std::borrow::Cow::Borrowed("CssParameter"),
        _ => std::borrow::Cow::Borrowed(name),
    }
}

/// Root: `<StyledLayerDescriptor>`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename = "StyledLayerDescriptor")]
pub(crate) struct SldAst {
    #[serde(rename = "@version", default)]
    pub version: Option<String>,
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Abstract", default)]
    pub abstract_: Option<String>,
    #[serde(rename = "$value", default)]
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum Layer {
    NamedLayer(NamedLayer),
    UserLayer(UserLayer),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NamedLayer {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Description", default)]
    pub description: Option<Description>,
    #[serde(rename = "$value", default)]
    pub styles: Vec<LayerStyle>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct UserLayer {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Description", default)]
    pub description: Option<Description>,
    #[serde(rename = "LayerFeatureConstraints", default)]
    pub layer_feature_constraints: Option<Opaque>,
    #[serde(rename = "$value", default)]
    pub styles: Vec<LayerStyle>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum LayerStyle {
    UserStyle(UserStyle),
    NamedStyle(NamedStyle),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct UserStyle {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Abstract", default)]
    pub abstract_: Option<String>,
    #[serde(rename = "IsDefault", default)]
    pub is_default: Option<String>,
    #[serde(rename = "$value", default)]
    pub feature_type_styles: Vec<FeatureTypeStyleKind>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NamedStyle {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum FeatureTypeStyleKind {
    FeatureTypeStyle(FeatureTypeStyle),
    CoverageStyle(FeatureTypeStyle),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct FeatureTypeStyle {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Abstract", default)]
    pub abstract_: Option<String>,
    #[serde(rename = "FeatureTypeName", default)]
    pub feature_type_name: Option<String>,
    #[serde(rename = "CoverageName", default)]
    pub coverage_name: Option<String>,
    #[serde(rename = "SemanticTypeIdentifier", default)]
    pub semantic_type_identifier: Vec<String>,
    #[serde(rename = "Rule", default)]
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Rule {
    #[serde(rename = "Name", default)]
    pub name: Option<String>,
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Abstract", default)]
    pub abstract_: Option<String>,
    #[serde(rename = "LegendGraphic", default)]
    pub legend_graphic: Option<Opaque>,
    #[serde(rename = "Filter", default)]
    pub filter: Option<Filter>,
    #[serde(rename = "ElseFilter", default)]
    pub else_filter: Option<EmptyMarker>,
    #[serde(rename = "MinScaleDenominator", default)]
    pub min_scale_denominator: Option<String>,
    #[serde(rename = "MaxScaleDenominator", default)]
    pub max_scale_denominator: Option<String>,
    #[serde(rename = "$value", default)]
    pub symbolizers: Vec<Symbolizer>,
}

/// Marker for empty elements (`<ElseFilter/>`).
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct EmptyMarker {}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum Symbolizer {
    // boxed: TextSymbolizer is ~1KB; keep all variants uniform indirection
    #[serde(rename = "PointSymbolizer")]
    Point(Box<PointSymbolizer>),
    #[serde(rename = "LineSymbolizer")]
    Line(Box<LineSymbolizer>),
    #[serde(rename = "PolygonSymbolizer")]
    Polygon(Box<PolygonSymbolizer>),
    #[serde(rename = "TextSymbolizer")]
    Text(Box<TextSymbolizer>),
    #[serde(rename = "RasterSymbolizer")]
    Raster(Box<RasterSymbolizer>),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct PointSymbolizer {
    #[serde(rename = "Geometry", default)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "Graphic", default)]
    pub graphic: Option<Graphic>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct LineSymbolizer {
    #[serde(rename = "Geometry", default)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "Stroke", default)]
    pub stroke: Option<Stroke>,
    #[serde(rename = "PerpendicularOffset", default)]
    pub perpendicular_offset: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct PolygonSymbolizer {
    #[serde(rename = "Geometry", default)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "Fill", default)]
    pub fill: Option<Fill>,
    #[serde(rename = "Stroke", default)]
    pub stroke: Option<Stroke>,
    #[serde(rename = "Displacement", default)]
    pub displacement: Option<Displacement>,
    #[serde(rename = "PerpendicularOffset", default)]
    pub perpendicular_offset: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct TextSymbolizer {
    #[serde(rename = "Geometry", default)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "Label", default)]
    pub label: Option<Label>,
    #[serde(rename = "Font", default)]
    pub font: Option<Font>,
    #[serde(rename = "LabelPlacement", default)]
    pub label_placement: Option<LabelPlacement>,
    #[serde(rename = "Halo", default)]
    pub halo: Option<Halo>,
    #[serde(rename = "Fill", default)]
    pub fill: Option<Fill>,
    #[serde(rename = "Priority", default)]
    pub priority: Option<String>,
    #[serde(rename = "VendorOption", default)]
    pub vendor_options: Vec<VendorOption>,
    #[serde(rename = "Graphic", default)]
    pub graphic: Option<Graphic>,
}

/// `sld:RasterSymbolizer`. Captures the spec-meaningful raster styling knobs:
/// `Opacity`, `ChannelSelection`, `ContrastEnhancement`, `ColorMap`. The
/// remaining children (`OverlapBehavior`, `ShadedRelief`, `ImageOutline`)
/// stay opaque - lowering warns and drops them.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct RasterSymbolizer {
    #[serde(rename = "Geometry", default)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "Opacity", default)]
    pub opacity: Option<Opaque>,
    #[serde(rename = "ChannelSelection", default)]
    pub channel_selection: Option<ChannelSelection>,
    #[serde(rename = "OverlapBehavior", default)]
    pub overlap_behavior: Option<Opaque>,
    #[serde(rename = "ColorMap", default)]
    pub color_map: Option<ColorMap>,
    #[serde(rename = "ContrastEnhancement", default)]
    pub contrast_enhancement: Option<ContrastEnhancement>,
    #[serde(rename = "ShadedRelief", default)]
    pub shaded_relief: Option<Opaque>,
    #[serde(rename = "ImageOutline", default)]
    pub image_outline: Option<Opaque>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ChannelSelection {
    #[serde(rename = "RedChannel", default)]
    pub red: Option<SelectedChannel>,
    #[serde(rename = "GreenChannel", default)]
    pub green: Option<SelectedChannel>,
    #[serde(rename = "BlueChannel", default)]
    pub blue: Option<SelectedChannel>,
    #[serde(rename = "GrayChannel", default)]
    pub gray: Option<SelectedChannel>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct SelectedChannel {
    #[serde(rename = "SourceChannelName", default)]
    pub source_channel_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ContrastEnhancement {
    #[serde(rename = "Normalize", default)]
    pub normalize: Option<Opaque>,
    #[serde(rename = "Histogram", default)]
    pub histogram: Option<Opaque>,
    #[serde(rename = "GammaValue", default)]
    pub gamma_value: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ColorMap {
    #[serde(rename = "@type", default)]
    pub map_type: Option<String>,
    #[serde(rename = "ColorMapEntry", default)]
    pub entries: Vec<ColorMapEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ColorMapEntry {
    #[serde(rename = "@color", default)]
    pub color: Option<String>,
    #[serde(rename = "@quantity", default)]
    pub quantity: Option<String>,
    #[serde(rename = "@opacity", default)]
    pub opacity: Option<String>,
    #[serde(rename = "@label", default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Geometry {
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Stroke {
    #[serde(rename = "CssParameter", default)]
    pub parameters: Vec<ParameterValueType>,
    #[serde(rename = "GraphicFill", default)]
    pub graphic_fill: Option<GraphicFill>,
    #[serde(rename = "GraphicStroke", default)]
    pub graphic_stroke: Option<GraphicStroke>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Fill {
    #[serde(rename = "CssParameter", default)]
    pub parameters: Vec<ParameterValueType>,
    #[serde(rename = "GraphicFill", default)]
    pub graphic_fill: Option<GraphicFill>,
    // SLD/SE has no first-class gradient symbolizer; MARS carries gradients
    // via a vendor-option convention documented in bin/mars-import-sld/.
    #[serde(rename = "VendorOption", default)]
    pub vendor_options: Vec<VendorOption>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GraphicFill {
    #[serde(rename = "Graphic", default)]
    pub graphic: Option<Graphic>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GraphicStroke {
    #[serde(rename = "Graphic", default)]
    pub graphic: Option<Graphic>,
    #[serde(rename = "InitialGap", default)]
    pub initial_gap: Option<String>,
    #[serde(rename = "Gap", default)]
    pub gap: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Graphic {
    #[serde(rename = "$value", default)]
    pub sources: Vec<GraphicSource>,
    #[serde(rename = "Opacity", default)]
    pub opacity: Option<String>,
    #[serde(rename = "Size", default)]
    pub size: Option<String>,
    #[serde(rename = "Rotation", default)]
    pub rotation: Option<String>,
    #[serde(rename = "AnchorPoint", default)]
    pub anchor_point: Option<AnchorPoint>,
    #[serde(rename = "Displacement", default)]
    pub displacement: Option<Displacement>,
    #[serde(rename = "Gap", default)]
    pub gap: Option<String>,
    #[serde(rename = "InitialGap", default)]
    pub initial_gap: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum GraphicSource {
    // boxed: Mark holds many nested optionals and dwarfs ExternalGraphic
    Mark(Box<Mark>),
    ExternalGraphic(Box<ExternalGraphic>),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Mark {
    #[serde(rename = "WellKnownName", default)]
    pub well_known_name: Option<String>,
    #[serde(rename = "OnlineResource", default)]
    pub online_resource: Option<OnlineResource>,
    #[serde(rename = "Format", default)]
    pub format: Option<String>,
    #[serde(rename = "Fill", default)]
    pub fill: Option<Fill>,
    #[serde(rename = "Stroke", default)]
    pub stroke: Option<Stroke>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ExternalGraphic {
    #[serde(rename = "OnlineResource", default)]
    pub online_resource: Option<OnlineResource>,
    #[serde(rename = "InlineContent", default)]
    pub inline_content: Option<Opaque>,
    #[serde(rename = "Format", default)]
    pub format: Option<String>,
    #[serde(rename = "ColorReplacement", default)]
    pub color_replacement: Vec<Opaque>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct OnlineResource {
    // xlink:href becomes plain `href` after prefix stripping
    #[serde(rename = "@href", default)]
    pub href: Option<String>,
    #[serde(rename = "@type", default)]
    pub type_: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Font {
    #[serde(rename = "CssParameter", default)]
    pub parameters: Vec<ParameterValueType>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Halo {
    #[serde(rename = "Radius", default)]
    pub radius: Option<String>,
    #[serde(rename = "Fill", default)]
    pub fill: Option<Fill>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct LabelPlacement {
    #[serde(rename = "PointPlacement", default)]
    pub point_placement: Option<PointPlacement>,
    #[serde(rename = "LinePlacement", default)]
    pub line_placement: Option<LinePlacement>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct PointPlacement {
    #[serde(rename = "AnchorPoint", default)]
    pub anchor_point: Option<AnchorPoint>,
    #[serde(rename = "Displacement", default)]
    pub displacement: Option<Displacement>,
    #[serde(rename = "Rotation", default)]
    pub rotation: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct LinePlacement {
    #[serde(rename = "PerpendicularOffset", default)]
    pub perpendicular_offset: Option<String>,
    #[serde(rename = "Gap", default)]
    pub gap: Option<String>,
    #[serde(rename = "InitialGap", default)]
    pub initial_gap: Option<String>,
    #[serde(rename = "GeneralizeLine", default)]
    pub generalize_line: Option<String>,
    #[serde(rename = "Aligned", default)]
    pub aligned: Option<String>,
    #[serde(rename = "IsRepeated", default)]
    pub is_repeated: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct AnchorPoint {
    #[serde(rename = "AnchorPointX", default)]
    pub x: Option<String>,
    #[serde(rename = "AnchorPointY", default)]
    pub y: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Displacement {
    #[serde(rename = "DisplacementX", default)]
    pub x: Option<String>,
    #[serde(rename = "DisplacementY", default)]
    pub y: Option<String>,
}

/// Mixed-content `<Label>` body: literal text segments interleaved with
/// PropertyName / Literal references and SE 1.1 functions (captured opaquely).
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Label {
    #[serde(rename = "$value", default)]
    pub segments: Vec<LabelSegment>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum LabelSegment {
    PropertyName(String),
    Literal(String),
    #[serde(rename = "$text")]
    Text(String),
    // catch-all for SE 1.1 function elements (FormatNumber, Concatenate, ...)
    #[serde(other)]
    Other,
}

/// SvgParameter (SE 1.1) is normalised to this same element name during parse.
/// Consumed downstream by [`crate::svg_param`].
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ParameterValueType {
    #[serde(rename = "@name", default)]
    pub name: String,
    #[serde(rename = "$value", default)]
    pub value: Vec<ParameterValueSegment>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum ParameterValueSegment {
    PropertyName(String),
    Literal(String),
    #[serde(rename = "$text")]
    Text(String),
    #[serde(other)]
    Other,
}

/// Filter expression tree. Mirrors OGC Filter Encoding 1.0 / 1.1. Leaves are
/// captured as raw strings; downstream `crate::filter` lowers to
/// [`mars_expr::Expr`]. Unsupported branches (spatial, function, id) keep
/// their payload opaque so the lowering pass can emit a single warning and
/// drop the rule cleanly.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Filter {
    #[serde(rename = "$value")]
    pub expr: FilterExpr,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum FilterExpr {
    And(LogicOp),
    Or(LogicOp),
    Not(NotOp),
    PropertyIsEqualTo(BinaryCmp),
    PropertyIsNotEqualTo(BinaryCmp),
    PropertyIsLessThan(BinaryCmp),
    PropertyIsGreaterThan(BinaryCmp),
    PropertyIsLessThanOrEqualTo(BinaryCmp),
    PropertyIsGreaterThanOrEqualTo(BinaryCmp),
    PropertyIsBetween(BetweenOp),
    PropertyIsLike(LikeOp),
    PropertyIsNull(NullOp),
    Function(FunctionCall),
    // spatial predicates carry a structured payload: optional PropertyName,
    // an inline gml geometry (Point/LineString/Polygon/Box/Envelope), and an
    // optional ogc:Distance for DWithin/Beyond. lowering walks these and
    // emits a CQL2-shaped `S_FOO(geom, WKT)` source string.
    #[serde(rename = "BBOX")]
    Bbox(SpatialOp),
    Intersects(SpatialOp),
    Contains(SpatialOp),
    Crosses(SpatialOp),
    Disjoint(SpatialOp),
    Equals(SpatialOp),
    Overlaps(SpatialOp),
    Touches(SpatialOp),
    Within(SpatialOp),
    DWithin(SpatialOp),
    Beyond(SpatialOp),
    // id ops carry no useful payload for mars-expr lowering; stay opaque.
    FeatureId(Opaque),
    GmlObjectId(Opaque),
    ResourceId(Opaque),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct SpatialOp {
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
    // gml 1.0 uses <Box>, gml 1.1 uses <Envelope>; both encode an
    // axis-aligned rectangle for ogc:BBOX (or as the second operand of any
    // geometric op when the author happens to inline a rectangle).
    #[serde(rename = "Box", default)]
    pub gml_box: Option<GmlBox>,
    #[serde(rename = "Envelope", default)]
    pub envelope: Option<GmlEnvelope>,
    #[serde(rename = "Point", default)]
    pub point: Option<GmlPoint>,
    #[serde(rename = "LineString", default)]
    pub line_string: Option<GmlLineString>,
    #[serde(rename = "Polygon", default)]
    pub polygon: Option<GmlPolygon>,
    // ogc:Distance carries a units attribute and a numeric body; only used by
    // DWithin / Beyond.
    #[serde(rename = "Distance", default)]
    pub distance: Option<DistanceValue>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlBox {
    #[serde(rename = "@srsName", default)]
    pub srs_name: Option<String>,
    // gml 1.0 / gml 2.x: <coordinates>x1,y1 x2,y2</coordinates>.
    #[serde(rename = "coordinates", default)]
    pub coordinates: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlEnvelope {
    #[serde(rename = "@srsName", default)]
    pub srs_name: Option<String>,
    // gml 3.x: <lowerCorner>x y</lowerCorner><upperCorner>x y</upperCorner>.
    #[serde(rename = "lowerCorner", default)]
    pub lower_corner: Option<String>,
    #[serde(rename = "upperCorner", default)]
    pub upper_corner: Option<String>,
    // gml 2.x fallback uses the same <coordinates> shape as gml:Box.
    #[serde(rename = "coordinates", default)]
    pub coordinates: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlPoint {
    #[serde(rename = "@srsName", default)]
    pub srs_name: Option<String>,
    #[serde(rename = "coordinates", default)]
    pub coordinates: Option<String>,
    #[serde(rename = "pos", default)]
    pub pos: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlLineString {
    #[serde(rename = "@srsName", default)]
    pub srs_name: Option<String>,
    #[serde(rename = "coordinates", default)]
    pub coordinates: Option<String>,
    #[serde(rename = "posList", default)]
    pub pos_list: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlPolygon {
    #[serde(rename = "@srsName", default)]
    pub srs_name: Option<String>,
    // gml 2.x uses outerBoundaryIs/LinearRing; gml 3.x uses exterior/LinearRing.
    #[serde(rename = "outerBoundaryIs", default)]
    pub outer_boundary_is: Option<GmlRingHolder>,
    #[serde(rename = "exterior", default)]
    pub exterior: Option<GmlRingHolder>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlRingHolder {
    #[serde(rename = "LinearRing", default)]
    pub linear_ring: Option<GmlLinearRing>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GmlLinearRing {
    #[serde(rename = "coordinates", default)]
    pub coordinates: Option<String>,
    #[serde(rename = "posList", default)]
    pub pos_list: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct DistanceValue {
    #[serde(rename = "@units", default)]
    pub units: Option<String>,
    #[serde(rename = "$text", default)]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct LogicOp {
    #[serde(rename = "$value", default)]
    pub children: Vec<FilterExpr>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NotOp {
    #[serde(rename = "$value")]
    pub child: Box<FilterExpr>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct BinaryCmp {
    #[serde(rename = "@matchCase", default)]
    pub match_case: Option<String>,
    #[serde(rename = "$value", default)]
    pub operands: Vec<FilterOperand>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) enum FilterOperand {
    PropertyName(String),
    Literal(String),
    Function(FunctionCall),
    // arithmetic operators in the filter operand grammar; each carries the
    // two expression operands from the OGC grammar (ogc:Add takes two child
    // expressions, etc.). nesting is recursive via FilterOperand itself.
    Add(BinaryArith),
    Sub(BinaryArith),
    Mul(BinaryArith),
    Div(BinaryArith),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct BinaryArith {
    #[serde(rename = "$value", default)]
    pub operands: Vec<FilterOperand>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct BetweenOp {
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
    #[serde(rename = "LowerBoundary", default)]
    pub lower: Option<Boundary>,
    #[serde(rename = "UpperBoundary", default)]
    pub upper: Option<Boundary>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Boundary {
    #[serde(rename = "Literal", default)]
    pub literal: Option<String>,
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct LikeOp {
    #[serde(rename = "@wildCard", default)]
    pub wild_card: Option<String>,
    #[serde(rename = "@singleChar", default)]
    pub single_char: Option<String>,
    #[serde(rename = "@escapeChar", default)]
    pub escape_char: Option<String>,
    #[serde(rename = "@matchCase", default)]
    pub match_case: Option<String>,
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
    #[serde(rename = "Literal", default)]
    pub literal: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NullOp {
    #[serde(rename = "PropertyName", default)]
    pub property_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct FunctionCall {
    #[serde(rename = "@name", default)]
    pub name: String,
    #[serde(rename = "$value", default)]
    pub args: Vec<FilterOperand>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct VendorOption {
    #[serde(rename = "@name", default)]
    pub name: String,
    #[serde(rename = "$text", default)]
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Description {
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Abstract", default)]
    pub abstract_: Option<String>,
}

/// Opaque element. Used for subtrees the AST captures structurally but does
/// not interpret. Children are dropped; we only retain inner text if any.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Opaque {
    #[serde(rename = "$text", default)]
    pub text: Option<String>,
}

#[cfg(test)]
mod tests;
