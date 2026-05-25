#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_expr::parse;
use mars_source::SourceCollectionId;
use mars_types::{BucketProjection, CrsCode, DimensionName, DimensionSpec, NumericStep};

fn b() -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        "gid",
        vec!["name".into(), "kind".into()],
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

#[test]
fn feature_ids_query_quotes_identifiers() {
    let (sql, params) = build_feature_ids_query(&b()).unwrap();
    assert_eq!(
        sql,
        "SELECT \"gid\", ST_AsBinary(\"geom\") AS geom, \"name\", \"kind\" FROM \"public\".\"t\" WHERE \"gid\" = ANY($1::bigint[]) AND \"geom\" IS NOT NULL"
    );
    assert!(params.is_empty());
}

#[test]
fn binding_filter_lands_in_full_table_query() {
    let mut b = b();
    b.filter = Some(parse("name = 'x'").unwrap());
    let (sql, params) = build_full_table_query(&b, None).unwrap();
    assert!(sql.ends_with(" AND (\"name\" = $1::text)"), "{sql}");
    assert_eq!(params.len(), 1);
}

#[test]
fn binding_filter_starts_at_two_in_feature_ids_query() {
    let mut b = b();
    b.filter = Some(parse("name = 'x'").unwrap());
    let (sql, params) = build_feature_ids_query(&b).unwrap();
    assert!(sql.ends_with(" AND (\"name\" = $2::text)"), "{sql}");
    assert_eq!(params.len(), 1);
}

#[test]
fn empty_dimensions_keeps_select_unchanged() {
    // identity check: dim-free bindings must produce the exact pre-dimension SQL.
    let (sql, _) = build_full_table_query(&b(), None).unwrap();
    assert_eq!(
        sql,
        "SELECT \"gid\", ST_AsBinary(\"geom\") AS geom, \"name\", \"kind\" FROM \"public\".\"t\" WHERE \"geom\" IS NOT NULL"
    );
}

#[test]
fn time_iso_pt1h_lowers_to_date_trunc_hour() {
    let b = b().with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(3600),
    }]);
    let (sql, _) = build_full_table_query(&b, None).unwrap();
    assert!(
        sql.contains("(extract(epoch from date_trunc('hour', \"valid_at\")) * 1000)::int8"),
        "{sql}"
    );
}

#[test]
fn time_iso_p1d_lowers_to_date_trunc_day() {
    let b = b().with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(86_400),
    }]);
    let (sql, _) = build_full_table_query(&b, None).unwrap();
    assert!(sql.contains("date_trunc('day', \"valid_at\")"), "{sql}");
}

#[test]
fn time_non_canonical_size_lowers_to_date_bin() {
    let b = b().with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(900),
    }]);
    let (sql, _) = build_full_table_query(&b, None).unwrap();
    assert!(
        sql.contains("date_bin('900 seconds', \"valid_at\", TIMESTAMPTZ 'epoch')"),
        "{sql}"
    );
}

#[test]
fn numeric_step_lowers_to_floor_div_times_step() {
    let b = b().with_dimensions(vec![DimensionSpec {
        name: DimensionName::Elevation,
        field: "depth_m".into(),
        bucket: BucketProjection::NumericStep(NumericStep::new(50.0).unwrap()),
    }]);
    let (sql, _) = build_full_table_query(&b, None).unwrap();
    assert!(
        sql.contains("(floor((\"depth_m\")::float8 / 50) * 50)::float8"),
        "{sql}"
    );
}

#[test]
fn multiple_dimensions_project_in_declared_order() {
    let b = b().with_dimensions(vec![
        DimensionSpec {
            name: DimensionName::Time,
            field: "valid_at".into(),
            bucket: BucketProjection::TimeBucketSecs(3600),
        },
        DimensionSpec {
            name: DimensionName::Elevation,
            field: "depth_m".into(),
            bucket: BucketProjection::NumericStep(NumericStep::new(10.0).unwrap()),
        },
    ]);
    let (sql, _) = build_full_table_query(&b, None).unwrap();
    let time_pos = sql.find("date_trunc('hour'").expect("time bucket present");
    let elev_pos = sql.find("floor((\"depth_m\")").expect("elev bucket present");
    assert!(time_pos < elev_pos, "declared order must be preserved in SELECT");
}

#[test]
fn dimension_bucket_lands_in_feature_ids_query_too() {
    let b = b().with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(3600),
    }]);
    let (sql, _) = build_feature_ids_query(&b).unwrap();
    assert!(sql.contains("date_trunc('hour', \"valid_at\")"), "{sql}");
}

#[test]
fn udt_name_maps_pg_scalars_to_attr_type_hints() {
    use mars_source::AttrTypeHint;
    let cases = [
        ("bool", AttrTypeHint::Bool),
        ("int2", AttrTypeHint::Int),
        ("int4", AttrTypeHint::Int),
        ("int8", AttrTypeHint::Int),
        ("float4", AttrTypeHint::Float),
        ("float8", AttrTypeHint::Float),
        ("text", AttrTypeHint::String),
        ("varchar", AttrTypeHint::String),
        ("bpchar", AttrTypeHint::String),
        ("bytea", AttrTypeHint::Bytes),
        ("timestamp", AttrTypeHint::Timestamp),
        ("timestamptz", AttrTypeHint::Timestamp),
        ("date", AttrTypeHint::Date),
        ("uuid", AttrTypeHint::Uuid),
        // unsupported scalars degrade to Unknown rather than blocking the binding
        ("json", AttrTypeHint::Unknown),
        ("numeric", AttrTypeHint::Unknown),
        ("geometry", AttrTypeHint::Unknown),
    ];
    for (udt, expected) in cases {
        assert_eq!(pg_udt_name_to_hint(udt), expected, "udt {udt}");
    }
}

#[test]
fn full_table_query_with_bbox_ands_st_intersects_at_native_srid() {
    use mars_types::Bbox;
    let bb = Bbox::new(100.0, 200.0, 300.0, 400.0);
    let (sql, params) = build_full_table_query(&b(), Some(&bb)).unwrap();
    assert!(
        sql.contains("AND ST_Intersects(\"geom\", ST_MakeEnvelope($1, $2, $3, $4, 25832))"),
        "{sql}"
    );
    assert_eq!(params.len(), 4);
    assert!(matches!(&params[0], crate::SqlParam::Float(f) if (*f - 100.0).abs() < 1e-9));
    assert!(matches!(&params[1], crate::SqlParam::Float(f) if (*f - 200.0).abs() < 1e-9));
    assert!(matches!(&params[2], crate::SqlParam::Float(f) if (*f - 300.0).abs() < 1e-9));
    assert!(matches!(&params[3], crate::SqlParam::Float(f) if (*f - 400.0).abs() < 1e-9));
}

#[test]
fn full_table_query_without_bbox_emits_no_intersects() {
    let (sql, params) = build_full_table_query(&b(), None).unwrap();
    assert!(!sql.contains("ST_Intersects"), "{sql}");
    assert!(!sql.contains("ST_MakeEnvelope"), "{sql}");
    assert!(params.is_empty());
}

#[test]
fn full_table_query_bbox_threads_binding_filter_after_it() {
    use mars_types::Bbox;
    // bbox params take $1..$4; binding filter must lower its first param to $5.
    let mut b = b();
    b.filter = Some(parse("name = 'x'").unwrap());
    let bb = Bbox::new(0.0, 0.0, 1.0, 1.0);
    let (sql, params) = build_full_table_query(&b, Some(&bb)).unwrap();
    assert!(sql.contains("ST_MakeEnvelope($1, $2, $3, $4, 25832)"), "{sql}");
    assert!(sql.ends_with("AND (\"name\" = $5::text)"), "{sql}");
    assert_eq!(params.len(), 5);
}

#[test]
fn udt_name_match_is_case_insensitive() {
    use mars_source::AttrTypeHint;
    assert_eq!(pg_udt_name_to_hint("INT8"), AttrTypeHint::Int);
    assert_eq!(pg_udt_name_to_hint("TimestampTZ"), AttrTypeHint::Timestamp);
}
