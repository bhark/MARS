#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

use crate::ast::{
    ExternalGraphic, Graphic, GraphicSource, GraphicStroke, LineSymbolizer, Mark, OnlineResource,
    ParameterValueSegment, ParameterValueType, Stroke,
};
use mars_style::MarkerShape;

fn css(name: &str, value: &str) -> ParameterValueType {
    ParameterValueType {
        name: name.into(),
        value: vec![ParameterValueSegment::Text(value.into())],
    }
}

fn stroke_with(params: Vec<ParameterValueType>) -> Stroke {
    Stroke {
        parameters: params,
        graphic_fill: None,
        graphic_stroke: None,
    }
}

fn line_with_stroke(stroke: Stroke) -> LineSymbolizer {
    LineSymbolizer {
        geometry: None,
        stroke: Some(stroke),
        perpendicular_offset: None,
    }
}

fn warns() -> Vec<SldWarning> {
    Vec::new()
}

#[test]
fn lower_stroke_basic_colour_and_width() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke", "#112233"), css("stroke-width", "2.5")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.colour, Some(Colour::rgb(0x11, 0x22, 0x33)));
    assert_eq!(bits.width, Some(ScaledSize::from_px(2.5)));
    assert!(w.is_empty());
}

#[test]
fn lower_stroke_opacity_folded_into_colour_alpha() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke", "#ff0000"), css("stroke-opacity", "0.5")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    let c = bits.colour.unwrap();
    assert_eq!((c.r, c.g, c.b), (0xff, 0x00, 0x00));
    assert!(c.a > 0x70 && c.a < 0x90, "alpha {:#x} not ~0x80", c.a);
    assert!(w.is_empty());
}

#[test]
fn lower_stroke_named_colour_supported() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke", "red")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.colour, Some(Colour::rgb(0xff, 0, 0)));
}

#[test]
fn lower_stroke_attribute_width() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-width", "[line_w]")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    let width = bits.width.unwrap();
    assert_eq!(width.attribute.as_deref(), Some("line_w"));
    assert_eq!(width.base_px, 0.0);
}

#[test]
fn lower_stroke_linecap_linejoin() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-linecap", "round"), css("stroke-linejoin", "bevel")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.linecap, Some(LineCap::Round));
    assert_eq!(bits.linejoin, Some(LineJoin::Bevel));
    assert!(w.is_empty());
}

#[test]
fn lower_stroke_linejoin_mitre_alias() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-linejoin", "mitre")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.linejoin, Some(LineJoin::Miter));
}

#[test]
fn lower_stroke_linecap_unknown_warns_and_drops() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-linecap", "fancy")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert!(bits.linecap.is_none());
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].kind, "stroke-linecap-unknown");
}

#[test]
fn lower_stroke_dasharray_whitespace_separated() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-dasharray", "5 3 1 3")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.dasharray, Some(vec![5.0, 3.0, 1.0, 3.0]));
    assert!(w.is_empty());
}

#[test]
fn lower_stroke_dasharray_comma_separated() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-dasharray", "5,3,1,3")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert_eq!(bits.dasharray, Some(vec![5.0, 3.0, 1.0, 3.0]));
}

#[test]
fn lower_stroke_dasharray_malformed_drops_and_warns() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-dasharray", "5 foo 3")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert!(bits.dasharray.is_none());
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].kind, "stroke-dasharray-malformed");
}

#[test]
fn lower_stroke_dashoffset_warns_and_drops() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-dashoffset", "2")]);
    let bits = lower_stroke(&s, &mut w).unwrap();
    assert!(bits.colour.is_none() && bits.width.is_none());
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].kind, "stroke-dashoffset-dropped");
}

#[test]
fn lower_stroke_unknown_param_warns() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke-color-blend-thing", "magic")]);
    lower_stroke(&s, &mut w).unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].kind, "stroke-param-unknown");
}

#[test]
fn lower_stroke_invalid_colour_errors() {
    let mut w = warns();
    let s = stroke_with(vec![css("stroke", "not-a-colour")]);
    assert!(matches!(lower_stroke(&s, &mut w), Err(SldError::InvalidColour(_))));
}

#[test]
fn lower_line_plain_stroke() {
    let mut w = warns();
    let sym = line_with_stroke(stroke_with(vec![css("stroke", "#336699"), css("stroke-width", "1.5")]));
    let (style, hint) = lower_line(&sym, &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Line);
    assert_eq!(style.stroke, Some(Colour::rgb(0x33, 0x66, 0x99)));
    assert_eq!(style.stroke_width, Some(ScaledSize::from_px(1.5)));
    assert!(style.marker.is_none());
    assert!(style.stroke_gap.is_none());
    assert!(style.stroke_offset_px.is_none());
    assert!(w.is_empty());
}

#[test]
fn lower_line_perpendicular_offset_lifts_to_style() {
    let mut w = warns();
    let mut sym = line_with_stroke(stroke_with(vec![css("stroke", "#000")]));
    sym.perpendicular_offset = Some("3.5".into());
    let (style, _) = lower_line(&sym, &mut w).unwrap();
    assert_eq!(style.stroke_offset_px, Some(3.5));
    assert!(w.is_empty());
}

#[test]
fn lower_line_perpendicular_offset_non_numeric_warns() {
    let mut w = warns();
    let mut sym = line_with_stroke(stroke_with(vec![css("stroke", "#000")]));
    sym.perpendicular_offset = Some("[col]".into());
    let (style, _) = lower_line(&sym, &mut w).unwrap();
    assert!(style.stroke_offset_px.is_none());
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].kind, "perpendicular-offset-non-numeric");
}

#[test]
fn lower_line_perpendicular_offset_empty_ignored() {
    let mut w = warns();
    let mut sym = line_with_stroke(stroke_with(vec![css("stroke", "#000")]));
    sym.perpendicular_offset = Some("   ".into());
    let (style, _) = lower_line(&sym, &mut w).unwrap();
    assert!(style.stroke_offset_px.is_none());
    assert!(w.is_empty());
}

#[test]
fn lower_line_no_stroke_yields_empty_style() {
    let mut w = warns();
    let sym = LineSymbolizer {
        geometry: None,
        stroke: None,
        perpendicular_offset: None,
    };
    let (style, hint) = lower_line(&sym, &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Line);
    assert_eq!(style, Style::default());
    assert!(w.is_empty());
}

#[test]
fn lower_line_graphic_stroke_marker_lifts_to_marker_and_gap() {
    let mut w = warns();
    let graphic = Graphic {
        sources: vec![GraphicSource::Mark(Box::new(Mark {
            well_known_name: Some("circle".into()),
            online_resource: None,
            format: None,
            fill: None,
            stroke: None,
        }))],
        opacity: None,
        size: Some("8".into()),
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    };
    let mut stroke = stroke_with(vec![css("stroke", "#000")]);
    stroke.graphic_stroke = Some(GraphicStroke {
        graphic: Some(graphic),
        initial_gap: Some("4".into()),
        gap: Some("16".into()),
    });
    let sym = line_with_stroke(stroke);
    let (style, hint) = lower_line(&sym, &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Line);
    let marker = style.marker.unwrap();
    assert_eq!(marker.shape, MarkerShape::Circle);
    assert_eq!(marker.size.base_px, 8.0);
    let gap = style.stroke_gap.unwrap();
    assert_eq!(gap.interval_px, 16.0);
    assert_eq!(gap.initial_px, 4.0);
}

#[test]
fn lower_line_graphic_stroke_missing_gap_defaults_to_zero() {
    let mut w = warns();
    let graphic = Graphic {
        sources: vec![GraphicSource::Mark(Box::new(Mark {
            well_known_name: Some("triangle".into()),
            online_resource: None,
            format: None,
            fill: None,
            stroke: None,
        }))],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    };
    let mut stroke = stroke_with(vec![]);
    stroke.graphic_stroke = Some(GraphicStroke {
        graphic: Some(graphic),
        initial_gap: None,
        gap: None,
    });
    let sym = line_with_stroke(stroke);
    let (style, _) = lower_line(&sym, &mut w).unwrap();
    let gap = style.stroke_gap.unwrap();
    assert_eq!(gap.interval_px, 0.0);
    assert_eq!(gap.initial_px, 0.0);
}

#[test]
fn lower_line_graphic_stroke_image_degrades_with_warning() {
    let mut w = warns();
    let graphic = Graphic {
        sources: vec![GraphicSource::ExternalGraphic(Box::new(ExternalGraphic {
            online_resource: Some(OnlineResource {
                href: Some("file://thing.png".into()),
                type_: None,
            }),
            inline_content: None,
            format: Some("image/png".into()),
            color_replacement: vec![],
        }))],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    };
    let mut stroke = stroke_with(vec![css("stroke", "#000")]);
    stroke.graphic_stroke = Some(GraphicStroke {
        graphic: Some(graphic),
        initial_gap: None,
        gap: None,
    });
    let sym = line_with_stroke(stroke);
    let (style, _) = lower_line(&sym, &mut w).unwrap();
    assert!(style.marker.is_none());
    assert!(style.stroke_gap.is_none());
    // expect external-graphic-image warning + graphic-stroke-degraded warning
    let kinds: Vec<&str> = w.iter().map(|x| x.kind).collect();
    assert!(kinds.contains(&"graphic-stroke-degraded"), "{kinds:?}");
}

#[test]
fn lower_line_graphic_fill_on_line_warns() {
    let mut w = warns();
    let mut stroke = stroke_with(vec![css("stroke", "#000")]);
    stroke.graphic_fill = Some(crate::ast::GraphicFill { graphic: None });
    let sym = line_with_stroke(stroke);
    let (_style, _) = lower_line(&sym, &mut w).unwrap();
    let kinds: Vec<&str> = w.iter().map(|x| x.kind).collect();
    assert!(kinds.contains(&"graphic-fill-on-line-dropped"), "{kinds:?}");
}

#[test]
fn lower_line_graphic_stroke_malformed_no_graphic_errors() {
    let mut w = warns();
    let mut stroke = stroke_with(vec![]);
    stroke.graphic_stroke = Some(GraphicStroke {
        graphic: None,
        initial_gap: None,
        gap: None,
    });
    let sym = line_with_stroke(stroke);
    assert!(matches!(lower_line(&sym, &mut w), Err(SldError::Malformed(_))));
}

#[test]
fn lower_line_graphic_stroke_bad_gap_literal_errors() {
    let mut w = warns();
    let graphic = Graphic {
        sources: vec![GraphicSource::Mark(Box::new(Mark {
            well_known_name: Some("square".into()),
            online_resource: None,
            format: None,
            fill: None,
            stroke: None,
        }))],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    };
    let mut stroke = stroke_with(vec![]);
    stroke.graphic_stroke = Some(GraphicStroke {
        graphic: Some(graphic),
        initial_gap: None,
        gap: Some("not-a-number".into()),
    });
    let sym = line_with_stroke(stroke);
    assert!(matches!(lower_line(&sym, &mut w), Err(SldError::Malformed(_))));
}
