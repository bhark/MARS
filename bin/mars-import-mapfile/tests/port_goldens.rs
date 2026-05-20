//! one-shot dev tool: walk `tests/fixtures/*.expected.yaml`, run the importer
//! against the sibling `.map`, evaluate the emitted cue via `mars-config-cue`,
//! confirm semantic-json equality with the legacy yaml golden, and on success
//! write `<stem>.expected.cue` and delete `<stem>.expected.yaml`.
//!
//! gated behind `#[ignore]` so it never runs under a normal `cargo test`.
//! invoke explicitly:
//!
//!     cargo test -p mars-import-mapfile --test port_goldens \
//!         -- --ignored --nocapture port_goldens
//!
//! kept in-tree for future fixture regeneration (e.g. after emitter tweaks).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use mars_config_cue::{CueEntry, evaluate};
use serde_json::Value;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mars-import-mapfile"))
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn cue_available() -> bool {
    Command::new("cue").arg("version").output().is_ok()
}

/// canonicalise a json value: numbers normalised to f64 form, object keys
/// sorted, arrays preserved in order. produces a value where `==` matches
/// the schema-level semantic equality we care about (cue export -> json
/// emits integer-shaped numbers as bare ints, serde_yaml_ng tends to emit
/// floats; bridge the two through f64).
fn canonicalise(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.iter().map(|(k, vv)| (k.clone(), canonicalise(vv))).collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalise).collect()),
        Value::Number(n) => {
            // f32-shaped fields in the rust model widen losslessly to f64 on
            // serde_json::to_value, producing e.g. 0.6000000238418579 where the
            // legacy yaml golden has a hand-authored 0.6. round through f32 to
            // bridge: both sides converge to the same nearest-f32 representation.
            if let Some(f) = n.as_f64() {
                let rounded = f64::from(f as f32);
                serde_json::Number::from_f64(rounded)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            } else {
                v.clone()
            }
        }
        _ => v.clone(),
    }
}

/// strip fields whose value is `null` (recursively). cue drops absent
/// optionals; legacy yaml goldens kept explicit `null`s. align them.
fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let kept: BTreeMap<String, Value> = map
                .iter()
                .filter(|(_, vv)| !vv.is_null())
                .map(|(k, vv)| (k.clone(), strip_nulls(vv)))
                .collect();
            Value::Object(kept.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(strip_nulls).collect()),
        _ => v.clone(),
    }
}

fn run_importer(map_path: &Path) -> Result<String, String> {
    let out = Command::new(bin_path())
        .arg(map_path)
        .output()
        .map_err(|e| format!("spawn importer: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "importer failed for {}: stderr={}",
            map_path.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("non-utf8 stdout: {e}"))
}

fn write_and_evaluate(stem: &str, cue: &str) -> Result<Value, String> {
    let staged = fixture_dir().join(format!("{stem}.expected.cue"));
    std::fs::write(&staged, cue).map_err(|e| format!("write {}: {e}", staged.display()))?;
    let value = evaluate(CueEntry::File(staged.clone())).map_err(|e| format!("cue eval {}: {e}", staged.display()))?;
    Ok(value)
}

fn extract_render(v: Value) -> Result<Value, String> {
    match v {
        Value::Object(mut map) => map
            .remove("render")
            .ok_or_else(|| "emitted cue missing `render` key".to_string()),
        other => Err(format!("expected object at top, got {other:?}")),
    }
}

#[test]
#[ignore = "one-shot dev tool; run with --ignored to (re)generate expected.cue goldens"]
fn port_goldens() {
    assert!(cue_available(), "`cue` binary must be on PATH");

    let dir = fixture_dir();
    let mut yaml_stems: Vec<String> = std::fs::read_dir(&dir)
        .expect("read fixture dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?.to_string();
            name.strip_suffix(".expected.yaml").map(|s| s.to_string())
        })
        .collect();
    yaml_stems.sort();
    assert!(
        !yaml_stems.is_empty(),
        "no .expected.yaml goldens found in {}",
        dir.display()
    );

    let mut ported: Vec<String> = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();

    for stem in &yaml_stems {
        let map_path = dir.join(format!("{stem}.map"));
        if !map_path.exists() {
            skipped.push(format!("{stem}: no sibling .map"));
            continue;
        }
        let yaml_path = dir.join(format!("{stem}.expected.yaml"));
        let yaml_text = std::fs::read_to_string(&yaml_path).expect("read yaml golden");
        let yaml_value: Value = serde_yaml_ng::from_str(&yaml_text).expect("parse yaml golden");

        let cue_text = match run_importer(&map_path) {
            Ok(s) => s,
            Err(e) => {
                mismatches.push(format!("{stem}: {e}"));
                continue;
            }
        };
        let evaluated = match write_and_evaluate(stem, &cue_text) {
            Ok(v) => v,
            Err(e) => {
                mismatches.push(format!("{stem}: {e}"));
                let _ = std::fs::remove_file(dir.join(format!("{stem}.expected.cue")));
                continue;
            }
        };
        let render_value = match extract_render(evaluated) {
            Ok(v) => v,
            Err(e) => {
                mismatches.push(format!("{stem}: {e}"));
                let _ = std::fs::remove_file(dir.join(format!("{stem}.expected.cue")));
                continue;
            }
        };

        let lhs = canonicalise(&strip_nulls(&yaml_value));
        let rhs = canonicalise(&strip_nulls(&render_value));
        if lhs == rhs {
            std::fs::remove_file(&yaml_path).expect("delete yaml golden");
            ported.push(stem.clone());
        } else {
            mismatches.push(format!(
                "{stem}: semantic mismatch.\n   yaml: {}\n    cue: {}",
                serde_json::to_string(&lhs).unwrap_or_default(),
                serde_json::to_string(&rhs).unwrap_or_default(),
            ));
            let _ = std::fs::remove_file(dir.join(format!("{stem}.expected.cue")));
        }
    }

    eprintln!("\n=== porting summary ===");
    eprintln!("ported ({}): {}", ported.len(), ported.join(", "));
    if !skipped.is_empty() {
        eprintln!("skipped ({}):\n  {}", skipped.len(), skipped.join("\n  "));
    }
    if !mismatches.is_empty() {
        panic!("mismatches:\n  {}", mismatches.join("\n  "));
    }
}
