#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_expr::{Expr, Literal, parse};
use mars_features::{AttrProjection, BboxFilter, FeatureFilter, FeatureQuery, SortKey, TemporalFilter};
use mars_source::{SourceBinding, SourceCollectionId};
use mars_types::{BucketProjection, CrsCode, DimensionName, DimensionSpec};

use super::{build_count_query, build_get_item_query, build_items_query};
use crate::SqlParam;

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

fn temporal_binding(attrs: &[&str], id: &str, time_field: &str) -> SourceBinding {
    // the time field must be allowlisted as an attribute so the temporal
    // lowering can quote it; mirrors the compile-time invariant that every
    // referenced column lives in the binding's attribute set.
    let mut all: Vec<&str> = attrs.to_vec();
    if !all.contains(&time_field) {
        all.push(time_field);
    }
    binding(&all, id).with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: time_field.to_string(),
        bucket: BucketProjection::TimeBucketSecs(3600),
    }])
}

fn query(filter: FeatureFilter) -> FeatureQuery {
    FeatureQuery {
        filter,
        sort: Vec::new(),
        limit: 100,
        offset: 0,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::All,
    }
}

#[test]
fn items_query_no_filter_shape() {
    let b = binding(&["name"], "gid");
    let q = query(FeatureFilter::empty());
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert_eq!(
        sql,
        "SELECT \"gid\", ST_AsBinary(\"geom\") AS geom, \"name\" \
         FROM \"public\".\"t\" \
         WHERE \"geom\" IS NOT NULL \
         LIMIT 100 OFFSET 0"
    );
    assert!(params.is_empty());
}

#[test]
fn items_query_bbox_filter() {
    let b = binding(&[], "gid");
    let q = query(FeatureFilter {
        bbox: Some(BboxFilter {
            coords: [0.0, 0.0, 10.0, 10.0],
            crs: CrsCode::new("EPSG:25832"),
        }),
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(
        sql.contains("AND (ST_Intersects(\"geom\", ST_MakeEnvelope($1, $2, $3, $4, 25832)))"),
        "got: {sql}"
    );
    assert_eq!(params.len(), 4);
}

#[test]
fn items_query_bbox_with_crs_transform() {
    let b = binding(&[], "gid");
    let q = query(FeatureFilter {
        bbox: Some(BboxFilter {
            coords: [10.0, 55.0, 12.0, 57.0],
            crs: CrsCode::new("EPSG:4326"),
        }),
        ..FeatureFilter::default()
    });
    let (sql, _) = build_items_query(&b, &q).unwrap();
    assert!(
        sql.contains("ST_Intersects(ST_Transform(\"geom\", 4326), ST_MakeEnvelope($1, $2, $3, $4, 4326))"),
        "got: {sql}"
    );
}

#[test]
fn items_query_cql2_attribute_expr() {
    let b = binding(&["class"], "gid");
    let cql2 = parse("class = 'motorway'").unwrap();
    let q = query(FeatureFilter {
        cql2: Some(cql2),
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(sql.contains("AND (\"class\" = $1::text)"), "got: {sql}");
    assert_eq!(params.len(), 1);
    assert!(matches!(&params[0], SqlParam::Text(s) if s == "motorway"));
}

#[test]
fn items_query_datetime_temporal_dim() {
    let b = temporal_binding(&[], "gid", "observed_at");
    let q = query(FeatureFilter {
        datetime: Some(TemporalFilter::Interval {
            start: Some("2026-01-01T00:00:00Z".into()),
            end: Some("2026-02-01T00:00:00Z".into()),
        }),
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(
        sql.contains("AND ((\"observed_at\" >= $1::timestamptz AND \"observed_at\" < $2::timestamptz))"),
        "got: {sql}"
    );
    assert_eq!(params.len(), 2);
}

#[test]
fn items_query_datetime_without_temporal_dim_rejects() {
    let b = binding(&[], "gid");
    let q = query(FeatureFilter {
        datetime: Some(TemporalFilter::Instant("2026-01-01T00:00:00Z".into())),
        ..FeatureFilter::default()
    });
    assert!(build_items_query(&b, &q).is_err());
}

#[test]
fn items_query_eq_props_compose() {
    let b = binding(&["k1", "k2"], "gid");
    let q = query(FeatureFilter {
        eq_props: vec![
            ("k1".into(), Literal::String("a".into())),
            ("k2".into(), Literal::Int(7)),
        ],
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(sql.contains("AND (\"k1\" = $1::text)"), "got: {sql}");
    assert!(sql.contains("AND (\"k2\" = $2::bigint)"), "got: {sql}");
    assert_eq!(params.len(), 2);
}

#[test]
fn items_query_eq_props_rejects_unknown_ident() {
    let b = binding(&["k1"], "gid");
    let q = query(FeatureFilter {
        eq_props: vec![("nope".into(), Literal::Int(1))],
        ..FeatureFilter::default()
    });
    assert!(build_items_query(&b, &q).is_err());
}

#[test]
fn items_query_sort_emits_order_by_with_direction() {
    let b = binding(&["name"], "gid");
    let q = FeatureQuery {
        filter: FeatureFilter::empty(),
        sort: vec![SortKey::asc("name"), SortKey::desc("gid")],
        limit: 5,
        offset: 10,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::All,
    };
    let (sql, _) = build_items_query(&b, &q).unwrap();
    assert!(sql.contains("ORDER BY \"name\" ASC, \"gid\" DESC"), "got: {sql}");
    assert!(sql.ends_with("LIMIT 5 OFFSET 10"), "got: {sql}");
}

#[test]
fn items_query_sort_rejects_unknown_attribute() {
    let b = binding(&["name"], "gid");
    let q = FeatureQuery {
        filter: FeatureFilter::empty(),
        sort: vec![SortKey::asc("nope")],
        limit: 5,
        offset: 0,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::All,
    };
    assert!(build_items_query(&b, &q).is_err());
}

#[test]
fn items_query_subset_projection_limits_select_list() {
    let b = binding(&["a", "b", "c"], "gid");
    let q = FeatureQuery {
        filter: FeatureFilter::empty(),
        sort: Vec::new(),
        limit: 100,
        offset: 0,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::Subset(vec!["c".into(), "a".into()]),
    };
    let (sql, _) = build_items_query(&b, &q).unwrap();
    // order honours the requested projection list, not the binding order.
    let head = sql.split(" FROM ").next().unwrap();
    assert_eq!(head, "SELECT \"gid\", ST_AsBinary(\"geom\") AS geom, \"c\", \"a\"");
}

#[test]
fn items_query_subset_projection_rejects_unknown() {
    let b = binding(&["a"], "gid");
    let q = FeatureQuery {
        filter: FeatureFilter::empty(),
        sort: Vec::new(),
        limit: 100,
        offset: 0,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::Subset(vec!["evil".into()]),
    };
    assert!(build_items_query(&b, &q).is_err());
}

#[test]
fn items_query_all_filter_components_combined() {
    let b = temporal_binding(&["class"], "gid", "observed_at");
    let cql2 = parse("class IN ('a','b')").unwrap();
    let q = FeatureQuery {
        filter: FeatureFilter {
            bbox: Some(BboxFilter {
                coords: [0.0, 0.0, 1.0, 1.0],
                crs: CrsCode::new("EPSG:25832"),
            }),
            datetime: Some(TemporalFilter::Instant("2026-05-01T00:00:00Z".into())),
            cql2: Some(cql2),
            eq_props: vec![("gid".into(), Literal::Int(42))],
        },
        sort: vec![SortKey::desc("class")],
        limit: 10,
        offset: 5,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::All,
    };
    let (sql, params) = build_items_query(&b, &q).unwrap();
    // bbox -> 4 floats, datetime -> 1 text, cql2 IN -> 2 text, eq_prop -> 1 int.
    assert_eq!(params.len(), 8);
    assert!(sql.contains("ST_Intersects"));
    assert!(sql.contains("\"observed_at\" ="));
    assert!(sql.contains("\"class\" IN"));
    assert!(sql.contains("\"gid\" = $8::bigint"));
    assert!(sql.contains("ORDER BY \"class\" DESC"));
    assert!(sql.ends_with("LIMIT 10 OFFSET 5"));
}

#[test]
fn items_query_honours_binding_filter() {
    let b = binding(&["status"], "gid").with_filter(Some(parse("status = 'active'").unwrap()));
    let q = query(FeatureFilter::empty());
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(sql.contains("AND (\"status\" = $1::text)"), "got: {sql}");
    assert_eq!(params.len(), 1);
}

#[test]
fn items_query_cql2_spatial_predicate() {
    let b = binding(&[], "gid");
    let expr = Expr::SpatialPred {
        op: mars_expr::SpatialOp::Within,
        lhs: mars_expr::GeometryRef::AttrGeom,
        rhs: mars_expr::GeomExpr::Lit(mars_expr::GeometryLit::Wkt("POLYGON((0 0,1 0,1 1,0 1,0 0))".into())),
        distance: None,
    };
    let q = query(FeatureFilter {
        cql2: Some(expr),
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(
        sql.contains("ST_Within(\"geom\", ST_GeomFromText($1, 25832))"),
        "got: {sql}"
    );
    assert_eq!(params.len(), 1);
}

#[test]
fn items_query_cql2_temporal_predicate() {
    let b = binding(&["t"], "gid");
    let expr = Expr::TemporalPred {
        op: mars_expr::TemporalOp::TBefore,
        lhs: mars_expr::TemporalRef::AttrTime("t".into()),
        rhs: mars_expr::TemporalLit::Instant("2026-05-01T00:00:00Z".into()),
    };
    let q = query(FeatureFilter {
        cql2: Some(expr),
        ..FeatureFilter::default()
    });
    let (sql, params) = build_items_query(&b, &q).unwrap();
    assert!(sql.contains("\"t\" < $1::timestamptz"), "got: {sql}");
    assert_eq!(params.len(), 1);
}

#[test]
fn count_query_no_filter_shape() {
    let b = binding(&["name"], "gid");
    let (sql, params) = build_count_query(&b, &FeatureFilter::empty()).unwrap();
    assert_eq!(sql, "SELECT COUNT(*) FROM \"public\".\"t\" WHERE \"geom\" IS NOT NULL");
    assert!(params.is_empty());
}

#[test]
fn count_query_shares_where_composer_with_items() {
    // identical filter -> identical WHERE chain in both queries; only the
    // SELECT list and trailing ORDER/LIMIT differ.
    let b = binding(&["class"], "gid");
    let cql2 = parse("class = 'motorway'").unwrap();
    let filter = FeatureFilter {
        bbox: Some(BboxFilter {
            coords: [0.0, 0.0, 10.0, 10.0],
            crs: CrsCode::new("EPSG:25832"),
        }),
        cql2: Some(cql2),
        ..FeatureFilter::default()
    };
    let (items_sql, items_params) = build_items_query(&b, &query(filter.clone())).unwrap();
    let (count_sql, count_params) = build_count_query(&b, &filter).unwrap();

    let items_where = items_sql
        .split(" WHERE ")
        .nth(1)
        .unwrap()
        .rsplit_once(" LIMIT ")
        .unwrap()
        .0;
    let count_where = count_sql.split(" WHERE ").nth(1).unwrap();
    assert_eq!(items_where, count_where);
    assert_eq!(items_params, count_params);
}

#[test]
fn count_query_honours_binding_filter() {
    let b = binding(&["status"], "gid").with_filter(Some(parse("status = 'active'").unwrap()));
    let (sql, params) = build_count_query(&b, &FeatureFilter::empty()).unwrap();
    assert!(sql.contains("AND (\"status\" = $1::text)"), "got: {sql}");
    assert_eq!(params.len(), 1);
}

#[test]
fn count_query_rejects_eq_props_unknown_ident() {
    let b = binding(&["k1"], "gid");
    let filter = FeatureFilter {
        eq_props: vec![("nope".into(), Literal::Int(1))],
        ..FeatureFilter::default()
    };
    assert!(build_count_query(&b, &filter).is_err());
}

#[test]
fn get_item_query_shape() {
    let b = binding(&["name"], "gid");
    let sql = build_get_item_query(&b).unwrap();
    assert_eq!(
        sql,
        "SELECT \"gid\", ST_AsBinary(\"geom\") AS geom, \"name\" \
         FROM \"public\".\"t\" \
         WHERE \"gid\" = $1 AND \"geom\" IS NOT NULL"
    );
}
