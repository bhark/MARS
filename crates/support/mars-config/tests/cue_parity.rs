//! round-trip parity between yaml and cue fixtures. each pair must
//! deserialize to the same `Config`. semantic equality is compared via
//! canonical serde_json::Value (yaml -> Config -> Value, cue -> Value)
//! since `Config` does not impl PartialEq.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use mars_config::Config;
use mars_config_cue::{CueEntry, evaluate};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

fn cue_available() -> bool {
    std::process::Command::new("cue").arg("version").output().is_ok()
}

// re-serialize through Config so optional fields apply their serde defaults
// uniformly on both sides; otherwise a missing `observability` (yaml empty
// vs cue absent) would diverge purely on absent-vs-default keys.
fn yaml_to_normalized_value(path: &Path) -> serde_json::Value {
    let cfg = mars_config::load(path).expect("load yaml");
    serde_json::to_value(&cfg).expect("yaml Config -> json value")
}

fn cue_to_normalized_value(path: &Path) -> serde_json::Value {
    let raw = evaluate(CueEntry::File(path.to_path_buf())).expect("evaluate cue");
    let inner = raw
        .get("config")
        .cloned()
        .expect("cue fixture exposes top-level `config:` field");
    let cfg: Config = serde_json::from_value(inner).expect("cue Config deserialize");
    serde_json::to_value(&cfg).expect("cue Config -> json value")
}

fn assert_parity(stem: &str) {
    let dir = fixtures_dir();
    let yaml_path = dir.join(format!("{stem}.yaml"));
    let cue_path = dir.join(format!("{stem}.cue"));
    let yaml_value = yaml_to_normalized_value(&yaml_path);
    let cue_value = cue_to_normalized_value(&cue_path);
    assert_eq!(
        yaml_value, cue_value,
        "yaml and cue fixtures for `{stem}` produced different Configs"
    );
}

#[test]
fn minimal_yaml_cue_parity() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    assert_parity("minimal");
}

#[test]
fn demo_minimal_yaml_cue_parity() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    assert_parity("demo_minimal");
}
