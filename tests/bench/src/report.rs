//! parse Prometheus text exposition + compute per-stage breakdown.
//!
//! reads two snapshots (baseline taken after warmup, final taken after the
//! sample run), subtracts so warmup observations are excluded, and emits a
//! CSV of stage -> mean / p50 / p95 / p99 in milliseconds. percentiles use
//! the standard `histogram_quantile` linear interpolation: find the bucket
//! whose cumulative count crosses the target rank, then interpolate within
//! it. estimates are coarse but consistent with the same buckets used by
//! prometheus + grafana, so dashboards downstream agree.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

const METRIC: &str = "mars_render_stage_seconds";

#[derive(Debug, Default, Clone)]
struct StageHist {
    // (le, cumulative_count) — `le` includes the `+Inf` bucket as f64::INFINITY.
    buckets: Vec<(f64, u64)>,
    sum: f64,
    count: u64,
}

impl StageHist {
    fn sub(&self, base: &StageHist) -> StageHist {
        // baseline may have fewer buckets if a stage saw no warmup hits; align
        // by le.
        let mut base_map: BTreeMap<u64, u64> = BTreeMap::new();
        for (le, c) in &base.buckets {
            base_map.insert(le.to_bits(), *c);
        }
        let buckets = self
            .buckets
            .iter()
            .map(|(le, c)| {
                let baseline_c = base_map.get(&le.to_bits()).copied().unwrap_or(0);
                (*le, c.saturating_sub(baseline_c))
            })
            .collect();
        StageHist {
            buckets,
            sum: self.sum - base.sum,
            count: self.count.saturating_sub(base.count),
        }
    }

    fn mean_seconds(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum / self.count as f64
        }
    }

    /// histogram_quantile-style linear interpolation. `q` in [0, 1].
    /// returns 0.0 for an empty histogram and the last finite `le` if the
    /// target rank falls in the `+Inf` bucket (matches prometheus).
    fn quantile(&self, q: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let rank = q * self.count as f64;
        // buckets are ordered ascending by `le`. find the first bucket whose
        // cumulative count >= rank. cumulative counts are stored as-is.
        let mut prev_le = 0.0;
        let mut prev_cum = 0u64;
        for (le, cum) in &self.buckets {
            if *cum as f64 >= rank {
                if !le.is_finite() {
                    // target lands in +Inf bucket; pin to the highest finite le
                    // we have, otherwise prometheus convention returns the last
                    // bucket's `le` which is +Inf and useless. our buckets
                    // include 5.0 as the last finite le, so falling here means
                    // a real outlier.
                    return prev_le;
                }
                let bucket_count = (*cum - prev_cum) as f64;
                if bucket_count <= 0.0 {
                    return *le;
                }
                let frac = (rank - prev_cum as f64) / bucket_count;
                return prev_le + frac * (*le - prev_le);
            }
            prev_le = *le;
            prev_cum = *cum;
        }
        prev_le
    }
}

pub(crate) struct Breakdown {
    // ordered by stage name so the CSV column order is stable.
    stages: BTreeMap<String, StageHist>,
}

pub(crate) fn compute_breakdown(baseline_text: &str, final_text: &str) -> Result<Breakdown> {
    let baseline = parse_stages(baseline_text).context("parse baseline metrics")?;
    let final_ = parse_stages(final_text).context("parse final metrics")?;
    let mut stages = BTreeMap::new();
    for (name, hist) in &final_ {
        let base = baseline.get(name).cloned().unwrap_or_default();
        let delta = hist.sub(&base);
        if delta.count == 0 {
            continue;
        }
        stages.insert(name.clone(), delta);
    }
    Ok(Breakdown { stages })
}

fn parse_stages(text: &str) -> Result<BTreeMap<String, StageHist>> {
    let mut stages: BTreeMap<String, StageHist> = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let (name_full, rest) = line
            .split_once(' ')
            .ok_or_else(|| anyhow::anyhow!("malformed metric line: {line}"))?;
        let value: f64 = rest
            .trim()
            .parse()
            .with_context(|| format!("parse metric value: {rest}"))?;

        let (kind, stage, le) = match classify(name_full) {
            Some(c) => c,
            None => continue,
        };

        let entry = stages.entry(stage.to_owned()).or_default();
        match kind {
            Kind::Bucket => {
                let le = le.context("bucket missing le")?;
                let le_f = if le == "+Inf" {
                    f64::INFINITY
                } else {
                    le.parse::<f64>().with_context(|| format!("parse le {le}"))?
                };
                entry.buckets.push((le_f, value as u64));
            }
            Kind::Sum => entry.sum = value,
            Kind::Count => entry.count = value as u64,
        }
    }
    // sort buckets ascending by le; prometheus emits them in order but we
    // tolerate reorderings just in case.
    for hist in stages.values_mut() {
        hist.buckets
            .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
    Ok(stages)
}

enum Kind {
    Bucket,
    Sum,
    Count,
}

/// pull `(kind, stage_label, le_label)` out of a `mars_render_stage_seconds*{...}` line.
/// returns None for any other metric.
fn classify(name_full: &str) -> Option<(Kind, &str, Option<&str>)> {
    let (head, labels) = match name_full.split_once('{') {
        Some((h, rest)) => (h, rest.strip_suffix('}').unwrap_or(rest)),
        None => (name_full, ""),
    };
    let kind = if let Some(_n) = head.strip_prefix(METRIC).and_then(|s| s.strip_prefix("_bucket")) {
        // `_bucket` is the bucket series; `_n` should be empty.
        if !_n.is_empty() {
            return None;
        }
        Kind::Bucket
    } else if head == format!("{METRIC}_sum") {
        Kind::Sum
    } else if head == format!("{METRIC}_count") {
        Kind::Count
    } else {
        return None;
    };

    // labels look like: stage="parse",le="0.0001"
    let mut stage = None;
    let mut le = None;
    for kv in labels.split(',') {
        let (k, v) = kv.split_once('=')?;
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "stage" => stage = Some(v),
            "le" => le = Some(v),
            _ => {}
        }
    }
    Some((kind, stage?, le))
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StageSummary {
    pub(crate) mean_ms: f64,
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) p99_ms: f64,
}

impl Breakdown {
    pub(crate) fn stage_summary(&self, stage: &str) -> StageSummary {
        match self.stages.get(stage) {
            Some(hist) => StageSummary {
                mean_ms: hist.mean_seconds() * 1000.0,
                p50_ms: hist.quantile(0.50) * 1000.0,
                p95_ms: hist.quantile(0.95) * 1000.0,
                p99_ms: hist.quantile(0.99) * 1000.0,
            },
            None => StageSummary::default(),
        }
    }

    pub(crate) fn write_csv(&self, path: &Path) -> Result<()> {
        let mut s = String::from("stage,count,sum_seconds,mean_ms,p50_ms,p95_ms,p99_ms\n");
        // emit canonical stages in render-pipeline order for human-friendly
        // reading; unknown stages append alphabetically.
        let order: &[&str] = &[
            mars_observability::render_stage::PARSE,
            mars_observability::render_stage::FETCH,
            mars_observability::render_stage::DECODE,
            mars_observability::render_stage::COLLIDE,
            mars_observability::render_stage::PAINT,
            mars_observability::render_stage::ENCODE,
            mars_observability::render_stage::RENDER_TOTAL,
        ];
        let mut seen = std::collections::BTreeSet::new();
        for stage in order {
            if let Some(hist) = self.stages.get(*stage) {
                writeln_row(&mut s, stage, hist)?;
                seen.insert((*stage).to_owned());
            }
        }
        for (stage, hist) in &self.stages {
            if !seen.contains(stage) {
                writeln_row(&mut s, stage, hist)?;
            }
        }
        std::fs::write(path, s).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }

    pub(crate) fn summary_table(&self) -> String {
        let mut s = String::from(
            "\nstage                count   mean_ms    p50_ms    p95_ms    p99_ms\n\
             --------------------+-------+---------+---------+---------+---------\n",
        );
        let order: &[&str] = &[
            mars_observability::render_stage::PARSE,
            mars_observability::render_stage::FETCH,
            mars_observability::render_stage::DECODE,
            mars_observability::render_stage::COLLIDE,
            mars_observability::render_stage::PAINT,
            mars_observability::render_stage::ENCODE,
            mars_observability::render_stage::RENDER_TOTAL,
        ];
        let mut seen = std::collections::BTreeSet::new();
        for stage in order {
            if let Some(hist) = self.stages.get(*stage) {
                writeln_summary(&mut s, stage, hist);
                seen.insert((*stage).to_owned());
            }
        }
        for (stage, hist) in &self.stages {
            if !seen.contains(stage) {
                writeln_summary(&mut s, stage, hist);
            }
        }
        s
    }
}

fn writeln_row(s: &mut String, stage: &str, hist: &StageHist) -> Result<()> {
    writeln!(
        s,
        "{},{},{:.6},{:.3},{:.3},{:.3},{:.3}",
        stage,
        hist.count,
        hist.sum,
        hist.mean_seconds() * 1000.0,
        hist.quantile(0.50) * 1000.0,
        hist.quantile(0.95) * 1000.0,
        hist.quantile(0.99) * 1000.0,
    )?;
    Ok(())
}

fn writeln_summary(s: &mut String, stage: &str, hist: &StageHist) {
    let _ = writeln!(
        s,
        "{:<20} {:>6} {:>9.3} {:>9.3} {:>9.3} {:>9.3}",
        stage,
        hist.count,
        hist.mean_seconds() * 1000.0,
        hist.quantile(0.50) * 1000.0,
        hist.quantile(0.95) * 1000.0,
        hist.quantile(0.99) * 1000.0,
    );
}
