use std::path::PathBuf;

use tempfile::TempDir;

use super::{CompareArgs, Outcome, run};

fn write_summary(dir: &TempDir, name: &str, p95: f64) -> PathBuf {
    write_summary_with_extras(dir, name, p95, None, None)
}

fn write_summary_with_extras(
    dir: &TempDir,
    name: &str,
    render_total_p95: f64,
    paint_p95: Option<f64>,
    encode_p95: Option<f64>,
) -> PathBuf {
    let mut stages = serde_json::Map::new();
    stages.insert(
        "render_total".into(),
        serde_json::json!({ "aggregate": { "p95_ms": render_total_p95 } }),
    );
    if let Some(v) = paint_p95 {
        stages.insert("paint".into(), serde_json::json!({ "aggregate": { "p95_ms": v } }));
    }
    if let Some(v) = encode_p95 {
        stages.insert("encode".into(), serde_json::json!({ "aggregate": { "p95_ms": v } }));
    }
    let body = serde_json::json!({ "stages": stages });
    let path = dir.path().join(name);
    std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap()).unwrap();
    path
}

fn args(baseline: PathBuf, current: PathBuf, threshold: f64) -> CompareArgs {
    CompareArgs { baseline, current, threshold }
}

#[test]
fn pass_when_under_threshold() {
    let dir = TempDir::new().unwrap();
    let b = write_summary(&dir, "baseline.json", 100.0);
    // +5% < 10% threshold
    let c = write_summary(&dir, "current.json", 105.0);
    let mut err = Vec::new();
    let outcome = run(&args(b, c, 0.10), &mut err);
    assert_eq!(outcome, Outcome::Pass);
    assert_eq!(outcome.exit_code(), 0);
    let log = String::from_utf8(err).unwrap();
    assert!(log.contains("baseline=100.000ms"));
    assert!(log.contains("current=105.000ms"));
}

#[test]
fn pass_when_improved() {
    let dir = TempDir::new().unwrap();
    let b = write_summary(&dir, "baseline.json", 100.0);
    let c = write_summary(&dir, "current.json", 80.0);
    let outcome = run(&args(b, c, 0.10), std::io::sink());
    assert_eq!(outcome, Outcome::Pass);
}

#[test]
fn pass_exactly_at_threshold() {
    let dir = TempDir::new().unwrap();
    let b = write_summary(&dir, "baseline.json", 100.0);
    // +10% == threshold; .py uses strict `>` so this is a pass.
    let c = write_summary(&dir, "current.json", 110.0);
    let outcome = run(&args(b, c, 0.10), std::io::sink());
    assert_eq!(outcome, Outcome::Pass);
}

#[test]
fn regression_when_over_threshold() {
    let dir = TempDir::new().unwrap();
    let b = write_summary(&dir, "baseline.json", 100.0);
    let c = write_summary(&dir, "current.json", 120.0);
    let mut err = Vec::new();
    let outcome = run(&args(b, c, 0.10), &mut err);
    assert_eq!(outcome, Outcome::Regression);
    assert_eq!(outcome.exit_code(), 1);
    let log = String::from_utf8(err).unwrap();
    assert!(log.contains("REGRESSION"));
    assert!(log.contains("20.00%"));
}

#[test]
fn missing_file_is_invalid() {
    let dir = TempDir::new().unwrap();
    let b = dir.path().join("missing.json");
    let c = write_summary(&dir, "current.json", 100.0);
    let mut err = Vec::new();
    let outcome = run(&args(b, c, 0.10), &mut err);
    assert_eq!(outcome, Outcome::Invalid);
    assert_eq!(outcome.exit_code(), 2);
    assert!(String::from_utf8(err).unwrap().contains("does not exist"));
}

#[test]
fn malformed_json_is_invalid() {
    let dir = TempDir::new().unwrap();
    let b = dir.path().join("bad.json");
    std::fs::write(&b, "{not valid json").unwrap();
    let c = write_summary(&dir, "current.json", 100.0);
    let outcome = run(&args(b, c, 0.10), std::io::sink());
    assert_eq!(outcome, Outcome::Invalid);
}

#[test]
fn missing_metric_is_invalid() {
    let dir = TempDir::new().unwrap();
    let b = dir.path().join("baseline.json");
    std::fs::write(&b, r#"{"stages":{}}"#).unwrap();
    let c = write_summary(&dir, "current.json", 100.0);
    let outcome = run(&args(b, c, 0.10), std::io::sink());
    assert_eq!(outcome, Outcome::Invalid);
}

#[test]
fn zero_baseline_is_pass_with_warning() {
    let dir = TempDir::new().unwrap();
    let b = write_summary(&dir, "baseline.json", 0.0);
    let c = write_summary(&dir, "current.json", 50.0);
    let mut err = Vec::new();
    let outcome = run(&args(b, c, 0.10), &mut err);
    assert_eq!(outcome, Outcome::Pass);
    assert!(String::from_utf8(err).unwrap().contains("treating as no-op pass"));
}

#[test]
fn secondary_stages_logged_but_not_gating() {
    let dir = TempDir::new().unwrap();
    let b = write_summary_with_extras(&dir, "baseline.json", 100.0, Some(40.0), Some(10.0));
    // render_total +5% (pass), paint +50% (informational only)
    let c = write_summary_with_extras(&dir, "current.json", 105.0, Some(60.0), Some(15.0));
    let mut err = Vec::new();
    let outcome = run(&args(b, c, 0.10), &mut err);
    assert_eq!(outcome, Outcome::Pass);
    let log = String::from_utf8(err).unwrap();
    assert!(log.contains("paint p95"));
    assert!(log.contains("encode p95"));
}
