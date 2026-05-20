//! integration tests: run the built binary against the bundled fixtures.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

fn bin_path() -> PathBuf {
    // CARGO_BIN_EXE_<name> is set by cargo test for the binary target.
    PathBuf::from(env!("CARGO_BIN_EXE_mars-import-mapfile"))
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn assert_fixture_matches(stem: &str) {
    let expected_path = fixture_dir().join(format!("{stem}.expected.yaml"));
    let expected = std::fs::read_to_string(&expected_path).expect("read fixture expected yaml");

    let out = Command::new(bin_path())
        .arg(fixture_dir().join(format!("{stem}.map")))
        .output()
        .expect("run binary");
    assert!(
        out.status.success(),
        "non-strict run should succeed for {stem}; stderr={}",
        String::from_utf8_lossy(&out.stderr),
    );

    let stdout = String::from_utf8(out.stdout).expect("utf8");
    assert_eq!(
        stdout.trim(),
        expected.trim(),
        "stdout does not match {}. To regenerate: cargo run -p mars-import-mapfile -- tests/fixtures/{stem}.map > tests/fixtures/{stem}.expected.yaml",
        expected_path.display(),
    );
}

// .expected.yaml goldens are ported to .expected.cue in phase D.2; the
// per-fixture matchers are #[ignore]'d in this commit and re-enabled cluster-
// by-cluster against the new cue goldens.

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn produces_expected_yaml() {
    assert_fixture_matches("minimal");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn symbols_fixture_matches() {
    assert_fixture_matches("symbols");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn lines_fixture_matches() {
    assert_fixture_matches("lines");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn pattern_fixture_matches() {
    assert_fixture_matches("pattern");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn classitem_fixture_matches() {
    assert_fixture_matches("classitem");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn label_line_fixture_matches() {
    assert_fixture_matches("label_line");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn label_position_fixture_matches() {
    assert_fixture_matches("label_position");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn label_class_fixture_matches() {
    assert_fixture_matches("label_class");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn layer_group_fixture_matches() {
    assert_fixture_matches("layer_group");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn expression_ops_fixture_matches() {
    assert_fixture_matches("expression_ops");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn classitem_expression_fixture_matches() {
    assert_fixture_matches("classitem_expression");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn layer_filter_fixture_matches() {
    assert_fixture_matches("layer_filter");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn layer_filter_and_subquery_fixture_matches() {
    assert_fixture_matches("layer_filter_and_subquery");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn geomtransform_fixture_matches() {
    assert_fixture_matches("geomtransform");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn service_metadata_fixture_matches() {
    assert_fixture_matches("service_metadata");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn layer_metadata_fixture_matches() {
    assert_fixture_matches("layer_metadata");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn postgis_connection_lifts_to_source_dsn() {
    assert_fixture_matches("postgis_connection");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn ogr_s3_fixture_matches() {
    assert_fixture_matches("ogr_s3");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn ogr_local_fixture_matches() {
    assert_fixture_matches("ogr_local");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn ogr_vsicurl_fixture_matches() {
    assert_fixture_matches("ogr_vsicurl");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn multi_pass_fixture_matches() {
    assert_fixture_matches("multi_pass");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn min_feature_size_fixture_matches() {
    assert_fixture_matches("min_feature_size");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn attribute_driven_fixture_matches() {
    assert_fixture_matches("attribute_driven");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn composite_opacity_fixture_matches() {
    assert_fixture_matches("composite_opacity");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn fontset_alias_resolves_to_family_name() {
    assert_fixture_matches("fontset");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn template_fixture_matches() {
    assert_fixture_matches("template");
}

#[test]
#[ignore = "ported to expected.cue in D.2"]
fn outputformat_fixture_matches() {
    assert_fixture_matches("outputformat");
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
