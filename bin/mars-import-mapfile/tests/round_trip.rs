//! every emitted golden round-trips: cue eval -> RenderDefinition -> validate.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

use mars_config::RenderDefinition;
use mars_config_cue::{CueEntry, evaluate};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn cue_available() -> bool {
    Command::new("cue").arg("version").output().is_ok()
}

#[test]
fn every_golden_round_trips_through_render_definition() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }

    let dir = fixture_dir();
    let entries = std::fs::read_dir(&dir).expect("read fixture dir");

    let mut goldens: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".expected.cue"))
        })
        .collect();
    goldens.sort();

    assert!(!goldens.is_empty(), "no goldens found in {}", dir.display());

    let mut failures: Vec<String> = Vec::new();
    for path in &goldens {
        let value = match evaluate(CueEntry::File(path.clone())) {
            Err(e) => {
                failures.push(format!("eval  {}: {e}", path.display()));
                continue;
            }
            Ok(v) => v,
        };
        let render = match value {
            serde_json::Value::Object(mut map) => match map.remove("render") {
                Some(v) => v,
                None => {
                    failures.push(format!("shape {}: missing `render` key", path.display()));
                    continue;
                }
            },
            other => {
                failures.push(format!("shape {}: top is {other:?}", path.display()));
                continue;
            }
        };
        match RenderDefinition::from_json_value(render) {
            Err(e) => failures.push(format!("parse  {}: {e}", path.display())),
            Ok(mut def) => {
                if let Err(e) = def.validate() {
                    failures.push(format!("valid {}: {e}", path.display()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "round-trip failures:\n  {}", failures.join("\n  "));
}
