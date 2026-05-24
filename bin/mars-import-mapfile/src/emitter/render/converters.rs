//! pure converters: `Skeleton` style/marker/label/class fragments and the
//! emitter's per-style intermediate model -> the `mars_config` /
//! `mars_style` runtime shapes. each function is total and side-effect
//! free apart from a `warn!` on best-effort fallbacks (unknown style
//! type, unknown vectorfile format). orchestration lives in `render.rs`.

use mars_config::{
    Class, ClassStyle, IncludeItems, IncludeMode, LabelStyleAttach, LayerLabel, ScaleWindow, StyleEntry,
    VectorFileFormat,
};
use mars_style::{
    AnchorPosition, Colour, FillPaint, FillSpec, GeomTransform, Halo, LabelStyle, LineCap, LineJoin, MarkerShape,
    MarkerSymbol, NumericField, Placement, ScaledSize, StrokeGap, Style,
};
use tracing::warn;

use super::super::skeleton::{ClassSkeleton, ClassStyleAttach, IncludeItemsSkeleton, LabelSkeleton};
use super::super::style_model::{EmitFill, EmitLinePlacement, EmitMarker, EmitNumeric, MarkerKind, StyleDef};

pub(super) fn styledef_to_entry(st: &StyleDef) -> StyleEntry {
    match st.style_type.as_str() {
        "label" => StyleEntry::Label(styledef_to_label(st)),
        "line" => StyleEntry::Line(styledef_to_style(st)),
        "polygon" => StyleEntry::Polygon(styledef_to_style(st)),
        "point" => StyleEntry::Point(styledef_to_style(st)),
        other => {
            warn!(style_type = %other, "unknown style_type from importer; defaulting to polygon");
            StyleEntry::Polygon(styledef_to_style(st))
        }
    }
}

fn styledef_to_label(st: &StyleDef) -> LabelStyle {
    let fill = match &st.fill {
        Some(EmitFill::Hex(c)) => *c,
        _ => Colour::rgb(0, 0, 0),
    };
    let halo = match (st.halo_color, st.halo_width) {
        (Some(c), w) => Some(Halo {
            colour: c,
            width: w.unwrap_or(1.0),
        }),
        _ => None,
    };
    let angle = if let Some(col) = &st.angle_attribute {
        Some(NumericField::Attribute(col.clone()))
    } else {
        st.angle_deg.map(NumericField::Static)
    };
    LabelStyle {
        font_family: st.font_family.clone().unwrap_or_default(),
        font_size: ScaledSize::from_px(st.font_size.unwrap_or(10.0)),
        fill,
        halo,
        priority: st.priority.unwrap_or(0),
        min_distance: st.min_distance.unwrap_or(0.0),
        position: st.position.unwrap_or(AnchorPosition::Auto),
        offset_px: st.offset_px.unwrap_or((0.0, 0.0)),
        angle,
        partials: st.partials.unwrap_or(false),
        force: st.force.unwrap_or(false),
        wrap_width: None,
        align: mars_style::TextAlign::default(),
        line_spacing: 1.0,
    }
}

fn styledef_to_style(st: &StyleDef) -> Style {
    Style {
        fill: st.fill.as_ref().map(emit_fill_to_paint).map(FillSpec::Literal),
        stroke: st.stroke,
        stroke_width: st.stroke_width.map(ScaledSize::from_px),
        stroke_dasharray: st.stroke_dasharray.clone(),
        stroke_dashoffset_px: None,
        stroke_dash_colors: None,
        stroke_linecap: st.stroke_linecap.and_then(parse_line_cap),
        stroke_linejoin: st.stroke_linejoin.and_then(parse_line_join),
        marker: st.marker.as_ref().map(emit_marker_to_symbol),
        opacity: st.opacity,
        stroke_offset_px: st.stroke_offset_px,
        stroke_gap: st.stroke_gap.map(|g| StrokeGap {
            interval_px: g.interval_px,
            initial_px: g.initial_px,
            angle_mode: Default::default(),
        }),
        geom_transform: st.geom_transform.and_then(parse_geom_transform),
        min_feature_size_px: st.min_feature_size_px,
        blend_mode: st.blend_mode,
    }
}

fn emit_fill_to_paint(f: &EmitFill) -> FillPaint {
    match f {
        EmitFill::Hex(c) => FillPaint::Solid(*c),
        EmitFill::Hatch {
            spacing,
            angle_deg,
            line_width,
            colour,
        } => FillPaint::Hatch {
            spacing: *spacing,
            angle_deg: *angle_deg,
            line_width: *line_width,
            colour: *colour,
        },
        EmitFill::Image { name } => FillPaint::Image { name: name.clone() },
    }
}

fn emit_marker_to_symbol(m: &EmitMarker) -> MarkerSymbol {
    match m {
        EmitMarker::Builtin {
            kind,
            size,
            size_attribute,
            angle,
        } => MarkerSymbol {
            shape: marker_kind_to_shape(*kind),
            size: scaled_size_with_attr(*size, size_attribute.as_deref()),
            angle: angle.as_ref().map(numeric_to_field),
        },
        EmitMarker::Vector {
            points,
            anchor,
            filled,
            size,
            size_attribute,
            angle,
        } => MarkerSymbol {
            shape: MarkerShape::VectorShape {
                points: points.clone(),
                anchor: anchor.unwrap_or((0.5, 0.5)),
                filled: *filled,
            },
            size: scaled_size_with_attr(*size, size_attribute.as_deref()),
            angle: angle.as_ref().map(numeric_to_field),
        },
        EmitMarker::Glyph {
            font_family,
            character,
            size,
            size_attribute,
            angle,
        } => MarkerSymbol {
            shape: MarkerShape::Glyph {
                font_family: font_family.clone(),
                ch: character.clone(),
            },
            size: scaled_size_with_attr(*size, size_attribute.as_deref()),
            angle: angle.as_ref().map(numeric_to_field),
        },
    }
}

fn marker_kind_to_shape(k: MarkerKind) -> MarkerShape {
    match k {
        MarkerKind::Circle => MarkerShape::Circle,
        MarkerKind::Square => MarkerShape::Square,
        MarkerKind::Triangle => MarkerShape::Triangle,
        MarkerKind::Cross => MarkerShape::Cross,
        MarkerKind::X => MarkerShape::X,
        MarkerKind::Pin => MarkerShape::Pin,
    }
}

fn scaled_size_with_attr(size_px: f32, attr: Option<&str>) -> ScaledSize {
    ScaledSize {
        base_px: size_px,
        min_px: None,
        max_px: None,
        ref_denom: None,
        attribute: attr.map(str::to_owned),
    }
}

fn numeric_to_field(n: &EmitNumeric) -> NumericField {
    match n {
        EmitNumeric::Static(v) => NumericField::Static(*v),
        EmitNumeric::Attribute(c) => NumericField::Attribute(c.clone()),
    }
}

fn parse_line_cap(s: &'static str) -> Option<LineCap> {
    match s {
        "butt" => Some(LineCap::Butt),
        "round" => Some(LineCap::Round),
        "square" => Some(LineCap::Square),
        _ => None,
    }
}

fn parse_line_join(s: &'static str) -> Option<LineJoin> {
    match s {
        "miter" => Some(LineJoin::Miter),
        "round" => Some(LineJoin::Round),
        "bevel" => Some(LineJoin::Bevel),
        _ => None,
    }
}

fn parse_geom_transform(s: &'static str) -> Option<GeomTransform> {
    match s {
        "start" => Some(GeomTransform::Start),
        "end" => Some(GeomTransform::End),
        "vertices" => Some(GeomTransform::Vertices),
        _ => None,
    }
}

pub(super) fn parse_vectorfile_format(s: &str) -> VectorFileFormat {
    match s {
        "flat_geobuf" => VectorFileFormat::FlatGeobuf,
        "geo_json" => VectorFileFormat::GeoJson,
        "shapefile" => VectorFileFormat::Shapefile,
        "geo_package" => VectorFileFormat::GeoPackage,
        "geo_parquet" => VectorFileFormat::GeoParquet,
        other => {
            warn!(format = %other, "unknown vectorfile format from importer; defaulting to geo_json");
            VectorFileFormat::GeoJson
        }
    }
}

pub(super) fn class_skel_to_class(cls: &ClassSkeleton) -> Class {
    let style = match &cls.style {
        ClassStyleAttach::Ref(name) => ClassStyle::Ref { name: name.clone() },
        ClassStyleAttach::Passes(passes) => ClassStyle::Passes {
            passes: passes.iter().map(styledef_to_style).collect(),
        },
    };
    Class {
        name: cls.name.clone(),
        title: cls.title.clone().unwrap_or_default(),
        when: cls.when.clone(),
        scale: if cls.min_scale_denom.is_some() || cls.max_scale_denom.is_some() {
            Some(ScaleWindow {
                min: cls.min_scale_denom,
                max: cls.max_scale_denom,
            })
        } else {
            None
        },
        style,
        label: cls.label.as_ref().map(label_skel_to_layer_label),
        is_else: false,
    }
}

pub(super) fn label_skel_to_layer_label(lbl: &LabelSkeleton) -> LayerLabel {
    LayerLabel {
        style: LabelStyleAttach::Ref {
            name: lbl.style_ref.clone(),
        },
        text: lbl.text.clone(),
        placement: lbl.placement_line.map(line_placement_to_placement),
    }
}

fn line_placement_to_placement(p: EmitLinePlacement) -> Placement {
    // mirror mars_style::Placement::Line defaults verbatim so a missing
    // mapfile knob round-trips through the same value the wire-form default
    // would supply.
    Placement::Line {
        repeat_m: p.repeat_m.unwrap_or(250.0),
        max_angle_delta_deg: p.max_angle_delta_deg.unwrap_or(25.0),
        angle_mode: p.angle_mode.unwrap_or_default(),
    }
}

pub(super) fn include_items_to_config(items: &IncludeItemsSkeleton) -> IncludeItems {
    match items {
        IncludeItemsSkeleton::All => IncludeItems {
            mode: IncludeMode::All,
            names: Vec::new(),
        },
        IncludeItemsSkeleton::None => IncludeItems {
            mode: IncludeMode::None,
            names: Vec::new(),
        },
        IncludeItemsSkeleton::Explicit(names) => IncludeItems {
            mode: IncludeMode::Explicit,
            names: names.clone(),
        },
    }
}
