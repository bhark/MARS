//! SQL lowering of representative `mars-expr::Expr` shapes. every render hits
//! this path during compile so per-shape lowering cost shows up directly in
//! compile latency. throughput is reported in lowerings/s so adding new ast
//! variants gives an immediate signal.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_expr::{Expr, GeomExpr, GeometryLit, GeometryRef, SpatialOp, parse};
use mars_source::{SourceBinding, SourceCollectionId};
use mars_source_postgres::lower::lower_to_sql;
use mars_types::CrsCode;

const SHORT_EQ: &str = "ttype = 'forest'";
const COMPOUND: &str = "ttype = 'forest' AND area >= 1000 AND name LIKE 'foo%'";
const IN_LIST_8: &str = "kind IN ('a','b','c','d','e','f','g','h')";
const NESTED_AND_OR: &str = "(ttype = 'forest' OR ttype = 'field') AND (area >= 100 OR area < 0) AND name LIKE 'foo%'";

fn binding() -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        "gid",
        ["ttype", "area", "name", "kind"]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

fn bench_lower(c: &mut Criterion) {
    let b = binding();
    let spatial_bbox = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox {
            coords: [700_000.0, 6_100_000.0, 750_000.0, 6_200_000.0],
            crs: "EPSG:25832".into(),
        }),
        distance: None,
    };
    let cases: Vec<(&str, Expr)> = vec![
        ("short_eq", parse(SHORT_EQ).unwrap()),
        ("compound_and_or", parse(COMPOUND).unwrap()),
        ("in_list_8", parse(IN_LIST_8).unwrap()),
        ("spatial_bbox", spatial_bbox),
        ("nested_and_or", parse(NESTED_AND_OR).unwrap()),
    ];

    let mut group = c.benchmark_group("lower_to_sql");
    group.throughput(Throughput::Elements(1));
    for (name, e) in &cases {
        group.bench_with_input(BenchmarkId::from_parameter(name), e, |bb, e| {
            bb.iter(|| {
                let (sql, params) = lower_to_sql(black_box(e), black_box(&b), 1).unwrap();
                black_box((sql, params))
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_lower);
criterion_main!(benches);
