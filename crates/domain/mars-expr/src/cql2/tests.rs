#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::cql2::{parse_cql2_json, parse_cql2_text};
use crate::{
    CmpOp, Expr, ExprError, GeomArg, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp, SpatialOp, TemporalLit,
    TemporalOp, TemporalRef,
};

fn parse(input: &str) -> Expr {
    parse_cql2_text(input).unwrap_or_else(|e| panic!("parse_cql2_text failed on `{input}`: {e}"))
}

fn parse_json(input: &str) -> Expr {
    parse_cql2_json(input).unwrap_or_else(|e| panic!("parse_cql2_json failed on `{input}`: {e}"))
}

#[test]
fn spatial_intersects_with_bbox() {
    let e = parse("S_INTERSECTS(geom, BBOX(1,2,3,4))");
    match e {
        Expr::SpatialPred {
            op: SpatialOp::Intersects,
            lhs: GeometryRef::AttrGeom,
            rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, crs }),
            ..
        } => {
            assert_eq!(coords, [1.0, 2.0, 3.0, 4.0]);
            assert!(crs.is_empty());
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn each_spatial_op_parses() {
    let cases = [
        ("S_INTERSECTS", SpatialOp::Intersects),
        ("S_WITHIN", SpatialOp::Within),
        ("S_CONTAINS", SpatialOp::Contains),
        ("S_DISJOINT", SpatialOp::Disjoint),
        ("S_TOUCHES", SpatialOp::Touches),
        ("S_CROSSES", SpatialOp::Crosses),
        ("S_OVERLAPS", SpatialOp::Overlaps),
        ("S_EQUALS", SpatialOp::Equals),
    ];
    for (kw, op) in cases {
        let e = parse(&format!("{kw}(geom, BBOX(0,0,1,1))"));
        match e {
            Expr::SpatialPred { op: parsed, .. } => assert_eq!(parsed, op, "{kw}"),
            other => panic!("expected SpatialPred for {kw}, got {other:?}"),
        }
    }
}

#[test]
fn bbox_with_crs_suffix() {
    let e = parse("S_INTERSECTS(geom, BBOX(10, 55, 11, 56, 'EPSG:4326'))");
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, crs }),
            ..
        } => {
            assert_eq!(coords, [10.0, 55.0, 11.0, 56.0]);
            assert_eq!(crs, "EPSG:4326");
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn wkt_point_literal() {
    let e = parse("S_INTERSECTS(geom, POINT(10.5 55.2))");
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Wkt(s)),
            ..
        } => {
            // accept either spaced/unspaced as long as numbers and parens survive.
            assert!(s.starts_with("POINT"), "missing POINT prefix: {s}");
            assert!(s.contains("10.5") && s.contains("55.2"), "missing coords: {s}");
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn wkt_polygon_literal_nested_parens() {
    let e = parse("S_INTERSECTS(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))");
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Wkt(s)),
            ..
        } => {
            assert!(s.starts_with("POLYGON"), "wkt: {s}");
            assert!(s.contains("((") && s.contains("))"));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn temporal_each_op_parses() {
    let cases = [
        ("T_EQUALS", TemporalOp::TEquals),
        ("T_BEFORE", TemporalOp::TBefore),
        ("T_AFTER", TemporalOp::TAfter),
        ("T_DURING", TemporalOp::TDuring),
        ("T_OVERLAPS", TemporalOp::TOverlaps),
    ];
    for (kw, op) in cases {
        let e = parse(&format!("{kw}(observed, TIMESTAMP('2025-01-02T03:04:05Z'))"));
        match e {
            Expr::TemporalPred {
                op: parsed,
                lhs: TemporalRef::AttrTime(name),
                rhs: TemporalLit::Instant(ts),
            } => {
                assert_eq!(parsed, op, "{kw}");
                assert_eq!(name, "observed");
                assert_eq!(ts, "2025-01-02T03:04:05Z");
            }
            other => panic!("expected TemporalPred for {kw}, got {other:?}"),
        }
    }
}

#[test]
fn temporal_date_literal() {
    let e = parse("T_DURING(observed, DATE('2025-06-01'))");
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Instant(s),
            ..
        } => assert_eq!(s, "2025-06-01"),
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn temporal_interval_closed() {
    let e = parse("T_DURING(observed, INTERVAL('2025-01-01','2025-12-31'))");
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Interval { start, end },
            ..
        } => {
            assert_eq!(start.as_deref(), Some("2025-01-01"));
            assert_eq!(end.as_deref(), Some("2025-12-31"));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn temporal_interval_open_start() {
    let e = parse("T_DURING(observed, INTERVAL('..','2025-12-31'))");
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Interval { start, end },
            ..
        } => {
            assert!(start.is_none());
            assert_eq!(end.as_deref(), Some("2025-12-31"));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn temporal_interval_open_end() {
    let e = parse("T_DURING(observed, INTERVAL('2025-01-01','..'))");
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Interval { start, end },
            ..
        } => {
            assert_eq!(start.as_deref(), Some("2025-01-01"));
            assert!(end.is_none());
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn combined_and_with_property_eq() {
    let e = parse("S_INTERSECTS(geom, BBOX(1,2,3,4)) AND class = 'motorway'");
    match e {
        Expr::Logic { op: LogicOp::And, args } => {
            assert_eq!(args.len(), 2);
            assert!(matches!(args[0], Expr::SpatialPred { .. }));
            match &args[1] {
                Expr::Cmp {
                    op: CmpOp::Eq,
                    lhs,
                    rhs,
                    ..
                } => {
                    assert!(matches!(lhs.as_ref(), Expr::Ident(n) if n == "class"));
                    assert!(matches!(rhs.as_ref(), Expr::Literal(Literal::String(s)) if s == "motorway"));
                }
                other => panic!("rhs of AND not an Eq cmp: {other:?}"),
            }
        }
        other => panic!("expected AND, got {other:?}"),
    }
}

#[test]
fn property_eq_string() {
    let e = parse("class = 'motorway'");
    assert!(matches!(e, Expr::Cmp { op: CmpOp::Eq, .. }));
}

#[test]
fn in_list() {
    let e = parse("class IN ('motorway','primary')");
    match e {
        Expr::In { list, .. } => assert_eq!(list.len(), 2),
        other => panic!("expected In, got {other:?}"),
    }
}

#[test]
fn is_null_and_not_null() {
    let n = parse("name IS NULL");
    assert!(matches!(n, Expr::IsNull(_)));
    let nn = parse("name IS NOT NULL");
    assert!(matches!(nn, Expr::IsNotNull(_)));
}

#[test]
fn negation_with_and() {
    let e = parse("NOT (a = 1 AND b = 2)");
    assert!(matches!(e, Expr::Not(_)));
}

#[test]
fn bbox_with_negatives() {
    let e = parse("S_INTERSECTS(geom, BBOX(-180, -90, 180, 90))");
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, .. }),
            ..
        } => assert_eq!(coords, [-180.0, -90.0, 180.0, 90.0]),
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn malformed_empty_input() {
    assert!(matches!(parse_cql2_text(""), Err(ExprError::Parse(_))));
    assert!(matches!(parse_cql2_text("   "), Err(ExprError::Parse(_))));
}

#[test]
fn malformed_spatial_missing_geom() {
    let r = parse_cql2_text("S_INTERSECTS(BBOX(0,0,1,1))");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn malformed_spatial_wrong_lhs() {
    let r = parse_cql2_text("S_INTERSECTS(other_attr, BBOX(0,0,1,1))");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn malformed_bbox_too_few_coords() {
    let r = parse_cql2_text("S_INTERSECTS(geom, BBOX(1,2,3))");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn malformed_unterminated_string() {
    let r = parse_cql2_text("name = 'oops");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn malformed_trailing_tokens() {
    let r = parse_cql2_text("a = 1 garbage");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn malformed_temporal_bad_literal() {
    let r = parse_cql2_text("T_DURING(observed, 42)");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

// cql2-json coverage. mirrors the text suite where the shapes overlap.

#[test]
fn json_cmp_eq_string() {
    let e = parse_json(r#"{"op":"=","args":[{"property":"class"},"motorway"]}"#);
    match e {
        Expr::Cmp {
            op: CmpOp::Eq,
            lhs,
            rhs,
        } => {
            assert!(matches!(*lhs, Expr::Ident(ref n) if n == "class"));
            assert!(matches!(*rhs, Expr::Literal(Literal::String(ref s)) if s == "motorway"));
        }
        other => panic!("expected Eq, got {other:?}"),
    }
}

#[test]
fn json_each_cmp_op_parses() {
    for (wire, expected) in [
        ("=", CmpOp::Eq),
        ("<>", CmpOp::Ne),
        ("!=", CmpOp::Ne),
        ("<", CmpOp::Lt),
        ("<=", CmpOp::Le),
        (">", CmpOp::Gt),
        (">=", CmpOp::Ge),
    ] {
        let src = format!(r#"{{"op":"{wire}","args":[{{"property":"x"}},1]}}"#);
        match parse_json(&src) {
            Expr::Cmp { op, .. } => assert_eq!(op, expected, "wire op {wire}"),
            other => panic!("expected Cmp for {wire}, got {other:?}"),
        }
    }
}

#[test]
fn json_logic_and_or_flatten() {
    let e = parse_json(
        r#"{"op":"and","args":[
            {"op":"=","args":[{"property":"a"},1]},
            {"op":"=","args":[{"property":"b"},2]},
            {"op":"=","args":[{"property":"c"},3]}
        ]}"#,
    );
    match e {
        Expr::Logic { op: LogicOp::And, args } => assert_eq!(args.len(), 3),
        other => panic!("expected And, got {other:?}"),
    }
}

#[test]
fn json_not_wraps_single_arg() {
    let e = parse_json(r#"{"op":"not","args":[{"op":"=","args":[{"property":"x"},1]}]}"#);
    assert!(matches!(e, Expr::Not(_)));
}

#[test]
fn json_in_list() {
    let e = parse_json(r#"{"op":"in","args":[{"property":"class"},["motorway","primary"]]}"#);
    match e {
        Expr::In { list, .. } => {
            assert_eq!(list.len(), 2);
            assert!(matches!(list[0], Literal::String(ref s) if s == "motorway"));
        }
        other => panic!("expected In, got {other:?}"),
    }
}

#[test]
fn json_like() {
    let e = parse_json(r#"{"op":"like","args":[{"property":"name"},"%street%"]}"#);
    match e {
        Expr::Like { pattern, .. } => assert_eq!(pattern, "%street%"),
        other => panic!("expected Like, got {other:?}"),
    }
}

#[test]
fn json_is_null() {
    let e = parse_json(r#"{"op":"isNull","args":[{"property":"name"}]}"#);
    assert!(matches!(e, Expr::IsNull(_)));
}

#[test]
fn json_spatial_intersects_with_bbox() {
    let e = parse_json(r#"{"op":"s_intersects","args":[{"property":"geom"},{"bbox":[1,2,3,4]}]}"#);
    match e {
        Expr::SpatialPred {
            op: SpatialOp::Intersects,
            lhs: GeometryRef::AttrGeom,
            rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, crs }),
            ..
        } => {
            assert_eq!(coords, [1.0, 2.0, 3.0, 4.0]);
            assert!(crs.is_empty());
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_spatial_bbox_with_crs() {
    let e =
        parse_json(r#"{"op":"s_intersects","args":[{"property":"geom"},{"bbox":[10,55,11,56],"crs":"EPSG:4326"}]}"#);
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, crs }),
            ..
        } => {
            assert_eq!(coords, [10.0, 55.0, 11.0, 56.0]);
            assert_eq!(crs, "EPSG:4326");
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_spatial_geojson_point_to_wkt() {
    let e =
        parse_json(r#"{"op":"s_intersects","args":[{"property":"geom"},{"type":"Point","coordinates":[10.5,55.2]}]}"#);
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Wkt(s)),
            ..
        } => {
            assert!(s.starts_with("POINT("), "wkt: {s}");
            assert!(s.contains("10.5") && s.contains("55.2"), "wkt missing coords: {s}");
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_spatial_geojson_polygon_to_wkt() {
    let e = parse_json(
        r#"{"op":"s_intersects","args":[{"property":"geom"},
            {"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,1],[0,0]]]}]}"#,
    );
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Lit(GeometryLit::Wkt(s)),
            ..
        } => {
            assert!(s.starts_with("POLYGON("), "wkt: {s}");
            assert!(s.contains("((") && s.contains("))"), "wkt: {s}");
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_each_spatial_op_parses() {
    for (wire, op) in [
        ("s_intersects", SpatialOp::Intersects),
        ("s_within", SpatialOp::Within),
        ("s_contains", SpatialOp::Contains),
        ("s_disjoint", SpatialOp::Disjoint),
        ("s_touches", SpatialOp::Touches),
        ("s_crosses", SpatialOp::Crosses),
        ("s_overlaps", SpatialOp::Overlaps),
        ("s_equals", SpatialOp::Equals),
    ] {
        let src = format!(r#"{{"op":"{wire}","args":[{{"property":"geom"}},{{"bbox":[0,0,1,1]}}]}}"#);
        match parse_json(&src) {
            Expr::SpatialPred { op: parsed, .. } => assert_eq!(parsed, op, "{wire}"),
            other => panic!("expected SpatialPred for {wire}, got {other:?}"),
        }
    }
}

#[test]
fn json_temporal_each_op_parses() {
    for (wire, op) in [
        ("t_equals", TemporalOp::TEquals),
        ("t_before", TemporalOp::TBefore),
        ("t_after", TemporalOp::TAfter),
        ("t_during", TemporalOp::TDuring),
        ("t_overlaps", TemporalOp::TOverlaps),
    ] {
        let src =
            format!(r#"{{"op":"{wire}","args":[{{"property":"observed"}},{{"timestamp":"2025-01-02T03:04:05Z"}}]}}"#);
        match parse_json(&src) {
            Expr::TemporalPred {
                op: parsed,
                lhs: TemporalRef::AttrTime(name),
                rhs: TemporalLit::Instant(ts),
            } => {
                assert_eq!(parsed, op, "{wire}");
                assert_eq!(name, "observed");
                assert_eq!(ts, "2025-01-02T03:04:05Z");
            }
            other => panic!("expected TemporalPred for {wire}, got {other:?}"),
        }
    }
}

#[test]
fn json_temporal_date_literal() {
    let e = parse_json(r#"{"op":"t_during","args":[{"property":"observed"},{"date":"2025-06-01"}]}"#);
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Instant(s),
            ..
        } => assert_eq!(s, "2025-06-01"),
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_temporal_interval_closed() {
    let e =
        parse_json(r#"{"op":"t_during","args":[{"property":"observed"},{"interval":["2025-01-01","2025-12-31"]}]}"#);
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Interval { start, end },
            ..
        } => {
            assert_eq!(start.as_deref(), Some("2025-01-01"));
            assert_eq!(end.as_deref(), Some("2025-12-31"));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_temporal_interval_open_start() {
    let e = parse_json(r#"{"op":"t_during","args":[{"property":"observed"},{"interval":["..","2025-12-31"]}]}"#);
    match e {
        Expr::TemporalPred {
            rhs: TemporalLit::Interval { start, end },
            ..
        } => {
            assert!(start.is_none());
            assert_eq!(end.as_deref(), Some("2025-12-31"));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn json_combined_and_with_spatial_and_eq() {
    let e = parse_json(
        r#"{"op":"and","args":[
            {"op":"s_intersects","args":[{"property":"geom"},{"bbox":[1,2,3,4]}]},
            {"op":"=","args":[{"property":"class"},"motorway"]}
        ]}"#,
    );
    match e {
        Expr::Logic { op: LogicOp::And, args } => {
            assert_eq!(args.len(), 2);
            assert!(matches!(args[0], Expr::SpatialPred { .. }));
            assert!(matches!(args[1], Expr::Cmp { op: CmpOp::Eq, .. }));
        }
        other => panic!("expected And, got {other:?}"),
    }
}

#[test]
fn json_malformed_invalid_json() {
    assert!(matches!(parse_cql2_json("not json"), Err(ExprError::Parse(_))));
}

#[test]
fn json_malformed_unknown_op() {
    let r = parse_cql2_json(r#"{"op":"weird","args":[]}"#);
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn json_malformed_spatial_wrong_lhs() {
    let r = parse_cql2_json(r#"{"op":"s_intersects","args":[{"property":"other"},{"bbox":[0,0,1,1]}]}"#);
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn json_malformed_bbox_wrong_arity() {
    let r = parse_cql2_json(r#"{"op":"s_intersects","args":[{"property":"geom"},{"bbox":[0,0,1]}]}"#);
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn json_malformed_in_rhs_not_array() {
    let r = parse_cql2_json(r#"{"op":"in","args":[{"property":"x"},"oops"]}"#);
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn json_rejects_geometry_collection() {
    let r = parse_cql2_json(
        r#"{"op":"s_intersects","args":[{"property":"geom"},
            {"type":"GeometryCollection","coordinates":[]}]}"#,
    );
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn spatial_rhs_geom_from_wkt_call() {
    let e = parse("S_INTERSECTS(geom, geomFromWkt('POINT(0 0)'))");
    match e {
        Expr::SpatialPred {
            op: SpatialOp::Intersects,
            lhs: GeometryRef::AttrGeom,
            rhs: GeomExpr::Call { name, args },
            distance: None,
        } => {
            assert_eq!(name, "geomfromwkt");
            assert_eq!(args.len(), 1);
            match &args[0] {
                GeomArg::Scalar(Expr::Literal(Literal::String(s))) => assert_eq!(s, "POINT(0 0)"),
                other => panic!("expected scalar string arg, got {other:?}"),
            }
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn spatial_rhs_centroid_of_attrgeom() {
    let e = parse("S_INTERSECTS(geom, centroid(geom))");
    match e {
        Expr::SpatialPred {
            rhs: GeomExpr::Call { name, args },
            ..
        } => {
            assert_eq!(name, "centroid");
            assert_eq!(args.len(), 1);
            assert!(matches!(&args[0], GeomArg::Geom(GeomExpr::AttrGeom)));
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn spatial_rhs_centroid_of_geom_from_wkt() {
    // nested geom function: centroid(geomFromWkt('POINT(1 2)')).
    let e = parse("S_WITHIN(geom, centroid(geomFromWkt('POINT(1 2)')))");
    match e {
        Expr::SpatialPred {
            op: SpatialOp::Within,
            rhs: GeomExpr::Call { name, args },
            ..
        } => {
            assert_eq!(name, "centroid");
            match &args[0] {
                GeomArg::Geom(GeomExpr::Call {
                    name: inner,
                    args: iargs,
                }) => {
                    assert_eq!(inner, "geomfromwkt");
                    assert!(matches!(&iargs[0], GeomArg::Scalar(Expr::Literal(Literal::String(_)))));
                }
                other => panic!("expected nested geom call, got {other:?}"),
            }
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn spatial_rhs_dwithin_with_geom_from_wkt() {
    // distance-bearing op composed with a function-built rhs.
    let e = parse("S_DWITHIN(geom, geomFromWkt('POINT(10 20)'), 50)");
    match e {
        Expr::SpatialPred {
            op: SpatialOp::DWithin,
            rhs: GeomExpr::Call { name, .. },
            distance: Some(d),
            ..
        } => {
            assert_eq!(name, "geomfromwkt");
            assert_eq!(d.value, 50.0);
            assert!(d.units.is_empty());
        }
        other => panic!("unexpected ast: {other:?}"),
    }
}

#[test]
fn spatial_rhs_unknown_function_rejected() {
    let r = parse_cql2_text("S_INTERSECTS(geom, mystery('POINT(0 0)'))");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn spatial_rhs_geom_from_wkt_wrong_arg_type() {
    // geomFromWkt expects a string scalar, not a geometry literal.
    let r = parse_cql2_text("S_INTERSECTS(geom, geomFromWkt(POINT(0 0)))");
    assert!(matches!(r, Err(ExprError::Parse(_))));
}

#[test]
fn native_parser_delegates_geom_call_to_cql2() {
    // The native mars-expr parser delegates spatial-call syntax to cql2;
    // verify the same expression round-trips through it.
    let e = crate::parse("S_INTERSECTS(geom, geomFromWkt('POINT(0 0)'))").expect("native parse");
    assert!(matches!(
        e,
        Expr::SpatialPred {
            rhs: GeomExpr::Call { .. },
            ..
        }
    ));
}
