#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::ast::{self, ParameterValueSegment, ParameterValueType};
use mars_style::{Colour, FillSpec, MarkerShape};

fn css(name: &str, body: &str) -> ParameterValueType {
    ParameterValueType {
        name: name.into(),
        value: vec![ParameterValueSegment::Text(body.into())],
    }
}

fn mark(name: &str, fill: Option<ast::Fill>, stroke: Option<ast::Stroke>) -> ast::Mark {
    ast::Mark {
        well_known_name: Some(name.into()),
        online_resource: None,
        format: None,
        fill,
        stroke,
    }
}

fn graphic(source: ast::GraphicSource) -> ast::Graphic {
    ast::Graphic {
        sources: vec![source],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    }
}

fn point(graphic: Option<ast::Graphic>) -> ast::PointSymbolizer {
    ast::PointSymbolizer {
        geometry: None,
        graphic,
    }
}

#[test]
fn empty_point_yields_default_style_and_point_hint() {
    let mut w = Vec::new();
    let (style, hint) = lower_point(&point(None), &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Point);
    assert!(style.marker.is_none());
    assert!(style.fill.is_none());
    assert!(style.stroke.is_none());
    assert!(w.is_empty());
}

#[test]
fn circle_marker_with_fill_and_stroke_mirrors_onto_style() {
    let fill = ast::Fill {
        parameters: vec![css("fill", "#ff0000")],
        graphic_fill: None,
        vendor_options: Vec::new(),
    };
    let stroke = ast::Stroke {
        parameters: vec![css("stroke", "#000000"), css("stroke-width", "1.5")],
        graphic_fill: None,
        graphic_stroke: None,
    };
    let g = graphic(ast::GraphicSource::Mark(Box::new(mark(
        "circle",
        Some(fill),
        Some(stroke),
    ))));

    let mut w = Vec::new();
    let (style, hint) = lower_point(&point(Some(g)), &mut w).unwrap();

    assert_eq!(hint, GeomKindHint::Point);
    let marker = style.marker.expect("marker populated");
    assert_eq!(marker.shape, MarkerShape::Circle);
    assert_eq!(
        style.fill,
        Some(FillSpec::Literal(FillPaint::Solid(Colour::rgb(0xff, 0, 0))))
    );
    assert_eq!(style.stroke, Some(Colour::rgb(0, 0, 0)));
    let sw = style.stroke_width.expect("stroke_width populated");
    assert!((sw.base_px - 1.5).abs() < 1e-6);
    assert!(w.is_empty());
}

#[test]
fn graphic_opacity_lifts_to_style_opacity() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("square", None, None))));
    g.opacity = Some("0.5".into());
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    assert_eq!(style.opacity, Some(0.5));
}

#[test]
fn graphic_size_static_routes_to_marker_base_px() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("square", None, None))));
    g.size = Some("12".into());
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    let marker = style.marker.unwrap();
    assert!((marker.size.base_px - 12.0).abs() < 1e-6);
    assert!(marker.size.attribute.is_none());
}

#[test]
fn graphic_size_property_routes_to_marker_attribute() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("circle", None, None))));
    g.size = Some("[radius]".into());
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    let marker = style.marker.unwrap();
    assert_eq!(marker.size.attribute.as_deref(), Some("radius"));
}

#[test]
fn anchor_point_emits_warning_and_otherwise_succeeds() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("square", None, None))));
    g.anchor_point = Some(ast::AnchorPoint {
        x: Some("0.5".into()),
        y: Some("0.5".into()),
    });
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    assert!(style.marker.is_some());
    assert!(w.iter().any(|w| w.kind == "anchor-point-dropped"));
}

#[test]
fn displacement_emits_warning() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("square", None, None))));
    g.displacement = Some(ast::Displacement {
        x: Some("1".into()),
        y: Some("2".into()),
    });
    let mut w = Vec::new();
    let _ = lower_point(&point(Some(g)), &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "displacement-dropped"));
}

#[test]
fn geometry_element_emits_warning() {
    let mut sym = point(None);
    sym.geometry = Some(ast::Geometry {
        property_name: Some("geom_4326".into()),
    });
    let mut w = Vec::new();
    let _ = lower_point(&sym, &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "geometry-dropped"));
}

#[test]
fn shape_uri_on_point_degrades_with_warning_and_drops_marker() {
    let mut g = graphic(ast::GraphicSource::Mark(Box::new(mark("shape://horline", None, None))));
    g.opacity = Some("0.7".into());
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    assert!(style.marker.is_none());
    assert_eq!(style.opacity, Some(0.7));
    assert!(w.iter().any(|w| w.kind == "hatch-on-point-degraded"));
}

#[test]
fn external_image_on_point_becomes_image_marker() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some("https://example.org/icons/pin.png".into()),
            type_: None,
        }),
        inline_content: None,
        format: Some("image/png".into()),
        color_replacement: vec![],
    };
    let g = graphic(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    let m = style.marker.expect("image marker must be present");
    match &m.shape {
        mars_style::MarkerShape::Image { name } => assert_eq!(name, "pin"),
        other => panic!("expected MarkerShape::Image, got {other:?}"),
    }
    // marker_shape pass still emits the image-reservation warning so the
    // image-pack pipeline has visibility into the registered name.
    assert!(w.iter().any(|w| w.kind == "external-graphic-image"));
}

#[test]
fn ttf_external_graphic_on_point_becomes_glyph_marker() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some("ttf://Sans#65".into()),
            type_: None,
        }),
        inline_content: None,
        format: None,
        color_replacement: vec![],
    };
    let g = graphic(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    let marker = style.marker.expect("glyph marker populated");
    let MarkerShape::Glyph { font_family, ch } = marker.shape else {
        panic!("expected Glyph");
    };
    assert_eq!(font_family, "Sans");
    assert_eq!(ch, "A");
    assert!(w.iter().any(|w| w.kind == "external-graphic-glyph"));
}

#[test]
fn missing_well_known_name_yields_default_square_marker() {
    // exercises the "Mark with no WellKnownName" fallback. lower_graphic
    // defaults to square so the rule still emits a visible marker.
    let mark = ast::Mark {
        well_known_name: None,
        online_resource: None,
        format: None,
        fill: None,
        stroke: None,
    };
    let g = graphic(ast::GraphicSource::Mark(Box::new(mark)));
    let mut w = Vec::new();
    let (style, _) = lower_point(&point(Some(g)), &mut w).unwrap();
    let marker = style.marker.unwrap();
    assert_eq!(marker.shape, MarkerShape::Square);
}

#[test]
fn unknown_well_known_name_bubbles_unsupported() {
    let g = graphic(ast::GraphicSource::Mark(Box::new(mark("crescent", None, None))));
    let mut w = Vec::new();
    match lower_point(&point(Some(g)), &mut w) {
        Err(SldError::Unsupported { what }) => assert!(what.contains("crescent")),
        other => panic!("expected Unsupported, got {other:?}"),
    }
}
