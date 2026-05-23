//! e2e: `PgSource::introspect_attribute_schemas` against a postgis container
//! verifies the udt_name -> AttrTypeHint mapping and the nullability flag
//! land correctly for a representative typed table, plus the sql:-binding
//! fallback short-circuits to `Unknown`/`nullable` defaults.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_source::{AttrSchema, AttrTypeHint, Source, SourceBinding, SourceCollectionId};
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

async fn seed(dsn: &str) {
    let (client, conn) = tokio_postgres::connect(dsn, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    // one column per supported AttrTypeHint variant plus an unsupported one
    // (`numeric`) to confirm the fallback. mixes NOT NULL / nullable to verify
    // the is_nullable lookup.
    client
        .batch_execute(
            "CREATE EXTENSION IF NOT EXISTS postgis;
             CREATE TABLE typed_rows (
                gid bigint primary key,
                geom geometry(Point, 25832),
                flag bool NOT NULL,
                amount int4,
                weight float8 NOT NULL,
                name text,
                payload bytea,
                created_at timestamptz NOT NULL,
                day date,
                token uuid,
                price numeric(10,2)
             );",
        )
        .await
        .unwrap();
}

fn binding(attrs: Vec<String>) -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("typed_rows"),
        "public.typed_rows",
        "geom",
        "gid",
        attrs,
        CrsCode::new("EPSG:25832"),
    )
    .unwrap()
}

fn find<'a>(schemas: &'a [AttrSchema], name: &str) -> &'a AttrSchema {
    schemas.iter().find(|s| s.name == name).expect("schema present")
}

#[tokio::test]
async fn introspect_maps_every_supported_pg_scalar() {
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

    let b = binding(vec![
        "flag".into(),
        "amount".into(),
        "weight".into(),
        "name".into(),
        "payload".into(),
        "created_at".into(),
        "day".into(),
        "token".into(),
        "price".into(),
    ]);

    let schemas = src.introspect_attribute_schemas(&b).await.unwrap();
    assert_eq!(schemas.len(), 9);
    // preserves binding-declared order so downstream emitters can zip with
    // the existing projection.
    let names: Vec<&str> = schemas.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "flag",
            "amount",
            "weight",
            "name",
            "payload",
            "created_at",
            "day",
            "token",
            "price"
        ]
    );

    let flag = find(&schemas, "flag");
    assert_eq!(flag.type_hint, AttrTypeHint::Bool);
    assert!(!flag.nullable, "flag declared NOT NULL");

    assert_eq!(find(&schemas, "amount").type_hint, AttrTypeHint::Int);
    assert!(find(&schemas, "amount").nullable);

    let weight = find(&schemas, "weight");
    assert_eq!(weight.type_hint, AttrTypeHint::Float);
    assert!(!weight.nullable);

    assert_eq!(find(&schemas, "name").type_hint, AttrTypeHint::String);
    assert_eq!(find(&schemas, "payload").type_hint, AttrTypeHint::Bytes);

    let created = find(&schemas, "created_at");
    assert_eq!(created.type_hint, AttrTypeHint::Timestamp);
    assert!(!created.nullable);

    assert_eq!(find(&schemas, "day").type_hint, AttrTypeHint::Date);
    assert_eq!(find(&schemas, "token").type_hint, AttrTypeHint::Uuid);

    // numeric is not in the mapping table - falls back to Unknown but still
    // emits an entry so the projection slot stays accounted for.
    let price = find(&schemas, "price");
    assert_eq!(price.type_hint, AttrTypeHint::Unknown);
    assert!(price.nullable);
}

#[tokio::test]
async fn introspect_sql_binding_short_circuits_to_unknown() {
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

    // sql:-shaped binding: from = "(SELECT ...)". no catalog entry, so the
    // introspection path returns Unknown/nullable defaults without erroring.
    let b = SourceBinding::new(
        SourceCollectionId::new("typed_rows"),
        "(SELECT gid, geom, flag FROM public.typed_rows)",
        "geom",
        "gid",
        vec!["flag".into()],
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();

    let schemas = src.introspect_attribute_schemas(&b).await.unwrap();
    assert_eq!(schemas.len(), 1);
    assert_eq!(schemas[0].name, "flag");
    assert_eq!(schemas[0].type_hint, AttrTypeHint::Unknown);
    assert!(schemas[0].nullable);
}

#[tokio::test]
async fn introspect_unresolved_attribute_falls_back_without_failing() {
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

    // request a real column plus a phantom one. binding-open should not
    // reject the phantom - downstream lowering already rejects unknown idents.
    let b = binding(vec!["flag".into(), "no_such_column".into()]);
    let schemas = src.introspect_attribute_schemas(&b).await.unwrap();
    assert_eq!(schemas.len(), 2);
    assert_eq!(schemas[0].type_hint, AttrTypeHint::Bool);
    assert_eq!(schemas[1].name, "no_such_column");
    assert_eq!(schemas[1].type_hint, AttrTypeHint::Unknown);
    assert!(schemas[1].nullable);
}
