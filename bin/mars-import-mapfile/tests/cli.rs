//! integration tests: run the built binary against the bundled fixtures.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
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

/// canonicalise: sort object keys, recurse into arrays, round numbers through
/// f32 so f32-shaped rust fields don't drift against integer / short-decimal
/// literals on either side.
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

/// drop `null`s recursively so the emitter's omit-on-none output matches
/// goldens written without explicit nulls.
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

/// compare emitted cue output to the `.expected.cue` golden via semantic-json
/// equality. evaluates both through `mars-config-cue` so schema unification is
/// the same on both sides.
fn assert_fixture_matches(stem: &str) {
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
        .arg(fixture_dir().join(format!("{stem}.map")))
        .output()
        .expect("run binary");
    assert!(
        out.status.success(),
        "non-strict run should succeed for {stem}; stderr={}",
        String::from_utf8_lossy(&out.stderr),
    );
    let emitted = String::from_utf8(out.stdout).expect("utf8");

    // stage the emitted cue alongside the golden's cue.mod so imports resolve.
    let tmp = tempfile::tempdir().expect("tempdir");
    let staged_path = tmp.path().join(format!("{stem}.cue"));
    std::fs::write(&staged_path, &emitted).expect("write staged cue");
    // symlink cue.mod from fixtures so the staged file finds mars-schema.
    let link = tmp.path().join("cue.mod");
    #[cfg(unix)]
    std::os::unix::fs::symlink(fixture_dir().join("cue.mod"), &link).expect("symlink cue.mod");

    let emitted_value = evaluate(CueEntry::File(staged_path.clone()))
        .unwrap_or_else(|e| panic!("evaluate emitted cue for {stem}: {e}"));
    let golden_value = evaluate(CueEntry::File(expected_path.clone()))
        .unwrap_or_else(|e| panic!("evaluate golden cue for {stem}: {e}"));

    let emitted_render = extract_render(emitted_value);
    let golden_render = extract_render(golden_value);

    let lhs = canonicalise(&strip_nulls(&golden_render));
    let rhs = canonicalise(&strip_nulls(&emitted_render));
    assert_eq!(
        lhs, rhs,
        "render mismatch for {stem}. To regenerate goldens: cargo test -p mars-import-mapfile --test port_goldens -- --ignored --nocapture port_goldens",
    );
}

fn extract_render(v: Value) -> Value {
    match v {
        Value::Object(mut map) => map
            .remove("render")
            .expect("emitted/golden cue is missing `render` key"),
        other => panic!("expected object at cue top, got {other:?}"),
    }
}

#[test]
fn produces_expected_yaml() {
    assert_fixture_matches("minimal");
}

#[test]
fn symbols_fixture_matches() {
    assert_fixture_matches("symbols");
}

#[test]
fn lines_fixture_matches() {
    assert_fixture_matches("lines");
}

#[test]
fn pattern_fixture_matches() {
    assert_fixture_matches("pattern");
}

#[test]
fn classitem_fixture_matches() {
    assert_fixture_matches("classitem");
}

#[test]
fn label_line_fixture_matches() {
    assert_fixture_matches("label_line");
}

#[test]
fn label_position_fixture_matches() {
    assert_fixture_matches("label_position");
}

#[test]
fn label_class_fixture_matches() {
    assert_fixture_matches("label_class");
}

#[test]
fn layer_group_fixture_matches() {
    assert_fixture_matches("layer_group");
}

#[test]
fn expression_ops_fixture_matches() {
    assert_fixture_matches("expression_ops");
}

#[test]
fn classitem_expression_fixture_matches() {
    assert_fixture_matches("classitem_expression");
}

#[test]
fn layer_filter_fixture_matches() {
    assert_fixture_matches("layer_filter");
}

#[test]
fn layer_filter_and_subquery_fixture_matches() {
    assert_fixture_matches("layer_filter_and_subquery");
}

#[test]
fn geomtransform_fixture_matches() {
    assert_fixture_matches("geomtransform");
}

#[test]
fn service_metadata_fixture_matches() {
    assert_fixture_matches("service_metadata");
}

#[test]
fn layer_metadata_fixture_matches() {
    assert_fixture_matches("layer_metadata");
}

#[test]
fn postgis_connection_lifts_to_source_dsn() {
    assert_fixture_matches("postgis_connection");
}

#[test]
fn ogr_s3_fixture_matches() {
    assert_fixture_matches("ogr_s3");
}

#[test]
fn ogr_local_fixture_matches() {
    assert_fixture_matches("ogr_local");
}

#[test]
fn ogr_vsicurl_fixture_matches() {
    assert_fixture_matches("ogr_vsicurl");
}

#[test]
fn multi_pass_fixture_matches() {
    assert_fixture_matches("multi_pass");
}

#[test]
fn min_feature_size_fixture_matches() {
    assert_fixture_matches("min_feature_size");
}

#[test]
fn attribute_driven_fixture_matches() {
    assert_fixture_matches("attribute_driven");
}

#[test]
fn composite_opacity_fixture_matches() {
    assert_fixture_matches("composite_opacity");
}

#[test]
fn fontset_alias_resolves_to_family_name() {
    assert_fixture_matches("fontset");
}

#[test]
fn template_fixture_matches() {
    assert_fixture_matches("template");
}

#[test]
fn outputformat_fixture_matches() {
    assert_fixture_matches("outputformat");
}

#[test]
fn feature_inside_layer_fixture_matches() {
    assert_fixture_matches("feature_inside_layer");
}

#[test]
fn feature_with_inline_points_fixture_matches() {
    assert_fixture_matches("feature_with_inline_points");
}

#[test]
fn multi_pass_does_not_emit_collapse_warning() {
    // the legacy importer collapsed multi-STYLE classes into one fill+stroke
    // and warned per occurrence. multi-pass attachments now preserve order
    // verbatim, so the warning should be gone.
    let out = Command::new(bin_path())
        .arg(fixture_dir().join("multi_pass.map"))
        .output()
        .expect("run binary");
    assert!(out.status.success(), "non-strict run should succeed");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("collapsed multi-pass"),
        "should not emit the legacy collapse warning; stderr={stderr}",
    );
}

#[test]
fn source_id_overrides_replace_defaults_in_emitted_output() {
    // ogr_local has both postgis and vectorfile layers, so the emitter takes
    // the multi-source path that names each binding explicitly.
    let out = Command::new(bin_path())
        .arg(fixture_dir().join("ogr_local.map"))
        .arg("--postgis-source-id")
        .arg("postgres_primary")
        .arg("--vectorfile-source-id")
        .arg("files_primary")
        .output()
        .expect("run binary");
    assert!(
        out.status.success(),
        "non-strict run should succeed; stderr={}",
        String::from_utf8_lossy(&out.stderr),
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8");
    assert!(
        stdout.contains("source: \"files_primary\""),
        "expected vectorfile binding to use overridden id; stdout=\n{stdout}",
    );
    assert!(
        !stdout.contains("source: \"ogr\"") && !stdout.contains("source: \"pg\""),
        "expected no default `pg`/`ogr` bindings after override; stdout=\n{stdout}",
    );
}

#[test]
fn empty_source_id_override_is_rejected() {
    let out = Command::new(bin_path())
        .arg(fixture_dir().join("minimal.map"))
        .arg("--postgis-source-id")
        .arg("   ")
        .output()
        .expect("run binary");
    assert!(!out.status.success(), "empty id override must fail");
}

#[test]
fn strict_exits_two_on_unsupported() {
    let out = Command::new(bin_path())
        .arg("--strict")
        .arg(fixture_dir().join("strict.map"))
        .output()
        .expect("run binary");
    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit 2 in strict mode (fixture has CLUSTER); got {:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr),
    );
}
