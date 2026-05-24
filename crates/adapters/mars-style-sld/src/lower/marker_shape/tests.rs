#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::ast::{self, ParameterValueSegment, ParameterValueType};

fn graphic_with(source: ast::GraphicSource) -> ast::Graphic {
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

fn mark(name: &str) -> ast::Mark {
    ast::Mark {
        well_known_name: Some(name.into()),
        online_resource: None,
        format: None,
        fill: None,
        stroke: None,
    }
}

fn css(name: &str, body: &str) -> ParameterValueType {
    ParameterValueType {
        name: name.into(),
        value: vec![ParameterValueSegment::Text(body.into())],
    }
}

fn mark_with(name: &str, fill: Option<ast::Fill>, stroke: Option<ast::Stroke>) -> ast::Mark {
    ast::Mark {
        well_known_name: Some(name.into()),
        online_resource: None,
        format: None,
        fill,
        stroke,
    }
}

#[test]
fn well_known_circle_lowers_to_marker_circle() {
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("circle"))));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.symbol.shape, MarkerShape::Circle);
    assert_eq!(bits.symbol.size.base_px, 6.0);
    assert!(bits.symbol.angle.is_none());
    assert!(w.is_empty());
}

#[test]
fn simple_well_known_names_round_trip() {
    let cases = [
        ("circle", MarkerShape::Circle),
        ("square", MarkerShape::Square),
        ("triangle", MarkerShape::Triangle),
        ("cross", MarkerShape::Cross),
        ("x", MarkerShape::X),
    ];
    for (raw, expected) in cases {
        let mut w = Vec::new();
        let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark(raw))));
        let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
            panic!("expected Marker for {raw}");
        };
        assert_eq!(bits.symbol.shape, expected, "shape mismatch for {raw}");
    }
}

#[test]
fn star_lowers_to_vector_shape_with_ten_points() {
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("star"))));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    let MarkerShape::VectorShape { points, anchor, filled } = bits.symbol.shape else {
        panic!("expected VectorShape");
    };
    assert_eq!(points.len(), 10);
    assert_eq!(anchor, (0.5, 0.5));
    assert!(filled);
}

#[test]
fn arrowhead_is_open_polyline() {
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("arrowhead"))));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    let MarkerShape::VectorShape { filled, .. } = bits.symbol.shape else {
        panic!("expected VectorShape");
    };
    assert!(!filled);
}

#[test]
fn unknown_well_known_name_is_unsupported() {
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("crescent"))));
    match lower_graphic(&g, &mut w) {
        Err(SldError::Unsupported { what }) => {
            assert!(what.contains("crescent"), "unexpected what: {what}");
        }
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

#[test]
fn missing_well_known_name_defaults_to_square() {
    let mut w = Vec::new();
    let m = ast::Mark {
        well_known_name: None,
        online_resource: None,
        format: None,
        fill: None,
        stroke: None,
    };
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(m)));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.symbol.shape, MarkerShape::Square);
}

#[test]
fn shape_uri_horline_lowers_to_hatch_at_zero_degrees() {
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("shape://horline"))));
    let MarkerSpec::Hatch(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Hatch");
    };
    assert!((bits.angle_deg - 0.0).abs() < 1e-6);
    assert_eq!(bits.colour, Colour::rgb(0, 0, 0));
    assert!((bits.line_width - 1.0).abs() < 1e-6);
}

#[test]
fn shape_uri_angles_table() {
    let cases = [
        ("shape://horline", 0.0),
        ("shape://vertline", 90.0),
        ("shape://slash", -45.0),
        ("shape://backslash", 45.0),
        ("shape://times", 45.0),
        ("shape://plus", 0.0),
    ];
    for (raw, expected) in cases {
        let mut w = Vec::new();
        let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark(raw))));
        let MarkerSpec::Hatch(bits) = lower_graphic(&g, &mut w).unwrap() else {
            panic!("expected Hatch for {raw}");
        };
        assert!(
            (bits.angle_deg - expected).abs() < 1e-6,
            "angle mismatch for {raw}: got {} expected {expected}",
            bits.angle_deg
        );
    }
}

#[test]
fn hatch_pulls_colour_and_width_from_mark_stroke() {
    let stroke = ast::Stroke {
        parameters: vec![css("stroke", "#3366cc"), css("stroke-width", "2.5")],
        graphic_fill: None,
        graphic_stroke: None,
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark_with(
        "shape://slash",
        None,
        Some(stroke),
    ))));
    let MarkerSpec::Hatch(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Hatch");
    };
    assert_eq!(bits.colour, Colour::rgb(0x33, 0x66, 0xcc));
    assert!((bits.line_width - 2.5).abs() < 1e-6);
}

#[test]
fn hatch_falls_back_to_fill_colour_when_stroke_absent() {
    let fill = ast::Fill {
        parameters: vec![css("fill", "#ff0000")],
        graphic_fill: None,
        vendor_options: Vec::new(),
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark_with(
        "shape://vertline",
        Some(fill),
        None,
    ))));
    let MarkerSpec::Hatch(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Hatch");
    };
    assert_eq!(bits.colour, Colour::rgb(0xff, 0, 0));
}

#[test]
fn mark_fill_and_stroke_plumb_through_marker_bits() {
    let fill = ast::Fill {
        parameters: vec![css("fill", "#112233")],
        graphic_fill: None,
        vendor_options: Vec::new(),
    };
    let stroke = ast::Stroke {
        parameters: vec![css("stroke", "#445566"), css("stroke-width", "1.5")],
        graphic_fill: None,
        graphic_stroke: None,
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::Mark(Box::new(mark_with(
        "circle",
        Some(fill),
        Some(stroke),
    ))));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.fill, Some(Colour::rgb(0x11, 0x22, 0x33)));
    assert_eq!(bits.stroke, Some(Colour::rgb(0x44, 0x55, 0x66)));
    assert_eq!(bits.stroke_width, Some(1.5));
}

#[test]
fn graphic_size_static_numeric_populates_base_px() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("circle"))));
    g.size = Some("18".into());
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert!((bits.symbol.size.base_px - 18.0).abs() < 1e-6);
    assert!(bits.symbol.size.attribute.is_none());
}

#[test]
fn graphic_size_bracketed_ident_populates_attribute() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("circle"))));
    g.size = Some("[radius]".into());
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.symbol.size.attribute.as_deref(), Some("radius"));
    assert_eq!(bits.symbol.size.base_px, 0.0);
}

#[test]
fn graphic_rotation_static_populates_static_field() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("triangle"))));
    g.rotation = Some("45".into());
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.symbol.angle, Some(NumericField::Static(45.0)));
}

#[test]
fn graphic_rotation_bracketed_populates_attribute() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("triangle"))));
    g.rotation = Some("[heading]".into());
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.symbol.angle, Some(NumericField::Attribute("heading".into())));
}

#[test]
fn graphic_opacity_lifts_to_marker_bits() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("square"))));
    g.opacity = Some("0.5".into());
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    assert_eq!(bits.opacity, Some(0.5));
}

#[test]
fn invalid_size_is_malformed() {
    let mut w = Vec::new();
    let mut g = graphic_with(ast::GraphicSource::Mark(Box::new(mark("circle"))));
    g.size = Some("not-a-number".into());
    match lower_graphic(&g, &mut w) {
        Err(SldError::Malformed(msg)) => assert!(msg.contains("Size")),
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn missing_graphic_source_is_malformed() {
    let g = ast::Graphic {
        sources: vec![],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    };
    let mut w = Vec::new();
    match lower_graphic(&g, &mut w) {
        Err(SldError::Malformed(_)) => {}
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn external_graphic_font_glyph_uri_lowers_to_glyph_marker() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some("ttf://Sans#65".into()),
            type_: None,
        }),
        inline_content: None,
        format: Some("image/svg+xml".into()),
        color_replacement: vec![],
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    let MarkerShape::Glyph { font_family, ch } = bits.symbol.shape else {
        panic!("expected Glyph");
    };
    assert_eq!(font_family, "Sans");
    assert_eq!(ch, "A");
    assert!(w.iter().any(|w| w.kind == "external-graphic-glyph"));
}

#[test]
fn external_graphic_font_uri_decodes_u_plus_hex() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some("font://NotoSans#U+2603".into()),
            type_: None,
        }),
        inline_content: None,
        format: None,
        color_replacement: vec![],
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    let MarkerSpec::Marker(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Marker");
    };
    let MarkerShape::Glyph { font_family, ch } = bits.symbol.shape else {
        panic!("expected Glyph");
    };
    assert_eq!(font_family, "NotoSans");
    assert_eq!(ch, "\u{2603}");
}

#[test]
fn external_graphic_http_uri_reserves_image_name() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some("https://example.org/icons/star.png".into()),
            type_: None,
        }),
        inline_content: None,
        format: Some("image/png".into()),
        color_replacement: vec![],
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    let MarkerSpec::Image(bits) = lower_graphic(&g, &mut w).unwrap() else {
        panic!("expected Image");
    };
    assert_eq!(bits.name, "star");
    assert!(w.iter().any(|w| w.kind == "external-graphic-image"));
}

#[test]
fn external_graphic_without_href_is_malformed() {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: None,
            type_: None,
        }),
        inline_content: None,
        format: None,
        color_replacement: vec![],
    };
    let mut w = Vec::new();
    let g = graphic_with(ast::GraphicSource::ExternalGraphic(Box::new(eg)));
    match lower_graphic(&g, &mut w) {
        Err(SldError::Malformed(_)) => {}
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn image_name_strips_extension_and_query() {
    assert_eq!(image_name_for_href("file:///path/icon.svg"), "icon");
    assert_eq!(image_name_for_href("https://x.y/foo.png?v=2"), "foo");
    assert_eq!(image_name_for_href("https://x.y/bar.png#frag"), "bar");
    assert_eq!(image_name_for_href("https://x.y/a%20b.png"), "a_20b");
    assert_eq!(image_name_for_href(""), "external");
}

#[test]
fn bracketed_ident_rejects_invalid_chars() {
    assert_eq!(bracketed_ident("[foo]"), Some("foo"));
    assert_eq!(bracketed_ident("[_x9]"), Some("_x9"));
    assert_eq!(bracketed_ident("[1foo]"), None);
    assert_eq!(bracketed_ident("[foo bar]"), None);
    assert_eq!(bracketed_ident("foo"), None);
}
