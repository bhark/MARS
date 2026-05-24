#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::ast;

fn css(name: &str, value: &str) -> ast::ParameterValueType {
    ast::ParameterValueType {
        name: name.into(),
        value: vec![ast::ParameterValueSegment::Text(value.into())],
    }
}

fn label_text_only(s: &str) -> Option<ast::Label> {
    Some(ast::Label {
        segments: vec![ast::LabelSegment::Text(s.into())],
    })
}

#[test]
fn minimal_text_no_label_no_style_returns_none() {
    let sym = ast::TextSymbolizer::default();
    let mut w = Vec::new();
    let (style, text, placement, hint) = lower_text(&sym, &mut w).unwrap();
    assert!(style.is_none());
    assert!(text.is_none());
    assert!(placement.is_none());
    assert_eq!(hint, GeomKindHint::Unknown);
    assert!(w.is_empty());
}

#[test]
fn label_text_literal_only() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("hello"),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, text, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(text.as_deref(), Some("hello"));
}

#[test]
fn label_mixed_property_name() {
    let sym = ast::TextSymbolizer {
        label: Some(ast::Label {
            segments: vec![
                ast::LabelSegment::Text("Pop: ".into()),
                ast::LabelSegment::PropertyName("population".into()),
                ast::LabelSegment::Text(" people".into()),
            ],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, text, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(text.as_deref(), Some("Pop: [population] people"));
}

#[test]
fn label_property_name_strips_namespace_and_path() {
    let sym = ast::TextSymbolizer {
        label: Some(ast::Label {
            segments: vec![
                ast::LabelSegment::PropertyName("ns:population".into()),
                ast::LabelSegment::Text(" / ".into()),
                ast::LabelSegment::PropertyName("parent.child".into()),
            ],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, text, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(text.as_deref(), Some("[population] / [child]"));
    assert!(w.is_empty());
}

#[test]
fn label_function_warns_drops_segment() {
    let sym = ast::TextSymbolizer {
        label: Some(ast::Label {
            segments: vec![ast::LabelSegment::Text("n=".into()), ast::LabelSegment::Other],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, text, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(text.as_deref(), Some("n="));
    assert!(w.iter().any(|x| x.kind == "label-function-dropped"));
}

#[test]
fn font_family_list_truncated_warn() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        font: Some(ast::Font {
            parameters: vec![css("font-family", "Helvetica, Arial, sans-serif")],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (style, _, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(style.unwrap().font_family, "Helvetica");
    assert!(w.iter().any(|x| x.kind == "font-family-list-truncated"));
}

#[test]
fn font_style_weight_dropped_warn() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        font: Some(ast::Font {
            parameters: vec![css("font-style", "italic"), css("font-weight", "bold")],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let _ = lower_text(&sym, &mut w).unwrap();
    assert!(w.iter().any(|x| x.kind == "font-style-dropped"));
    assert!(w.iter().any(|x| x.kind == "font-weight-dropped"));
}

#[test]
fn font_size_literal_and_attr() {
    let sym_lit = ast::TextSymbolizer {
        label: label_text_only("x"),
        font: Some(ast::Font {
            parameters: vec![css("font-size", "14")],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym_lit, &mut w).unwrap();
    assert_eq!(s.unwrap().font_size, ScaledSize::from_px(14.0));

    let sym_attr = ast::TextSymbolizer {
        label: label_text_only("x"),
        font: Some(ast::Font {
            parameters: vec![css("font-size", "[size_col]")],
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w2 = Vec::new();
    let (s2, _, _, _) = lower_text(&sym_attr, &mut w2).unwrap();
    assert_eq!(s2.unwrap().font_size.attribute.as_deref(), Some("size_col"));
}

#[test]
fn halo_radius_and_fill() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        halo: Some(ast::Halo {
            radius: Some("2.5".into()),
            fill: Some(ast::Fill {
                parameters: vec![css("fill", "#ffffff"), css("fill-opacity", "0.8")],
                graphic_fill: None,
                vendor_options: Vec::new(),
            }),
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym, &mut w).unwrap();
    let halo = s.unwrap().halo.unwrap();
    assert_eq!(halo.width, 2.5);
    assert_eq!(halo.colour.r, 0xff);
    assert_eq!(halo.colour.a, (0xff_u8 as f32 * 0.8).round() as u8);
}

#[test]
fn anchor_point_maps_to_position() {
    fn pos_for(x: &str, y: &str) -> AnchorPosition {
        let sym = ast::TextSymbolizer {
            label: label_text_only("x"),
            label_placement: Some(ast::LabelPlacement {
                point_placement: Some(ast::PointPlacement {
                    anchor_point: Some(ast::AnchorPoint {
                        x: Some(x.into()),
                        y: Some(y.into()),
                    }),
                    displacement: None,
                    rotation: None,
                }),
                line_placement: None,
            }),
            ..ast::TextSymbolizer::default()
        };
        let mut w = Vec::new();
        lower_text(&sym, &mut w).unwrap().0.unwrap().position
    }
    assert_eq!(pos_for("0.5", "0.5"), AnchorPosition::Cc);
    assert_eq!(pos_for("0.0", "1.0"), AnchorPosition::Ul);
    assert_eq!(pos_for("1.0", "1.0"), AnchorPosition::Ur);
    assert_eq!(pos_for("1.0", "0.0"), AnchorPosition::Lr);
    assert_eq!(pos_for("0.0", "0.0"), AnchorPosition::Ll);
    assert_eq!(pos_for("0.5", "1.0"), AnchorPosition::Uc);
    assert_eq!(pos_for("0.5", "0.0"), AnchorPosition::Lc);
    assert_eq!(pos_for("0.0", "0.5"), AnchorPosition::Cl);
    assert_eq!(pos_for("1.0", "0.5"), AnchorPosition::Cr);
}

#[test]
fn displacement_to_offset_px() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: Some(ast::PointPlacement {
                anchor_point: None,
                displacement: Some(ast::Displacement {
                    x: Some("3.0".into()),
                    y: Some("-5.0".into()),
                }),
                rotation: None,
            }),
            line_placement: None,
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(s.unwrap().offset_px, (3.0, -5.0));
}

#[test]
fn rotation_literal_and_attribute() {
    let lit = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: Some(ast::PointPlacement {
                anchor_point: None,
                displacement: None,
                rotation: Some("45".into()),
            }),
            line_placement: None,
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&lit, &mut w).unwrap();
    assert_eq!(s.unwrap().angle, Some(NumericField::Static(45.0)));

    let attr = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: Some(ast::PointPlacement {
                anchor_point: None,
                displacement: None,
                rotation: Some("[bearing]".into()),
            }),
            line_placement: None,
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w2 = Vec::new();
    let (s2, _, _, _) = lower_text(&attr, &mut w2).unwrap();
    assert_eq!(s2.unwrap().angle, Some(NumericField::Attribute("bearing".into())));
}

#[test]
fn line_placement_produces_placement_line() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: None,
            line_placement: Some(ast::LinePlacement {
                gap: Some("100".into()),
                ..ast::LinePlacement::default()
            }),
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, _, placement, _) = lower_text(&sym, &mut w).unwrap();
    match placement {
        Some(Placement::Line {
            repeat_m,
            max_angle_delta_deg,
            angle_mode,
        }) => {
            assert_eq!(repeat_m, 100.0);
            assert_eq!(max_angle_delta_deg, 25.0);
            assert_eq!(angle_mode, LineAngleMode::Follow);
        }
        _ => panic!("expected Placement::Line"),
    }
    assert!(w.iter().any(|x| x.kind == "line-gap-units-assumed-metres"));
}

#[test]
fn line_placement_default_gap() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: None,
            line_placement: Some(ast::LinePlacement::default()),
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, _, placement, _) = lower_text(&sym, &mut w).unwrap();
    match placement {
        Some(Placement::Line { repeat_m, .. }) => assert_eq!(repeat_m, 250.0),
        _ => panic!("expected Placement::Line with default repeat_m"),
    }
}

#[test]
fn line_placement_not_repeated_falls_back_to_point() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        label_placement: Some(ast::LabelPlacement {
            point_placement: None,
            line_placement: Some(ast::LinePlacement {
                is_repeated: Some("false".into()),
                ..ast::LinePlacement::default()
            }),
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (_, _, placement, _) = lower_text(&sym, &mut w).unwrap();
    assert!(matches!(placement, Some(Placement::Point)));
}

#[test]
fn priority_literal() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        priority: Some("12".into()),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(s.unwrap().priority, 12);
}

#[test]
fn priority_attribute_warns_drops() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        priority: Some("[importance]".into()),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym, &mut w).unwrap();
    assert_eq!(s.unwrap().priority, 0);
    assert!(w.iter().any(|x| x.kind == "priority-attribute-dropped"));
}

#[test]
fn vendor_option_warns() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        vendor_options: vec![ast::VendorOption {
            name: "spaceAround".into(),
            value: "5".into(),
        }],
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let _ = lower_text(&sym, &mut w).unwrap();
    assert!(w.iter().any(|x| x.kind == "vendor-option-dropped"));
}

#[test]
fn fill_solid_with_opacity() {
    let sym = ast::TextSymbolizer {
        label: label_text_only("x"),
        fill: Some(ast::Fill {
            parameters: vec![css("fill", "#112233"), css("fill-opacity", "0.5")],
            graphic_fill: None,
            vendor_options: Vec::new(),
        }),
        ..ast::TextSymbolizer::default()
    };
    let mut w = Vec::new();
    let (s, _, _, _) = lower_text(&sym, &mut w).unwrap();
    let style = s.unwrap();
    assert_eq!(style.fill.r, 0x11);
    assert_eq!(style.fill.a, (0xff_u8 as f32 * 0.5).round() as u8);
}
