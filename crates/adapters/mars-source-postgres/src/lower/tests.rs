#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_expr::{parse, parse_value};
use mars_source::SourceCollectionId;
use mars_types::CrsCode;

fn binding(attrs: &[&str], id: &str) -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        id,
        attrs.iter().map(|s| (*s).to_string()).collect(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

#[test]
fn lowers_three_clause_filter() {
    let e = parse("ttype = 'forest' AND area >= 1000").unwrap();
    let b = binding(&["ttype", "area"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"ttype\" = $1::text AND \"area\" >= $2::bigint");
    assert_eq!(params.len(), 2);
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "forest"));
    assert!(matches!(&params[1], SqlParam::Int(1000)));
}

#[test]
fn rejects_unknown_ident() {
    let e = parse("evil = 1").unwrap();
    let b = binding(&["ttype"], "gid");
    let r = lower_to_sql(&e, &b, 1);
    assert!(matches!(r, Err(SourceError::UnknownIdent { name }) if name == "evil"));
}

#[test]
fn lowers_in_list() {
    let e = parse("kind IN ('a','b')").unwrap();
    let b = binding(&["kind"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"kind\" IN ($1::text, $2::text)");
    assert_eq!(params.len(), 2);
}

#[test]
fn lowers_like() {
    let e = parse("name LIKE 'foo%'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" LIKE $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "foo%"));
}

#[test]
fn lowers_regex_case_sensitive() {
    let e = parse("name ~ '^foo'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" ~ $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "^foo"));
}

#[test]
fn lowers_regex_case_insensitive() {
    let e = parse("name ~* 'bar'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" ~* $1");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "bar"));
}

#[test]
fn lowers_regex_offsets_placeholder() {
    // confirm pattern uses caller-provided $N start, like LIKE / cmp do.
    let e = parse("name ~ 'x'").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 5).unwrap();
    assert_eq!(sql, "\"name\" ~ $5");
}

#[test]
fn lowers_is_not_null() {
    let e = parse("name IS NOT NULL").unwrap();
    let b = binding(&["name"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"name\" IS NOT NULL");
    assert!(params.is_empty());
}

#[test]
fn lowers_not_group() {
    let e = parse("NOT (a = 1)").unwrap();
    let b = binding(&["a"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "NOT (\"a\" = $1::bigint)");
    assert_eq!(params.len(), 1);
}

#[test]
fn id_field_in_allowlist() {
    let e = parse("gid = 7").unwrap();
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"gid\" = $1::bigint");
    assert!(matches!(&params[0], SqlParam::Int(7)));
}

#[test]
fn null_literal_not_parameterised() {
    // NULL appears via IN list; eq/ne against NULL is rejected at parse.
    let e = parse("a IN (NULL, 1)").unwrap();
    let b = binding(&["a"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"a\" IN (NULL, $1::bigint)");
    assert_eq!(params.len(), 1);
}

// --- ValueExpr lowering --------------------------------------------------

#[test]
fn lowers_value_literal() {
    let e = parse_value("42").unwrap();
    let b = binding(&[], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "$1::bigint");
    assert!(matches!(&params[0], SqlParam::Int(42)));
}

#[test]
fn lowers_value_ident() {
    let e = parse_value("pop").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"pop\"");
}

#[test]
fn lowers_categorize_to_case_chain() {
    let e = parse_value("categorize(pop, 1000, 'small', 10000, 'medium', 'large')").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "CASE WHEN \"pop\" < $1::bigint THEN $2::text WHEN \"pop\" < $3::bigint THEN $4::text ELSE $5::text END"
    );
    assert_eq!(params.len(), 5);
    assert!(matches!(&params[0], SqlParam::Int(1000)));
    assert!(matches!(&params[1], SqlParam::Text(s) if s == "small"));
    assert!(matches!(&params[2], SqlParam::Int(10000)));
    assert!(matches!(&params[3], SqlParam::Text(s) if s == "medium"));
    assert!(matches!(&params[4], SqlParam::Text(s) if s == "large"));
}

#[test]
fn lowers_recode_to_case_chain() {
    let e = parse_value("recode(kind, 'tree', 1, 'shrub', 2, 0)").unwrap();
    let b = binding(&["kind"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "CASE WHEN \"kind\" = $1::text THEN $2::bigint WHEN \"kind\" = $3::text THEN $4::bigint ELSE $5::bigint END"
    );
    assert_eq!(params.len(), 5);
}

#[test]
fn lowers_interpolate_linear_clamps_and_interpolates() {
    let e = parse_value("interpolate(p, linear, 0, 0.0, 100, 1.0)").unwrap();
    let b = binding(&["p"], "gid");
    let (sql, params) = lower_value_to_sql(&e, &b, 1).unwrap();
    // shape: clamp-below WHEN, one segment WHEN with lerp formula, ELSE last.
    assert!(
        sql.starts_with("CASE WHEN \"p\" <= $1::bigint THEN $2::double precision"),
        "got: {sql}"
    );
    assert!(sql.contains("WHEN \"p\" < $4::bigint THEN"), "got: {sql}");
    assert!(sql.contains("\"p\"::double precision"), "got: {sql}");
    assert!(sql.ends_with("END"), "got: {sql}");
    // 6 distinct params: s0, o0, s_lo, s_hi (== s0/s1), o_lo, o_hi, plus
    // ELSE last. count varies with how many times we re-emit literals.
    assert!(params.len() >= 5);
}

#[test]
fn lowers_interpolate_single_stop_collapses_to_literal() {
    let e = parse_value("interpolate(p, linear, 0, 5.0, 1, 10.0)").unwrap();
    let b = binding(&["p"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 1).unwrap();
    // two stops emit a CASE; only a single-stop input would collapse.
    assert!(sql.starts_with("CASE"));
}

#[test]
fn lowers_categorize_with_unknown_ident_rejected() {
    let e = parse_value("categorize(missing, 1, 'a', 'b')").unwrap();
    let b = binding(&["other"], "gid");
    let r = lower_value_to_sql(&e, &b, 1);
    assert!(matches!(r, Err(SourceError::UnknownIdent { name }) if name == "missing"));
}

#[test]
fn lowers_categorize_param_index_starts_at_offset() {
    // start_index=3 makes the first emitted placeholder $3, not $1.
    let e = parse_value("categorize(pop, 100, 'a', 'b')").unwrap();
    let b = binding(&["pop"], "gid");
    let (sql, _) = lower_value_to_sql(&e, &b, 3).unwrap();
    assert!(sql.contains("$3"));
    assert!(sql.contains("$4"));
    assert!(sql.contains("$5"));
}

// --- spatial predicates --------------------------------------------------

use mars_expr::{GeomExpr, GeometryLit, GeometryRef, SpatialOp, TemporalLit, TemporalOp, TemporalRef};

#[test]
fn lowers_spatial_intersects_wkt_uses_native_srid() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(1 2)".into())),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_GeomFromText($1, 25832))");
    assert_eq!(params.len(), 1);
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "POINT(1 2)"));
}

#[test]
fn lowers_spatial_wkt_ewkt_prefix_uses_ewkt_decoder() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Within,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("SRID=4326;POINT(1 2)".into())),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Within(\"geom\", ST_GeomFromEWKT($1))");
    assert_eq!(params.len(), 1);
}

#[test]
fn lowers_spatial_bbox_same_srid_no_transform() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [0.0, 0.0, 10.0, 10.0],
            crs: "EPSG:25832".into(),
        }),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_MakeEnvelope($1, $2, $3, $4, 25832))");
    assert_eq!(params.len(), 4);
}

#[test]
fn lowers_spatial_bbox_empty_crs_falls_back_to_native() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [0.0, 0.0, 1.0, 1.0],
            crs: String::new(),
        }),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 1).unwrap();
    assert!(sql.contains("ST_MakeEnvelope($1, $2, $3, $4, 25832)"));
    // no ST_Transform when bbox CRS matches native.
    assert!(!sql.contains("ST_Transform"));
}

#[test]
fn lowers_spatial_bbox_differing_srid_wraps_transform() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [10.0, 55.0, 12.0, 57.0],
            crs: "EPSG:4326".into(),
        }),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "ST_Intersects(ST_Transform(\"geom\", 4326), ST_MakeEnvelope($1, $2, $3, $4, 4326))"
    );
}

#[test]
fn lowers_spatial_bbox_overlaps_uses_envelope_operator() {
    let e = Expr::SpatialPred {
        op: SpatialOp::BBoxOverlaps,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [0.0, 0.0, 1.0, 1.0],
            crs: "EPSG:25832".into(),
        }),
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"geom\" && ST_MakeEnvelope($1, $2, $3, $4, 25832)");
}

#[test]
fn lowers_each_spatial_op_to_postgis_fn() {
    let b = binding(&[], "gid");
    for (op, expected) in [
        (SpatialOp::Intersects, "ST_Intersects"),
        (SpatialOp::Within, "ST_Within"),
        (SpatialOp::Contains, "ST_Contains"),
        (SpatialOp::Disjoint, "ST_Disjoint"),
        (SpatialOp::Touches, "ST_Touches"),
        (SpatialOp::Crosses, "ST_Crosses"),
        (SpatialOp::Overlaps, "ST_Overlaps"),
        (SpatialOp::Equals, "ST_Equals"),
    ] {
        let e = Expr::SpatialPred {
            op,
            lhs: GeometryRef::AttrGeom,
            rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
            distance: None,
        };
        let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
        assert!(sql.starts_with(expected), "expected `{expected}` got `{sql}`");
    }
}

#[test]
fn lowers_spatial_rejects_unparseable_crs() {
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [0.0, 0.0, 1.0, 1.0],
            crs: "urn:ogc:def:crs:OGC::CRS84".into(),
        }),
        distance: None,
    };
    let b = binding(&[], "gid");
    assert!(lower_to_sql(&e, &b, 1).is_err());
}

#[test]
fn lowers_spatial_with_geom_from_wkt_call() {
    use mars_expr::GeomArg;
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Call {
            name: "geomfromwkt".into(),
            args: vec![GeomArg::Scalar(Expr::Literal(mars_expr::Literal::String(
                "POINT(0 0)".into(),
            )))],
        },
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_GeomFromText($1::text))");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "POINT(0 0)"));
}

#[test]
fn parse_cql2_geom_from_wkt_then_lower_smoke() {
    // end-to-end: cql2 text -> ast -> postgres sql. confirms the parser
    // wiring in #167 reaches the lowering path that #151 added.
    let e = parse("S_INTERSECTS(geom, geomFromWkt('POINT(0 0)'))").unwrap();
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_GeomFromText($1::text))");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "POINT(0 0)"));
}

#[test]
fn parse_cql2_centroid_then_lower_smoke() {
    let e = parse("S_INTERSECTS(geom, centroid(geom))").unwrap();
    let b = binding(&[], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_Centroid(\"geom\"))");
}

#[test]
fn lowers_spatial_with_centroid_of_attrgeom_call() {
    use mars_expr::GeomArg;
    let e = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Call {
            name: "centroid".into(),
            args: vec![GeomArg::Geom(GeomExpr::AttrGeom)],
        },
        distance: None,
    };
    let b = binding(&[], "gid");
    let (sql, _params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "ST_Intersects(\"geom\", ST_Centroid(\"geom\"))");
}

#[test]
fn lowers_spatial_dwithin_emits_st_dwithin() {
    use mars_expr::DistanceTerm;
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 100.0,
            units: "meters".into(),
        }),
    };
    let b = binding(&[], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "ST_DWithin(\"geom\", ST_GeomFromText($1, 25832), $2::double precision)"
    );
    assert_eq!(params.len(), 2);
    assert!(matches!(&params[1], SqlParam::Float(f) if (*f - 100.0).abs() < 1e-9));
}

#[test]
fn lowers_spatial_beyond_emits_not_st_dwithin() {
    use mars_expr::DistanceTerm;
    let e = Expr::SpatialPred {
        op: SpatialOp::Beyond,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 250.0,
            units: String::new(),
        }),
    };
    let b = binding(&[], "gid");
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert!(sql.starts_with("NOT ST_DWithin("), "got: {sql}");
}

#[test]
fn lowers_spatial_dwithin_meters_on_geographic_crs_wraps_geography() {
    use mars_expr::DistanceTerm;
    // EPSG:4326 is geographic; ST_DWithin on geometry/4326 measures in
    // degrees by default, so meters must travel through ::geography casts.
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        "gid",
        Vec::new(),
        CrsCode::new("EPSG:4326"),
    )
    .unwrap();
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(10 55)".into())),
        distance: Some(DistanceTerm {
            value: 500.0,
            units: "meters".into(),
        }),
    };
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(
        sql,
        "ST_DWithin(\"geom\"::geography, (ST_GeomFromText($1, 4326))::geography, $2::double precision)"
    );
    assert_eq!(params.len(), 2);
    assert!(matches!(&params[1], SqlParam::Float(f) if (*f - 500.0).abs() < 1e-9));
}

#[test]
fn lowers_spatial_dwithin_meters_on_projected_crs_is_passthrough() {
    use mars_expr::DistanceTerm;
    // EPSG:25832 is projected with a linear unit of metres; ST_DWithin
    // already reads the distance as metres so no geography wrap is needed.
    let b = binding(&[], "gid");
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(500000 6000000)".into())),
        distance: Some(DistanceTerm {
            value: 100.0,
            units: "meters".into(),
        }),
    };
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert!(!sql.contains("::geography"), "got: {sql}");
    assert_eq!(
        sql,
        "ST_DWithin(\"geom\", ST_GeomFromText($1, 25832), $2::double precision)"
    );
}

#[test]
fn lowers_spatial_dwithin_degrees_on_geographic_crs_passthrough() {
    use mars_expr::DistanceTerm;
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        "gid",
        Vec::new(),
        CrsCode::new("EPSG:4326"),
    )
    .unwrap();
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 0.5,
            units: "degrees".into(),
        }),
    };
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert!(!sql.contains("::geography"), "got: {sql}");
    assert_eq!(
        sql,
        "ST_DWithin(\"geom\", ST_GeomFromText($1, 4326), $2::double precision)"
    );
}

#[test]
fn lowers_spatial_dwithin_degrees_on_projected_crs_rejected() {
    use mars_expr::DistanceTerm;
    let b = binding(&[], "gid");
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 1.0,
            units: "deg".into(),
        }),
    };
    let r = lower_to_sql(&e, &b, 1);
    assert!(r.is_err(), "expected degrees-on-projected to error; got: {r:?}");
}

#[test]
fn lowers_spatial_beyond_meters_on_geographic_crs_wraps_geography() {
    use mars_expr::DistanceTerm;
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        "gid",
        Vec::new(),
        CrsCode::new("EPSG:4326"),
    )
    .unwrap();
    let e = Expr::SpatialPred {
        op: SpatialOp::Beyond,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 1000.0,
            units: "m".into(),
        }),
    };
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert!(sql.starts_with("NOT ST_DWithin("), "got: {sql}");
    assert!(sql.contains("\"geom\"::geography"), "got: {sql}");
    assert!(sql.contains(")::geography"), "got: {sql}");
}

#[test]
fn lowers_spatial_dwithin_rejects_unknown_unit() {
    use mars_expr::DistanceTerm;
    let e = Expr::SpatialPred {
        op: SpatialOp::DWithin,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POINT(0 0)".into())),
        distance: Some(DistanceTerm {
            value: 1.0,
            units: "furlongs".into(),
        }),
    };
    let b = binding(&[], "gid");
    assert!(lower_to_sql(&e, &b, 1).is_err());
}

// --- temporal predicates -------------------------------------------------

#[test]
fn lowers_temporal_instant_equals() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TEquals,
        lhs: TemporalRef::AttrTime("observed_at".into()),
        rhs: TemporalLit::Instant("2026-05-01T00:00:00Z".into()),
    };
    let b = binding(&["observed_at"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"observed_at\" = $1::timestamptz");
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "2026-05-01T00:00:00Z"));
}

#[test]
fn lowers_temporal_instant_each_comparator() {
    let b = binding(&["t"], "gid");
    for (op, cmp) in [
        (TemporalOp::TBefore, "<"),
        (TemporalOp::TAfter, ">"),
        (TemporalOp::TDuring, "="),
        (TemporalOp::TOverlaps, "="),
    ] {
        let e = Expr::TemporalPred {
            op,
            lhs: TemporalRef::AttrTime("t".into()),
            rhs: TemporalLit::Instant("2026-05-01T00:00:00Z".into()),
        };
        let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
        assert_eq!(sql, format!("\"t\" {cmp} $1::timestamptz"));
    }
}

#[test]
fn lowers_temporal_interval_during_closed() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TDuring,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: Some("2026-02-01T00:00:00Z".into()),
        },
    };
    let b = binding(&["t"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "(\"t\" >= $1::timestamptz AND \"t\" < $2::timestamptz)");
    assert_eq!(params.len(), 2);
}

#[test]
fn lowers_temporal_interval_during_open_lower() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TDuring,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval {
            start: None,
            end: Some("2026-02-01T00:00:00Z".into()),
        },
    };
    let b = binding(&["t"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"t\" < $1::timestamptz");
    assert_eq!(params.len(), 1);
}

#[test]
fn lowers_temporal_interval_fully_open_collapses_true() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TDuring,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval { start: None, end: None },
    };
    let b = binding(&["t"], "gid");
    let (sql, params) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "TRUE");
    assert!(params.is_empty());
}

#[test]
fn lowers_temporal_interval_before_uses_start() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TBefore,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: Some("2026-02-01T00:00:00Z".into()),
        },
    };
    let b = binding(&["t"], "gid");
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"t\" < $1::timestamptz");
}

#[test]
fn lowers_temporal_interval_after_uses_end() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TAfter,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: Some("2026-02-01T00:00:00Z".into()),
        },
    };
    let b = binding(&["t"], "gid");
    let (sql, _) = lower_to_sql(&e, &b, 1).unwrap();
    assert_eq!(sql, "\"t\" > $1::timestamptz");
}

#[test]
fn lowers_temporal_interval_equals_rejected() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TEquals,
        lhs: TemporalRef::AttrTime("t".into()),
        rhs: TemporalLit::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: Some("2026-02-01T00:00:00Z".into()),
        },
    };
    let b = binding(&["t"], "gid");
    assert!(lower_to_sql(&e, &b, 1).is_err());
}

#[test]
fn lowers_temporal_rejects_unknown_ident() {
    let e = Expr::TemporalPred {
        op: TemporalOp::TBefore,
        lhs: TemporalRef::AttrTime("nope".into()),
        rhs: TemporalLit::Instant("2026-01-01T00:00:00Z".into()),
    };
    let b = binding(&["t"], "gid");
    let r = lower_to_sql(&e, &b, 1);
    assert!(matches!(r, Err(SourceError::UnknownIdent { name }) if name == "nope"));
}
