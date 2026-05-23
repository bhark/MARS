#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_expr::{parse, parse_template};

fn feature(user_id: u64, geom: GeomKind, bbox: [f32; 4]) -> FeatureGeom {
    FeatureGeom { user_id, bbox, geom }
}

#[test]
fn first_match_wins() {
    let when0 = parse("kind = 'major'").unwrap();
    let when1 = parse("kind = 'minor'").unwrap();
    let clauses = vec![
        ClassPredicate::When(when0),
        ClassPredicate::When(when1),
        ClassPredicate::Always,
    ];

    let row = vec![("kind".to_string(), AttrValue::String("minor".into()))];
    let attrs = RowAttrs::new(&row);
    assert_eq!(assign_class(&clauses, &attrs), Some(1));

    let row = vec![("kind".to_string(), AttrValue::String("path".into()))];
    let attrs = RowAttrs::new(&row);
    // catch-all wins
    assert_eq!(assign_class(&clauses, &attrs), Some(2));
}

#[test]
fn assign_class_returns_none_when_no_match_and_no_catch_all() {
    let when0 = parse("kind = 'major'").unwrap();
    let clauses = vec![ClassPredicate::When(when0)];
    let row = vec![("kind".to_string(), AttrValue::String("minor".into()))];
    let attrs = RowAttrs::new(&row);
    assert_eq!(assign_class(&clauses, &attrs), None);
}

#[test]
fn else_fires_when_no_prior_class_matched() {
    let when0 = parse("kind = 'major'").unwrap();
    let clauses = vec![ClassPredicate::When(when0), ClassPredicate::Else];
    let row = vec![("kind".to_string(), AttrValue::String("minor".into()))];
    let attrs = RowAttrs::new(&row);
    assert_eq!(assign_class(&clauses, &attrs), Some(1));
}

#[test]
fn else_does_not_fire_when_prior_class_matched() {
    let when0 = parse("kind = 'major'").unwrap();
    let clauses = vec![ClassPredicate::When(when0), ClassPredicate::Else];
    let row = vec![("kind".to_string(), AttrValue::String("major".into()))];
    let attrs = RowAttrs::new(&row);
    // first-match-wins: the typed when matches before else is considered
    assert_eq!(assign_class(&clauses, &attrs), Some(0));
}

#[test]
fn only_first_else_in_source_order_fires() {
    let when0 = parse("kind = 'major'").unwrap();
    let clauses = vec![
        ClassPredicate::When(when0),
        ClassPredicate::Else,
        ClassPredicate::Else,
    ];
    let row = vec![("kind".to_string(), AttrValue::String("minor".into()))];
    let attrs = RowAttrs::new(&row);
    assert_eq!(assign_class(&clauses, &attrs), Some(1));
}

#[test]
fn class_predicate_from_plan_prefers_else_over_when() {
    let expr = parse("a = 1").unwrap();
    assert_eq!(class_predicate_from_plan(&None, true), ClassPredicate::Else);
    assert_eq!(
        class_predicate_from_plan(&Some(expr.clone()), true),
        ClassPredicate::Else
    );
    assert_eq!(
        class_predicate_from_plan(&Some(expr.clone()), false),
        ClassPredicate::When(expr)
    );
    assert_eq!(class_predicate_from_plan(&None, false), ClassPredicate::Always);
}

#[test]
fn label_kept_for_pruned_geom_under_independent() {
    let f = feature(7, GeomKind::Point((1.0, 2.0)), [1.0, 2.0, 1.0, 2.0]);
    let row = vec![("name".into(), AttrValue::String("A".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 100,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, None, &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    assert_eq!(cand.feature_idx, None);
    assert_eq!(cand.text, "A");
}

#[test]
fn label_dropped_for_pruned_geom_under_follow_geometry() {
    let f = feature(7, GeomKind::Point((1.0, 2.0)), [1.0, 2.0, 1.0, 2.0]);
    let row = vec![("name".into(), AttrValue::String("A".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 100,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, None, &attrs, &spec, LabelSurvival::FollowGeometry, 0);
    assert!(cand.is_none());
}

#[test]
fn label_dropped_below_min_priority() {
    let f = feature(7, GeomKind::Point((1.0, 2.0)), [1.0, 2.0, 1.0, 2.0]);
    let row = vec![("name".into(), AttrValue::String("A".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 5,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    assert!(emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 10).is_none());
}

#[test]
fn polygon_anchor_uses_bbox_centroid() {
    let f = feature(
        42,
        GeomKind::Polygon(vec![vec![
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
        ]]),
        [0.0, 0.0, 10.0, 10.0],
    );
    let row = vec![("name".into(), AttrValue::String("Sq".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}").unwrap();
    let placement = Placement::Polygon {
        strategy: PolygonStrategy::Centroid,
    };
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    match cand.shape {
        LabelShape::PolygonAnchor { x, y } => {
            assert!((x - 5.0).abs() < f32::EPSILON);
            assert!((y - 5.0).abs() < f32::EPSILON);
        }
        _ => panic!("expected polygon anchor"),
    }
}

#[test]
fn line_with_line_placement_emits_polyline() {
    let coords = vec![(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)];
    let f = feature(1, GeomKind::LineString(coords.clone()), [0.0, 0.0, 2.0, 0.0]);
    let row = vec![("name".into(), AttrValue::String("L".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}").unwrap();
    let placement = Placement::Line {
        repeat_m: 250.0,
        max_angle_delta_deg: 25.0,
        angle_mode: mars_style::LineAngleMode::Auto,
    };
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    match cand.shape {
        LabelShape::Polyline(pts) => assert_eq!(pts.len(), 3),
        _ => panic!("expected polyline"),
    }
}

#[test]
fn multi_component_template_substitutes_each_field() {
    let f = feature(1, GeomKind::Point((0.0, 0.0)), [0.0, 0.0, 0.0, 0.0]);
    let row = vec![
        ("name".into(), AttrValue::String("Vaduz".into())),
        ("population".into(), AttrValue::Int(5400)),
    ];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name} ({population})").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    assert_eq!(cand.text, "Vaduz (5400)");
}

#[test]
fn multi_component_template_renders_missing_idents_as_empty() {
    let f = feature(1, GeomKind::Point((0.0, 0.0)), [0.0, 0.0, 0.0, 0.0]);
    let row = vec![("name".into(), AttrValue::String("Schaan".into()))];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name} ({population})").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    assert_eq!(cand.text, "Schaan ()");
}

#[test]
fn template_with_all_idents_blank_drops_candidate() {
    let f = feature(1, GeomKind::Point((0.0, 0.0)), [0.0, 0.0, 0.0, 0.0]);
    let row = vec![("name".into(), AttrValue::Null)];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("  {name}  ").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0);
    assert!(cand.is_none());
}

#[test]
fn template_preserves_explicit_newline() {
    let f = feature(1, GeomKind::Point((0.0, 0.0)), [0.0, 0.0, 0.0, 0.0]);
    let row = vec![
        ("name".into(), AttrValue::String("Vaduz".into())),
        ("population".into(), AttrValue::Int(5400)),
    ];
    let attrs = RowAttrs::new(&row);
    let template = parse_template("{name}\n{population}").unwrap();
    let placement = Placement::Point;
    let spec = LabelSpec {
        priority: 0,
        text: &template,
        placement: &placement,
        style_ref_idx: 0,
    };
    let cand = emit_label_candidate(&f, Some(0), &attrs, &spec, LabelSurvival::Independent, 0).unwrap();
    assert_eq!(cand.text, "Vaduz\n5400");
}
