//! Sibling tests for `load_config_from_disk`. Confirms the dispatch picks the
//! right loader for JSON and CUE inputs and rejects YAML. The CUE module-dir
//! path is covered end-to-end by `bin/mars/tests/smoke.rs::validate_accepts_cue_module_dir`,
//! which exercises the full CLI; this file covers the in-process single-file CUE
//! case via the committed fixture.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use mars_bin_shared::load_config_from_disk;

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

#[test]
fn loads_json_fixture() {
    // seed by evaluating the committed cue fixture, then re-serialise to json
    // so we cover load_json without committing a duplicate fixture.
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cue_path = workspace_fixtures().join("minimal.cue");
    let cfg_cue = load_config_from_disk(&cue_path).expect("seed cue");
    let json = serde_json::to_string_pretty(&cfg_cue).expect("cue cfg -> json string");
    let tmp = tempfile::tempdir().expect("tempdir");
    let json_path = tmp.path().join("minimal.json");
    std::fs::write(&json_path, json).expect("write json");
    let cfg = load_config_from_disk(&json_path).expect("load json");
    assert_eq!(cfg.service.name, "demo");
}

#[test]
fn loads_cue_single_file() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let path = workspace_fixtures().join("minimal.cue");
    let cfg = load_config_from_disk(&path).expect("load cue file");
    assert_eq!(cfg.service.name, "demo");
}

#[test]
fn rejects_yaml_extension() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("config.yaml");
    std::fs::write(&path, "service: { name: demo }\n").expect("write yaml");
    let err = load_config_from_disk(&path).expect_err("should reject .yaml");
    let msg = format!("{err}");
    assert!(msg.contains("YAML support removed"), "unexpected: {msg}");
}

#[test]
fn rejects_unknown_extension() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("config.toml");
    std::fs::write(&path, "service = {}\n").expect("write toml");
    let err = load_config_from_disk(&path).expect_err("should reject .toml");
    let msg = format!("{err}");
    assert!(msg.contains("unsupported config format"), "unexpected: {msg}");
}
