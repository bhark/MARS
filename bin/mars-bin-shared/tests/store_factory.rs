//! Sibling tests for `build_store_and_publisher`. Exercises the dispatch
//! arms for every supported backend kind. We only check that the factory
//! constructs an adapter (or rejects a missing-required-field config) - the
//! adapter's own validation logic is covered in the adapter crate's tests.
//! Live cloud credentials are never required: the gcs/azure adapters validate
//! their builder inputs synchronously, so a well-formed config that targets
//! a non-existent endpoint still constructs cleanly without touching the wire.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use mars_bin_shared::{build_store_and_publisher, load_config_from_disk};
use mars_config::ArtifactStore;
use mars_observability::Metrics;

fn workspace_fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .join("crates/support/mars-config/tests/fixtures")
}

fn cue_available() -> bool {
    std::process::Command::new("cue").arg("version").output().is_ok()
}

fn metrics() -> Metrics {
    Metrics::new().expect("metrics registry")
}

#[test]
fn fs_kind_constructs_adapter() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    let tmp = tempfile::tempdir().expect("tempdir");
    cfg.artifacts.store = ArtifactStore {
        kind: "fs".into(),
        path: Some(tmp.path().to_string_lossy().into_owned()),
        ..ArtifactStore::default()
    };
    if let Err(e) = build_store_and_publisher(&cfg, &metrics()) {
        panic!("fs factory: {e:#}");
    }
}

// note: there is no gcs positive-construction smoke here. unlike the s3 and
// azure adapters, `object_store::gcp::GoogleCloudStorageBuilder::build()`
// eagerly parses any supplied service-account RSA key, so a stand-in fixture
// would have to embed a real (test) key just to satisfy synchronous
// validation. that's out of proportion for a factory-wiring smoke. the
// negative-path tests below prove the `gcs` dispatch arm is reached; the
// adapter's own happy-path I/O is covered in the mars-store-gcs tests.

#[test]
fn gcs_rejects_missing_bucket() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "gcs".into(),
        ..ArtifactStore::default()
    };
    let err = build_store_and_publisher(&cfg, &metrics())
        .err()
        .expect("missing bucket");
    let msg = format!("{err:#}");
    assert!(msg.contains("bucket required for type=gcs"), "got: {msg}");
}

#[test]
fn gcs_rejects_plaintext_endpoint_without_allow_http() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "gcs".into(),
        bucket: Some("mars-test".into()),
        endpoint: Some("http://127.0.0.1:65535".into()),
        allow_http: false,
        ..ArtifactStore::default()
    };
    let err = build_store_and_publisher(&cfg, &metrics())
        .err()
        .expect("plaintext refused");
    let msg = format!("{err:#}");
    assert!(msg.contains("allow_http"), "got: {msg}");
}

#[test]
fn azure_kind_constructs_adapter_via_emulator() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    // emulator short-circuit lets us construct the adapter without naming a
    // real azure account; the builder writes a fixed azurite endpoint and
    // doesn't probe it at build time.
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "azure".into(),
        container: Some("mars-test".into()),
        prefix: Some("artifacts".into()),
        use_emulator: true,
        ..ArtifactStore::default()
    };
    if let Err(e) = build_store_and_publisher(&cfg, &metrics()) {
        panic!("azure factory: {e:#}");
    }
}

#[test]
fn azure_rejects_missing_container() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "azure".into(),
        account: Some("acct".into()),
        ..ArtifactStore::default()
    };
    let err = build_store_and_publisher(&cfg, &metrics())
        .err()
        .expect("missing container");
    let msg = format!("{err:#}");
    assert!(msg.contains("container required for type=azure"), "got: {msg}");
}

#[test]
fn azure_rejects_missing_account_without_emulator() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "azure".into(),
        container: Some("mars-test".into()),
        ..ArtifactStore::default()
    };
    let err = build_store_and_publisher(&cfg, &metrics())
        .err()
        .expect("missing account");
    let msg = format!("{err:#}");
    assert!(msg.contains("account required for type=azure"), "got: {msg}");
}

#[test]
fn unsupported_kind_lists_all_known_kinds() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_config_from_disk(&workspace_fixtures().join("minimal.cue")).expect("load fixture");
    cfg.artifacts.store = ArtifactStore {
        kind: "nope".into(),
        ..ArtifactStore::default()
    };
    let err = build_store_and_publisher(&cfg, &metrics()).err().expect("unknown kind");
    let msg = format!("{err:#}");
    for needle in ["fs", "s3", "gcs", "azure"] {
        assert!(msg.contains(needle), "kind list missing {needle}: {msg}");
    }
}
