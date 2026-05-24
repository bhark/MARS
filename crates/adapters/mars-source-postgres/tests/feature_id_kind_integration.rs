//! e2e: postgres adapter resolves the right `FeatureIdKind` for each
//! id-column type and round-trips the matching `FeatureId` variant through
//! `stream_rows`, `get_item`, and `stream_rows_by_id`.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use futures_util::StreamExt;
use mars_features::FeatureSource;
use mars_source::{FeatureId, FeatureIdKind, Source, SourceBinding, SourceCollectionId};
use mars_source_postgres::{PgConfig, PgSource};
use mars_types::CrsCode;
use rand::distr::{Alphanumeric, SampleString};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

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

async fn pg_exec(dsn: &str, stmt: &str) {
    let (client, conn) = tokio_postgres::connect(dsn, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client.batch_execute(stmt).await.unwrap();
}

#[tokio::test]
async fn uuid_id_column_resolves_uuid_kind_end_to_end() {
    let (_pg, dsn) = boot_pg().await;
    pg_exec(
        &dsn,
        "CREATE EXTENSION IF NOT EXISTS postgis; \
         CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\"; \
         CREATE TABLE geometries_uuid ( \
             id uuid PRIMARY KEY DEFAULT uuid_generate_v4(), \
             geom geometry(Point, 25832), \
             label text \
         ); \
         INSERT INTO geometries_uuid (geom, label) \
         SELECT ST_SetSRID(ST_MakePoint(i * 10.0, i * 5.0), 25832), 'p' || i::text \
         FROM generate_series(0, 4) AS i;",
    )
    .await;

    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let binding = SourceBinding::new(
        SourceCollectionId::new("geometries_uuid"),
        "public.geometries_uuid",
        "geom",
        "id",
        vec!["label".into()],
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();

    let kind = src.introspect_feature_id_kind(&binding).await.unwrap();
    assert_eq!(kind, FeatureIdKind::Uuid);

    // bind the resolved kind so adapter-side id-array binds choose uuid[].
    let binding = binding.with_feature_id_kind(kind);

    let mut ids: Vec<uuid::Uuid> = Vec::new();
    let mut stream = src.stream_rows(&binding, None).await.unwrap();
    while let Some(item) = stream.next().await {
        let row = item.unwrap();
        match row.feature_id {
            FeatureId::Uuid(u) => ids.push(u),
            other => panic!("expected Uuid feature id, got {other:?}"),
        }
        assert!(!row.geometry.is_empty());
    }
    assert_eq!(ids.len(), 5, "all 5 rows ingested");

    // get_item by uuid.
    let pick = ids[2];
    let hit = src
        .get_item(&binding, &FeatureId::Uuid(pick))
        .await
        .unwrap()
        .expect("uuid present");
    assert_eq!(hit.feature_id, FeatureId::Uuid(pick));

    // stream_rows_by_id with mixed (hit + miss) uuid set.
    let probe = vec![
        FeatureId::Uuid(ids[0]),
        FeatureId::Uuid(ids[3]),
        FeatureId::Uuid(uuid::Uuid::nil()),
    ];
    let mut by_id_stream = src.stream_rows_by_id(&binding, &probe).await.unwrap();
    let mut seen: BTreeSet<uuid::Uuid> = BTreeSet::new();
    while let Some(item) = by_id_stream.next().await {
        let row = item.unwrap();
        match row.feature_id {
            FeatureId::Uuid(u) => {
                seen.insert(u);
            }
            other => panic!("expected Uuid feature id, got {other:?}"),
        }
    }
    assert_eq!(seen, BTreeSet::from([ids[0], ids[3]]));
}

#[tokio::test]
async fn text_id_column_resolves_string_kind_end_to_end() {
    let (_pg, dsn) = boot_pg().await;
    pg_exec(
        &dsn,
        "CREATE EXTENSION IF NOT EXISTS postgis; \
         CREATE TABLE geometries_text ( \
             id text PRIMARY KEY, \
             geom geometry(Point, 25832) \
         ); \
         INSERT INTO geometries_text (id, geom) VALUES \
             ('alpha', ST_SetSRID(ST_MakePoint(0, 0), 25832)), \
             ('beta',  ST_SetSRID(ST_MakePoint(1, 1), 25832)), \
             ('gamma', ST_SetSRID(ST_MakePoint(2, 2), 25832));",
    )
    .await;

    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let binding = SourceBinding::new(
        SourceCollectionId::new("geometries_text"),
        "public.geometries_text",
        "geom",
        "id",
        Vec::<String>::new(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();

    let kind = src.introspect_feature_id_kind(&binding).await.unwrap();
    assert_eq!(kind, FeatureIdKind::String);
    let binding = binding.with_feature_id_kind(kind);

    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut stream = src.stream_rows(&binding, None).await.unwrap();
    while let Some(item) = stream.next().await {
        let row = item.unwrap();
        match row.feature_id {
            FeatureId::String(s) => {
                seen.insert(s);
            }
            other => panic!("expected String feature id, got {other:?}"),
        }
    }
    assert_eq!(
        seen,
        BTreeSet::from(["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()])
    );

    let hit = src
        .get_item(&binding, &FeatureId::String("beta".to_owned()))
        .await
        .unwrap()
        .expect("beta present");
    assert_eq!(hit.feature_id, FeatureId::String("beta".to_owned()));

    let probe = vec![
        FeatureId::String("alpha".to_owned()),
        FeatureId::String("ghost".to_owned()),
    ];
    let mut by_id_stream = src.stream_rows_by_id(&binding, &probe).await.unwrap();
    let mut hits = 0;
    while let Some(item) = by_id_stream.next().await {
        let row = item.unwrap();
        assert_eq!(row.feature_id, FeatureId::String("alpha".to_owned()));
        hits += 1;
    }
    assert_eq!(hits, 1);
}

#[tokio::test]
async fn int_id_column_resolves_i64_kind_end_to_end() {
    let (_pg, dsn) = boot_pg().await;
    pg_exec(
        &dsn,
        "CREATE EXTENSION IF NOT EXISTS postgis; \
         CREATE TABLE geometries_int ( \
             gid bigint PRIMARY KEY, \
             geom geometry(Point, 25832) \
         ); \
         INSERT INTO geometries_int (gid, geom) \
         SELECT i, ST_SetSRID(ST_MakePoint(i, i), 25832) FROM generate_series(1, 3) AS i;",
    )
    .await;

    let src = PgSource::connect(PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    })
    .await
    .unwrap();
    let binding = SourceBinding::new(
        SourceCollectionId::new("geometries_int"),
        "public.geometries_int",
        "geom",
        "gid",
        Vec::<String>::new(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();

    let kind = src.introspect_feature_id_kind(&binding).await.unwrap();
    assert_eq!(kind, FeatureIdKind::I64);
    let binding = binding.with_feature_id_kind(kind);

    let hit = src
        .get_item(&binding, &FeatureId::I64(2))
        .await
        .unwrap()
        .expect("gid 2 present");
    assert_eq!(hit.feature_id, FeatureId::I64(2));
}
