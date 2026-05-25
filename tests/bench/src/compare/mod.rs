//! perf CI gate: diff two `mars-bench` summary.json files and fail when
//! `stages.render_total.aggregate.p95_ms` regresses beyond `--threshold`.
//!
//! the gate is scoped to one metric on purpose: per-stage / per-case rows
//! are noisy on shared CI runners, and a broader gate devolves into
//! whack-a-mole. paint + encode movements are logged for context only.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

#[derive(clap::Args, Debug)]
pub(crate) struct CompareArgs {
    /// baseline summary.json (e.g. captured from `main`).
    #[arg(long)]
    pub(crate) baseline: PathBuf,
    /// current summary.json under test.
    #[arg(long)]
    pub(crate) current: PathBuf,
    /// max allowed regression as a fraction (default 0.10 = 10%).
    #[arg(long, default_value_t = 0.10)]
    pub(crate) threshold: f64,
}

/// outcome of a compare run. mirrors the .py exit-code contract:
/// `Pass=0`, `Regression=1`, `Invalid=2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pass,
    Regression,
    Invalid,
}

impl Outcome {
    pub(crate) fn exit_code(self) -> i32 {
        match self {
            Outcome::Pass => 0,
            Outcome::Regression => 1,
            Outcome::Invalid => 2,
        }
    }
}

/// run the comparator end-to-end, writing context to `err`. file-level
/// failures (missing file, bad JSON, missing metric) yield `Invalid`;
/// the regression check itself yields `Pass` or `Regression`.
pub(crate) fn run(args: &CompareArgs, mut err: impl std::io::Write) -> Outcome {
    let baseline = match load_summary(&args.baseline) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "compare-bench-summary: {e}");
            return Outcome::Invalid;
        }
    };
    let current = match load_summary(&args.current) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "compare-bench-summary: {e}");
            return Outcome::Invalid;
        }
    };
    let b_p95 = match render_total_p95(&baseline) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "compare-bench-summary: {e}");
            return Outcome::Invalid;
        }
    };
    let c_p95 = match render_total_p95(&current) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "compare-bench-summary: {e}");
            return Outcome::Invalid;
        }
    };

    if b_p95 <= 0.0 {
        let _ = writeln!(
            err,
            "compare-bench-summary: baseline render_total_p95={b_p95} <= 0; treating as no-op pass"
        );
        return Outcome::Pass;
    }

    let delta = c_p95 - b_p95;
    let rel = delta / b_p95;
    let sign = if delta >= 0.0 { "+" } else { "" };

    let _ = writeln!(
        err,
        "render_total p95: baseline={} current={} delta={sign}{} ({sign}{:.2}%)",
        fmt_ms(b_p95),
        fmt_ms(c_p95),
        fmt_ms(delta),
        rel * 100.0,
    );

    for stage in ["paint", "encode"] {
        if let (Some(b_v), Some(c_v)) = (stage_p95(&baseline, stage), stage_p95(&current, stage))
            && b_v > 0.0
        {
            let d = c_v - b_v;
            let r = d / b_v;
            let s = if d >= 0.0 { "+" } else { "" };
            let _ = writeln!(
                err,
                "  {stage:>12} p95: baseline={} current={} delta={s}{} ({s}{:.2}%)",
                fmt_ms(b_v),
                fmt_ms(c_v),
                fmt_ms(d),
                r * 100.0,
            );
        }
    }

    if rel > args.threshold {
        let _ = writeln!(
            err,
            "compare-bench-summary: REGRESSION {:.2}% exceeds threshold {:.2}%",
            rel * 100.0,
            args.threshold * 100.0,
        );
        Outcome::Regression
    } else {
        Outcome::Pass
    }
}

fn load_summary(path: &Path) -> Result<Value> {
    if !path.is_file() {
        return Err(anyhow::anyhow!("{} does not exist", path.display()));
    }
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    serde_json::from_str(&text).with_context(|| path.display().to_string())
}

fn render_total_p95(summary: &Value) -> Result<f64> {
    summary
        .pointer("/stages/render_total/aggregate/p95_ms")
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow::anyhow!("missing stages.render_total.aggregate.p95_ms"))
}

fn stage_p95(summary: &Value, stage: &str) -> Option<f64> {
    summary
        .pointer(&format!("/stages/{stage}/aggregate/p95_ms"))
        .and_then(Value::as_f64)
}

fn fmt_ms(v: f64) -> String {
    format!("{v:.3}ms")
}

#[cfg(test)]
mod tests;
