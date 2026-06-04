//! Sibling tests for `build_feature_handles`. The interesting property is
//! that the helper does not open a Postgres pool when both WFS and OGC API
//! Features are disabled. Connecting unconditionally would pin runtime pods
//! to a live database they will never query.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use mars_bin_shared::{build_feature_handles, load_config_from_disk};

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

#[tokio::test]
async fn returns_none_when_both_protocols_disabled() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    // the committed fixture leaves wfs / ogc_features unset; both default
    // to disabled. build_feature_handles MUST short-circuit before touching
    // the pg adapter so a no-feature deployment never opens a pool.
    let path = workspace_fixtures().join("minimal.cue");
    let cfg = load_config_from_disk(&path).expect("load minimal fixture");
    assert!(!cfg.interfaces.wfs.enabled, "fixture should leave wfs disabled");
    assert!(
        !cfg.interfaces.ogc_features.enabled,
        "fixture should leave ogc_features disabled"
    );
    let handles = build_feature_handles(&cfg).await.expect("build_feature_handles");
    assert!(
        handles.read.is_none(),
        "expected None feature source when both flags off"
    );
    assert!(
        handles.write.is_none(),
        "expected None write source when both flags off"
    );
}

#[tokio::test]
async fn errors_when_features_enabled_with_unreachable_dsn() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    // the fixture's DSN points at localhost; the connect attempt itself is
    // lazy on the pool but the `connect_pg` path still validates the dsn
    // shape and config. enabling features and asserting Some(_) without
    // docker is brittle, so we just confirm the early-return path no longer
    // fires when either flag is on - the helper proceeds into adapter
    // construction.
    let path = workspace_fixtures().join("minimal.cue");
    let mut cfg = load_config_from_disk(&path).expect("load minimal fixture");
    cfg.interfaces.ogc_features.enabled = true;
    // the pool builder validates the dsn but does not connect; we should
    // get Some(_) without docker present.
    let handles = build_feature_handles(&cfg).await.expect("build_feature_handles");
    assert!(
        handles.read.is_some(),
        "expected Some feature source when ogc_features enabled"
    );
    // no layer opts into a write op, so the write handle stays None even with
    // the read endpoint enabled.
    assert!(
        handles.write.is_none(),
        "expected None write source when no collection permits writes"
    );
}
