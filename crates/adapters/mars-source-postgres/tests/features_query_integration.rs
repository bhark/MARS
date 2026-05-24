//! e2e: `FeatureSource::query_items` and `get_item` against a postgis
//! container exercise bbox / cql2 / eq filters, sort+limit+offset paging,
//! and feature-by-id lookup.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_expr::{Expr, GeomExpr, GeometryLit, GeometryRef, SpatialOp};
use mars_features::{AttrProjection, BboxFilter, FeatureFilter, FeatureQuery, FeatureSource, SortKey};
use mars_source::{FeatureId, RowBytes, SourceBinding, SourceCollectionId};
use mars_source_postgres::{PgConfig, PgSource};
use mars_types::CrsCode;
use rand::distr::{Alphanumeric, SampleString};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

const ROW_COUNT: i64 = 20;

async fn boot_pg() -> (ContainerAsync<GenericImage>, String) {
    let password = Alphanumeric.sample_string(&mut rand::rng(), 16);
    let container = GenericImage::new("postgis/postgis", "16-3.4")
        .with_exposed_port(5432.tcp())
        .with_wait_for(WaitFor::message_on_stderr(
            "database system is ready to accept connections",
        ))
        .with_env_var("POSTGRES_PASSWORD", &password)
        .with_env_var("POSTGRES_USER", "mars")
        .with_env_var("POSTGRES_DB", "mars")
        .start()
        .await
        .expect("docker available");
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let dsn = format!("host=127.0.0.1 port={port} user=mars password={password} dbname=mars");
    (container, dsn)
}

async fn seed(dsn: &str) {
    let (client, conn) = tokio_postgres::connect(dsn, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
        .batch_execute(
            "CREATE EXTENSION IF NOT EXISTS postgis;
             CREATE TABLE rows (
                gid bigint primary key,
                geom geometry(Point, 25832),
                name text,
                kind text
             );",
        )
        .await
        .unwrap();
    for i in 0..ROW_COUNT {
        let x = f64::from(i as i32) * 10.0;
        let y = f64::from(i as i32) * 5.0;
        let name = format!("row-{i}");
        let kind = if i % 2 == 0 { "even" } else { "odd" };
        client
            .execute(
                "INSERT INTO rows (gid, geom, name, kind) \
                 VALUES ($1, ST_SetSRID(ST_MakePoint($2, $3), 25832), $4, $5)",
                &[&i, &x, &y, &name, &kind],
            )
            .await
            .unwrap();
    }
}

fn binding() -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("rows"),
        "public.rows",
        "geom",
        "gid",
        vec!["name".into(), "kind".into()],
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

fn expect_i64_id(row: &RowBytes) -> i64 {
    match row.feature_id {
        FeatureId::I64(v) => v,
        ref other => panic!("expected I64 feature id, got {other:?}"),
    }
}

fn query(filter: FeatureFilter, sort: Vec<SortKey>, limit: u32, offset: u32) -> FeatureQuery {
    FeatureQuery {
        filter,
        sort,
        limit,
        offset,
        crs_out: CrsCode::new("EPSG:25832"),
        attributes: AttrProjection::All,
    }
}

#[tokio::test]
async fn query_items_bbox_filter_returns_only_within_envelope() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    // points lie on x = i*10, y = i*5. bbox covers i in [0..=5].
    let q = query(
        FeatureFilter {
            bbox: Some(BboxFilter {
                coords: [-1.0, -1.0, 51.0, 26.0],
                crs: CrsCode::new("EPSG:25832"),
            }),
            ..FeatureFilter::default()
        },
        Vec::new(),
        100,
        0,
    );
    let page = src.query_items(&b, &q).await.unwrap();
    assert_eq!(page.returned, 6, "expected 6 rows for i in 0..=5");
    for row in &page.rows {
        match &row.feature_id {
            FeatureId::I64(v) => assert!((0..=5).contains(v), "feature_id {v} outside 0..=5"),
            other => panic!("expected I64 feature id, got {other:?}"),
        }
        assert!(!row.geometry.is_empty());
    }
}

#[tokio::test]
async fn query_items_cql2_attribute_filter() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    let cql2 = mars_expr::parse("kind = 'even'").unwrap();
    let q = query(
        FeatureFilter {
            cql2: Some(cql2),
            ..FeatureFilter::default()
        },
        Vec::new(),
        100,
        0,
    );
    let page = src.query_items(&b, &q).await.unwrap();
    assert_eq!(page.returned, 10, "10 even rows in 0..20");
    for row in &page.rows {
        match &row.feature_id {
            FeatureId::I64(v) => assert!(v % 2 == 0, "feature_id {v} not even"),
            other => panic!("expected I64 feature id, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn query_items_cql2_spatial_predicate() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    // ST_Intersects with an explicit WKT envelope covering i in [0..=3].
    let expr = Expr::SpatialPred {
        op: SpatialOp::Intersects,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt("POLYGON((-1 -1,31 -1,31 16,-1 16,-1 -1))".into())),
        distance: None,
    };
    let q = query(
        FeatureFilter {
            cql2: Some(expr),
            ..FeatureFilter::default()
        },
        Vec::new(),
        100,
        0,
    );
    let page = src.query_items(&b, &q).await.unwrap();
    assert_eq!(page.returned, 4, "i in 0..=3");
}

#[tokio::test]
async fn query_items_sort_limit_offset_round_trip() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    // sort gid DESC, take page 2 (offset 5, limit 5). expect ids 14..=10.
    let q = query(FeatureFilter::empty(), vec![SortKey::desc("gid")], 5, 5);
    let page = src.query_items(&b, &q).await.unwrap();
    assert_eq!(page.returned, 5);
    let ids: Vec<i64> = page.rows.iter().map(expect_i64_id).collect();
    assert_eq!(ids, vec![14, 13, 12, 11, 10]);
}

#[tokio::test]
async fn query_items_eq_props() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    let q = query(
        FeatureFilter {
            eq_props: vec![("kind".into(), mars_expr::Literal::String("odd".into()))],
            ..FeatureFilter::default()
        },
        vec![SortKey::asc("gid")],
        3,
        0,
    );
    let page = src.query_items(&b, &q).await.unwrap();
    assert_eq!(page.returned, 3);
    let ids: Vec<i64> = page.rows.iter().map(expect_i64_id).collect();
    assert_eq!(ids, vec![1, 3, 5]);
}

#[tokio::test]
async fn get_item_returns_one_row_or_none() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();

    let hit = src
        .get_item(&b, &FeatureId::I64(7))
        .await
        .unwrap()
        .expect("row 7 present");
    assert_eq!(hit.feature_id, FeatureId::I64(7));
    assert!(!hit.geometry.is_empty());

    let miss = src.get_item(&b, &FeatureId::I64(999)).await.unwrap();
    assert!(miss.is_none());
}

#[tokio::test]
async fn count_matched_no_filter_returns_total() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();
    let n = src
        .count_matched(&b, &FeatureFilter::empty())
        .await
        .unwrap()
        .expect("count enabled");
    assert_eq!(n, ROW_COUNT as u64);
}

#[tokio::test]
async fn count_matched_bbox_filter_narrows_total() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();
    // identical envelope as query_items_bbox_filter_returns_only_within_envelope:
    // i in [0..=5], 6 rows.
    let filter = FeatureFilter {
        bbox: Some(BboxFilter {
            coords: [-1.0, -1.0, 51.0, 26.0],
            crs: CrsCode::new("EPSG:25832"),
        }),
        ..FeatureFilter::default()
    };
    let n = src.count_matched(&b, &filter).await.unwrap().expect("count enabled");
    assert_eq!(n, 6);
}

#[tokio::test]
async fn count_matched_cql2_filter() {
    let (_pg, dsn) = boot_pg().await;
    seed(&dsn).await;
    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let b = binding();
    let cql2 = mars_expr::parse("kind = 'even'").unwrap();
    let filter = FeatureFilter {
        cql2: Some(cql2),
        ..FeatureFilter::default()
    };
    let n = src.count_matched(&b, &filter).await.unwrap().expect("count enabled");
    assert_eq!(n, 10);
}
