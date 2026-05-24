#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::ast::{self, ParameterValueSegment, ParameterValueType};
use mars_style::{Colour, FillPaint, FillSpec};

fn css(name: &str, body: &str) -> ParameterValueType {
    ParameterValueType {
        name: name.into(),
        value: vec![ParameterValueSegment::Text(body.into())],
    }
}

fn fill_with(params: Vec<ParameterValueType>) -> ast::Fill {
    ast::Fill {
        parameters: params,
        graphic_fill: None,
        vendor_options: Vec::new(),
    }
}

fn fill_with_vendor(params: Vec<ParameterValueType>, vendor_options: Vec<ast::VendorOption>) -> ast::Fill {
    ast::Fill {
        parameters: params,
        graphic_fill: None,
        vendor_options,
    }
}

fn stroke_with(params: Vec<ParameterValueType>) -> ast::Stroke {
    ast::Stroke {
        parameters: params,
        graphic_fill: None,
        graphic_stroke: None,
    }
}

fn polygon(fill: Option<ast::Fill>, stroke: Option<ast::Stroke>) -> ast::PolygonSymbolizer {
    ast::PolygonSymbolizer {
        geometry: None,
        fill,
        stroke,
        displacement: None,
        perpendicular_offset: None,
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

fn graphic_with_mark(name: &str, fill: Option<ast::Fill>, stroke: Option<ast::Stroke>) -> ast::Graphic {
    ast::Graphic {
        sources: vec![ast::GraphicSource::Mark(Box::new(mark(name, fill, stroke)))],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    }
}

fn graphic_with_external_href(href: &str) -> ast::Graphic {
    let eg = ast::ExternalGraphic {
        online_resource: Some(ast::OnlineResource {
            href: Some(href.into()),
            type_: None,
        }),
        inline_content: None,
        format: None,
        color_replacement: vec![],
    };
    ast::Graphic {
        sources: vec![ast::GraphicSource::ExternalGraphic(Box::new(eg))],
        opacity: None,
        size: None,
        rotation: None,
        anchor_point: None,
        displacement: None,
        gap: None,
        initial_gap: None,
    }
}

#[test]
fn empty_polygon_yields_default_style_and_polygon_hint() {
    let mut w = Vec::new();
    let (style, hint) = lower_polygon(&polygon(None, None), &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Polygon);
    assert!(style.fill.is_none());
    assert!(style.stroke.is_none());
    assert!(w.is_empty());
}

#[test]
fn solid_fill_only_populates_fill_paint() {
    let fill = fill_with(vec![css("fill", "#112233")]);
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    assert_eq!(
        style.fill,
        Some(FillSpec::Literal(FillPaint::Solid(Colour::rgb(0x11, 0x22, 0x33))))
    );
    assert!(style.opacity.is_none());
    assert!(w.is_empty());
}

#[test]
fn solid_fill_with_opacity_bakes_alpha_into_colour_and_keeps_opacity() {
    let fill = fill_with(vec![css("fill", "#ff0000"), css("fill-opacity", "0.5")]);
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    let Some(FillSpec::Literal(FillPaint::Solid(c))) = style.fill else {
        panic!("expected Solid fill, got {:?}", style.fill);
    };
    let diff = (i32::from(c.a) - 0x80).abs();
    assert!(diff <= 1, "alpha {:#x} not within 1 of 0x80", c.a);
    assert_eq!(style.opacity, Some(0.5));
}

#[test]
fn stroke_only_populates_stroke_fields() {
    let stroke = stroke_with(vec![
        css("stroke", "#445566"),
        css("stroke-width", "2"),
        css("stroke-linecap", "round"),
    ]);
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(None, Some(stroke)), &mut w).unwrap();
    assert_eq!(style.stroke, Some(Colour::rgb(0x44, 0x55, 0x66)));
    let sw = style.stroke_width.unwrap();
    assert!((sw.base_px - 2.0).abs() < 1e-6);
    assert!(matches!(style.stroke_linecap, Some(mars_style::LineCap::Round)));
}

#[test]
fn graphic_fill_with_shape_uri_produces_hatch() {
    let mark_stroke = stroke_with(vec![css("stroke", "#000000"), css("stroke-width", "1.5")]);
    let g = graphic_with_mark("shape://slash", None, Some(mark_stroke));
    let mut f = fill_with(vec![]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: Some(g) });

    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(f), None), &mut w).unwrap();

    let Some(FillSpec::Literal(FillPaint::Hatch {
        spacing,
        angle_deg,
        line_width,
        colour,
    })) = style.fill
    else {
        panic!("expected Hatch fill, got {:?}", style.fill);
    };
    assert!((angle_deg - -45.0).abs() < 1e-6);
    assert!((line_width - 1.5).abs() < 1e-6);
    assert!(spacing >= 1.0);
    assert_eq!(colour, Colour::rgb(0, 0, 0));
}

#[test]
fn graphic_fill_with_http_external_produces_image() {
    let g = graphic_with_external_href("https://example.org/textures/grass.png");
    let mut f = fill_with(vec![]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: Some(g) });

    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(f), None), &mut w).unwrap();

    let Some(FillSpec::Literal(FillPaint::Image { name })) = style.fill else {
        panic!("expected Image fill, got {:?}", style.fill);
    };
    assert_eq!(name, "grass");
    // marker_shape always warns on http externals; tolerate it here.
    assert!(w.iter().any(|w| w.kind == "external-graphic-image"));
}

#[test]
fn generic_mark_graphic_fill_degrades_to_solid_with_warning() {
    let mark_fill = fill_with(vec![css("fill", "#abcdef")]);
    let g = graphic_with_mark("circle", Some(mark_fill), None);
    let mut f = fill_with(vec![]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: Some(g) });

    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(f), None), &mut w).unwrap();

    let Some(FillSpec::Literal(FillPaint::Solid(c))) = style.fill else {
        panic!("expected Solid fill after degradation, got {:?}", style.fill);
    };
    assert_eq!(c, Colour::rgb(0xab, 0xcd, 0xef));
    assert!(w.iter().any(|w| w.kind == "graphic-fill-degraded"));
}

#[test]
fn generic_mark_graphic_fill_without_inner_fill_only_warns() {
    // mark has no inner Fill - the degraded path can't synthesise a colour,
    // so style.fill stays None and the warning is the only signal.
    let g = graphic_with_mark("circle", None, None);
    let mut f = fill_with(vec![]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: Some(g) });

    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(f), None), &mut w).unwrap();

    assert!(style.fill.is_none());
    assert!(w.iter().any(|w| w.kind == "graphic-fill-degraded"));
}

#[test]
fn graphic_fill_shadows_css_fill_with_warning() {
    let g = graphic_with_external_href("https://example.org/textures/sand.png");
    let mut f = fill_with(vec![css("fill", "#ff0000")]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: Some(g) });

    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(f), None), &mut w).unwrap();

    // graphic fill wins, css fill is shadowed
    assert!(matches!(style.fill, Some(FillSpec::Literal(FillPaint::Image { .. }))));
    assert!(w.iter().any(|w| w.kind == "fill-css-shadowed-by-graphic"));
}

#[test]
fn perpendicular_offset_lifts_onto_stroke_offset_px() {
    let mut p = polygon(None, None);
    p.perpendicular_offset = Some("3.5".into());
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&p, &mut w).unwrap();
    assert_eq!(style.stroke_offset_px, Some(3.5));
}

#[test]
fn perpendicular_offset_non_numeric_warns_and_drops() {
    let mut p = polygon(None, None);
    p.perpendicular_offset = Some("auto".into());
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&p, &mut w).unwrap();
    assert!(style.stroke_offset_px.is_none());
    assert!(w.iter().any(|w| w.kind == "perpendicular-offset-non-numeric"));
}

#[test]
fn geometry_element_warns() {
    let mut p = polygon(None, None);
    p.geometry = Some(ast::Geometry {
        property_name: Some("geom_4326".into()),
    });
    let mut w = Vec::new();
    let _ = lower_polygon(&p, &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "geometry-dropped"));
}

#[test]
fn displacement_element_warns() {
    let mut p = polygon(None, None);
    p.displacement = Some(ast::Displacement {
        x: Some("1".into()),
        y: Some("2".into()),
    });
    let mut w = Vec::new();
    let _ = lower_polygon(&p, &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "displacement-dropped"));
}

#[test]
fn stroke_with_graphic_stroke_warns_drop() {
    let mut s = stroke_with(vec![css("stroke", "#000000")]);
    s.graphic_stroke = Some(ast::GraphicStroke {
        graphic: Some(graphic_with_mark("circle", None, None)),
        initial_gap: None,
        gap: None,
    });
    let mut w = Vec::new();
    let _ = lower_polygon(&polygon(None, Some(s)), &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "graphic-stroke-on-polygon-dropped"));
}

#[test]
fn unknown_fill_param_warns() {
    let fill = fill_with(vec![css("fill-rule", "nonzero")]);
    let mut w = Vec::new();
    let _ = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    assert!(w.iter().any(|w| w.kind == "fill-param-unknown"));
}

#[test]
fn invalid_fill_opacity_is_malformed() {
    let fill = fill_with(vec![css("fill", "#000000"), css("fill-opacity", "abc")]);
    let mut w = Vec::new();
    match lower_polygon(&polygon(Some(fill), None), &mut w) {
        Err(SldError::Malformed(msg)) => assert!(msg.contains("fill-opacity")),
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn graphic_fill_missing_graphic_is_malformed() {
    let mut f = fill_with(vec![]);
    f.graphic_fill = Some(ast::GraphicFill { graphic: None });
    let mut w = Vec::new();
    match lower_polygon(&polygon(Some(f), None), &mut w) {
        Err(SldError::Malformed(msg)) => assert!(msg.contains("GraphicFill")),
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn full_polygon_with_solid_fill_and_stroke_produces_complete_style() {
    let fill = fill_with(vec![css("fill", "#aabbcc"), css("fill-opacity", "0.8")]);
    let stroke = stroke_with(vec![css("stroke", "#000000"), css("stroke-width", "1")]);
    let mut w = Vec::new();
    let (style, hint) = lower_polygon(&polygon(Some(fill), Some(stroke)), &mut w).unwrap();
    assert_eq!(hint, GeomKindHint::Polygon);
    assert!(matches!(style.fill, Some(FillSpec::Literal(FillPaint::Solid(_)))));
    assert_eq!(style.stroke, Some(Colour::rgb(0, 0, 0)));
    assert!(style.stroke_width.is_some());
    assert_eq!(style.opacity, Some(0.8));
    assert!(w.is_empty());
}

// --- gradient vendor-option lowering ---

fn vendor(name: &str, body: &str) -> ast::VendorOption {
    ast::VendorOption {
        name: name.into(),
        value: body.into(),
    }
}

#[test]
fn linear_gradient_vendor_option_lowers_to_linear_gradient() {
    let fill = fill_with_vendor(
        vec![],
        vec![vendor(
            "gradient",
            "linear; start=0,0; end=1,0; stops=0:#ff0000,1:#0000ff",
        )],
    );
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    let Some(FillSpec::Literal(FillPaint::LinearGradient { stops, start, end })) = style.fill else {
        panic!("expected LinearGradient, got {:?}", style.fill);
    };
    assert_eq!(start, [0.0, 0.0]);
    assert_eq!(end, [1.0, 0.0]);
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0].offset, 0.0);
    assert_eq!(stops[0].colour, Colour::rgb(0xff, 0, 0));
    assert_eq!(stops[1].offset, 1.0);
    assert_eq!(stops[1].colour, Colour::rgb(0, 0, 0xff));
    assert!(w.is_empty(), "unexpected warnings: {w:?}");
}

#[test]
fn radial_gradient_vendor_option_lowers_to_radial_gradient() {
    let fill = fill_with_vendor(
        vec![],
        vec![vendor(
            "gradient",
            "radial; center=0.5,0.5; radius=0.5; stops=0:#ffffff,0.5:#808080,1:#000000",
        )],
    );
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    let Some(FillSpec::Literal(FillPaint::RadialGradient { stops, center, radius })) = style.fill else {
        panic!("expected RadialGradient");
    };
    assert_eq!(center, [0.5, 0.5]);
    assert_eq!(radius, 0.5);
    assert_eq!(stops.len(), 3);
    assert!(w.is_empty());
}

#[test]
fn gradient_vendor_option_shadows_solid_css_with_warning() {
    let fill = fill_with_vendor(
        vec![css("fill", "#abcdef"), css("fill-opacity", "0.7")],
        vec![vendor(
            "gradient",
            "linear; start=0,0; end=1,1; stops=0:#000000,1:#ffffff",
        )],
    );
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    assert!(matches!(
        style.fill,
        Some(FillSpec::Literal(FillPaint::LinearGradient { .. }))
    ));
    // fill-opacity flows onto Style.opacity even when colour is shadowed.
    assert_eq!(style.opacity, Some(0.7));
    assert!(w.iter().any(|x| x.kind == "fill-css-shadowed-by-gradient"));
}

#[test]
fn linear_gradient_missing_endpoint_is_malformed() {
    let fill = fill_with_vendor(
        vec![],
        vec![vendor("gradient", "linear; start=0,0; stops=0:#000,1:#fff")],
    );
    let mut w = Vec::new();
    match lower_polygon(&polygon(Some(fill), None), &mut w) {
        Err(SldError::Malformed(msg)) => assert!(msg.contains("missing `end`"), "msg={msg}"),
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[test]
fn radial_gradient_missing_radius_is_malformed() {
    let fill = fill_with_vendor(
        vec![],
        vec![vendor("gradient", "radial; center=0.5,0.5; stops=0:#000,1:#fff")],
    );
    let mut w = Vec::new();
    assert!(matches!(
        lower_polygon(&polygon(Some(fill), None), &mut w),
        Err(SldError::Malformed(_))
    ));
}

#[test]
fn gradient_kind_unknown_is_malformed() {
    let fill = fill_with_vendor(vec![], vec![vendor("gradient", "conic; stops=0:#000,1:#fff")]);
    let mut w = Vec::new();
    assert!(matches!(
        lower_polygon(&polygon(Some(fill), None), &mut w),
        Err(SldError::Malformed(_))
    ));
}

#[test]
fn gradient_with_single_stop_is_malformed() {
    let fill = fill_with_vendor(
        vec![],
        vec![vendor("gradient", "linear; start=0,0; end=1,0; stops=0:#000")],
    );
    let mut w = Vec::new();
    assert!(matches!(
        lower_polygon(&polygon(Some(fill), None), &mut w),
        Err(SldError::Malformed(_))
    ));
}

#[test]
fn unknown_vendor_option_on_fill_is_warned() {
    let fill = fill_with_vendor(vec![css("fill", "#ff0000")], vec![vendor("shadow", "5px")]);
    let mut w = Vec::new();
    let (style, _) = lower_polygon(&polygon(Some(fill), None), &mut w).unwrap();
    assert!(matches!(style.fill, Some(FillSpec::Literal(FillPaint::Solid(_)))));
    assert!(w.iter().any(|x| x.kind == "fill-vendor-option-unknown"));
}
