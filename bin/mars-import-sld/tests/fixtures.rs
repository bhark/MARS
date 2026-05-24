//! round-trip harness for sld -> cue translation.
//!
//! each `*.sld` in `tests/fixtures/` is translated through the built binary
//! and compared against the sibling `*.expected.cue` via semantic-json
//! equality (evaluated through `mars-config-cue`). a leading `unsupported_*`
//! prefix denotes a fixture that must FAIL the binary with a non-zero exit;
//! such fixtures carry no golden.
//!
//! to regenerate goldens after an intentional semantic change, re-run the
//! binary directly:
//!
//! ```sh
//! for f in bin/mars-import-sld/tests/fixtures/*.sld; do
//!     name=$(basename "$f" .sld)
//!     [[ "$name" == unsupported_* ]] && continue
//!     cargo run -p mars-import-sld -- "$f" \
//!         > "bin/mars-import-sld/tests/fixtures/${name}.expected.cue"
//! done
//! ```
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use mars_config_cue::{CueEntry, evaluate};
use serde_json::Value;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mars-import-sld"))
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn cue_available() -> bool {
    Command::new("cue").arg("version").output().is_ok()
}

// canonicalise: sort object keys, recurse arrays, round numbers through f32
// so f32-shaped rust fields don't drift against integer / short-decimal cue
// literals on either side.
fn canonicalise(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.iter().map(|(k, vv)| (k.clone(), canonicalise(vv))).collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalise).collect()),
        Value::Number(n) => {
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

// drop nulls recursively so the emitter's omit-on-none output matches goldens
// written without explicit nulls.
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

fn extract_layers(v: Value) -> Value {
    match v {
        Value::Object(mut map) => map
            .remove("layers")
            .expect("emitted/golden cue is missing `layers` key"),
        other => panic!("expected object at cue top, got {other:?}"),
    }
}

fn assert_fixture_round_trips(stem: &str) {
    if !cue_available() {
        eprintln!("skipping {stem}: `cue` binary not on PATH");
        return;
    }

    let expected_path = fixture_dir().join(format!("{stem}.expected.cue"));
    assert!(
        expected_path.exists(),
        "expected.cue missing: {}",
        expected_path.display()
    );

    let out = Command::new(bin_path())
        .arg(fixture_dir().join(format!("{stem}.sld")))
        .output()
        .expect("run binary");
    assert!(
        out.status.success(),
        "non-failing fixture {stem} should succeed; stderr={}",
        String::from_utf8_lossy(&out.stderr),
    );
    let emitted = String::from_utf8(out.stdout).expect("utf8");

    // stage the emitted cue alongside the goldens' cue.mod so module
    // resolution lines up with the golden's evaluation context.
    let tmp = tempfile::tempdir().expect("tempdir");
    let staged_path = tmp.path().join(format!("{stem}.cue"));
    std::fs::write(&staged_path, &emitted).expect("write staged cue");
    let link = tmp.path().join("cue.mod");
    #[cfg(unix)]
    std::os::unix::fs::symlink(fixture_dir().join("cue.mod"), &link).expect("symlink cue.mod");

    let emitted_value = evaluate(CueEntry::File(staged_path.clone()))
        .unwrap_or_else(|e| panic!("evaluate emitted cue for {stem}: {e}"));
    let golden_value = evaluate(CueEntry::File(expected_path.clone()))
        .unwrap_or_else(|e| panic!("evaluate golden cue for {stem}: {e}"));

    let lhs = canonicalise(&strip_nulls(&extract_layers(golden_value)));
    let rhs = canonicalise(&strip_nulls(&extract_layers(emitted_value)));
    assert_eq!(
        lhs, rhs,
        "layers mismatch for {stem}. To regenerate the golden:\n  \
         cargo run -p mars-import-sld -- bin/mars-import-sld/tests/fixtures/{stem}.sld \
         > bin/mars-import-sld/tests/fixtures/{stem}.expected.cue",
    );
}

#[test]
fn point_simple_round_trips() {
    assert_fixture_round_trips("point_simple");
}

#[test]
fn polygon_fill_stroke_round_trips() {
    assert_fixture_round_trips("polygon_fill_stroke");
}

#[test]
fn filter_comparisons_round_trips() {
    assert_fixture_round_trips("filter_comparisons");
}

#[test]
fn arith_add_round_trips() {
    assert_fixture_round_trips("arith_add");
}

#[test]
fn function_strconcat_round_trips() {
    assert_fixture_round_trips("function_strconcat");
}

#[test]
fn unsupported_function_fails_binary() {
    let out = Command::new(bin_path())
        .arg(fixture_dir().join("unsupported_function.sld"))
        .output()
        .expect("run binary");
    assert!(
        !out.status.success(),
        "fixture with unsupported ogc:Function must fail the binary; \
         stdout=\n{}\nstderr=\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("interpolateColor") || stderr.contains("unsupported ogc:Function"),
        "expected typed UnsupportedFunction error in stderr; got:\n{stderr}",
    );
}
