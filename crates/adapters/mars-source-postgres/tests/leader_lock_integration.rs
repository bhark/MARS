//! e2e: two `PgSource::try_acquire` calls against the same postgres produce
//! exactly one leader; dropping the guard releases the lock so a third call
//! succeeds.

#![cfg(feature = "integration")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use mars_source::LeaderLock;
use mars_source_postgres::{PgConfig, PgSource};
use rand::distr::{Alphanumeric, SampleString};
use testcontainers::{
    GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

/// Poll `pg_locks` until the advisory lock for `key` is gone, or fail. Replaces
/// a fixed sleep: the guard's Drop spawns a detached `pg_advisory_unlock` task,
/// so the lock release is observable but not synchronously awaitable.
async fn wait_until_advisory_lock_released(src: &PgSource, key: i64, timeout: Duration) {
    // pg_locks splits the int8 key into classid (upper 32) + objid (lower 32);
    // recombine server-side and match against the bind param. objsubid=1 picks
    // the int8 form over the int4+int4 overload.
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let client = src.pool().get().await.unwrap();
        let row = client
            .query_one(
                "SELECT COUNT(*)::bigint FROM pg_locks \
                 WHERE locktype = 'advisory' \
                   AND objsubid = 1 \
                   AND ((classid::bigint << 32) | (objid::bigint & 4294967295)) = $1",
                &[&key],
            )
            .await
            .unwrap();
        let n: i64 = row.try_get(0).unwrap();
        if n == 0 {
            return;
        }
        if std::time::Instant::now() >= deadline {
            panic!("advisory lock for key={key} not released within {timeout:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn try_acquire_grants_one_leader_and_denies_concurrent() {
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

    let cfg = PgConfig {
        dsn,
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    };
    let a = PgSource::connect(cfg.clone()).await.unwrap();
    let b = PgSource::connect(cfg).await.unwrap();

    let key: i64 = 0x4d41_5253_5f4c_434b; // arbitrary; both callers must agree

    let g1 = a.try_acquire(key).await.unwrap();
    assert!(g1.is_some(), "first acquire must succeed");

    let g2 = b.try_acquire(key).await.unwrap();
    assert!(g2.is_none(), "second concurrent acquire must be denied");

    drop(g1);
    // advisory unlock is async via the detached task in the guard's Drop impl;
    // poll pg_locks until the lock entry is gone.
    wait_until_advisory_lock_released(&a, key, Duration::from_secs(5)).await;

    let g3 = b.try_acquire(key).await.unwrap();
    assert!(g3.is_some(), "after release a fresh acquire must succeed");
}
