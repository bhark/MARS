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

    /// fold `other` into `self`, aligning by `le`. used to collapse a
    /// per-case histogram series into a stage-only aggregate.
    fn merge(&mut self, other: &StageHist) {
        if other.count == 0 {
            return;
        }
        if self.buckets.is_empty() {
            self.buckets = other.buckets.clone();
        } else {
            let mut map: BTreeMap<u64, u64> = self.buckets.iter().map(|(le, c)| (le.to_bits(), *c)).collect();
            for (le, c) in &other.buckets {
                *map.entry(le.to_bits()).or_insert(0) += c;
            }
            self.buckets = map
                .into_iter()
                .map(|(le_bits, c)| (f64::from_bits(le_bits), c))
                .collect();
            self.buckets
                .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        }
        self.sum += other.sum;
        self.count += other.count;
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
    // (stage, case) -> hist. case is "" when the bench feature is off (no
    // case label) or "default" when scoping was missed.
    by_case: BTreeMap<(String, String), StageHist>,
    // pre-aggregated per-stage view, summed across cases. drives the
    // case-agnostic summary table + stage_summary() lookup.
    stages: BTreeMap<String, StageHist>,
}

pub(crate) fn compute_breakdown(baseline_text: &str, final_text: &str) -> Result<Breakdown> {
    let baseline = parse_stages(baseline_text).context("parse baseline metrics")?;
    let final_ = parse_stages(final_text).context("parse final metrics")?;
    let mut by_case: BTreeMap<(String, String), StageHist> = BTreeMap::new();
    for (key, hist) in &final_ {
        let base = baseline.get(key).cloned().unwrap_or_default();
        let delta = hist.sub(&base);
        if delta.count == 0 {
            continue;
        }
        by_case.insert(key.clone(), delta);
    }
    // collapse cases into a per-stage aggregate so case-agnostic callers
    // (concurrency CSV, summary table) keep their existing shape.
    let mut stages: BTreeMap<String, StageHist> = BTreeMap::new();
    for ((stage, _case), hist) in &by_case {
        let agg = stages.entry(stage.clone()).or_default();
        agg.merge(hist);
    }
    Ok(Breakdown { by_case, stages })
}

fn parse_stages(text: &str) -> Result<BTreeMap<(String, String), StageHist>> {
    let mut entries: BTreeMap<(String, String), StageHist> = BTreeMap::new();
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

        let (kind, stage, case, le) = match classify(name_full) {
            Some(c) => c,
            None => continue,
        };

        let entry = entries.entry((stage.to_owned(), case.to_owned())).or_default();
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
    for hist in entries.values_mut() {
        hist.buckets
            .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
    Ok(entries)
}

enum Kind {
    Bucket,
    Sum,
    Count,
}

/// pull `(kind, stage_label, case_label, le_label)` out of a `mars_render_stage_seconds*{...}` line.
/// returns None for any other metric. case is `""` when the line carries no
/// `case=` label (bench feature off in mars-observability).
fn classify(name_full: &str) -> Option<(Kind, &str, &str, Option<&str>)> {
    let (head, labels) = match name_full.split_once('{') {
        Some((h, rest)) => (h, rest.strip_suffix('}').unwrap_or(rest)),
        None => (name_full, ""),
    };
    let kind = if let Some(_n) = head.strip_prefix(METRIC).and_then(|s| s.strip_prefix("_bucket")) {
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

    // labels look like: stage="parse",case="water",le="0.0001"
    let mut stage = None;
    let mut case = "";
    let mut le = None;
    for kv in labels.split(',') {
        let (k, v) = kv.split_once('=')?;
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "stage" => stage = Some(v),
            "case" => case = v,
            "le" => le = Some(v),
            _ => {}
        }
    }
    Some((kind, stage?, case, le))
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub(crate) struct StageSummary {
    pub(crate) count: u64,
    pub(crate) mean_ms: f64,
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) p99_ms: f64,
}

impl StageSummary {
    fn from_hist(hist: &StageHist) -> Self {
        Self {
            count: hist.count,
            mean_ms: hist.mean_seconds() * 1000.0,
            p50_ms: hist.quantile(0.50) * 1000.0,
            p95_ms: hist.quantile(0.95) * 1000.0,
            p99_ms: hist.quantile(0.99) * 1000.0,
        }
    }
}

impl Breakdown {
    pub(crate) fn stage_summary(&self, stage: &str) -> StageSummary {
        match self.stages.get(stage) {
            Some(hist) => StageSummary::from_hist(hist),
            None => StageSummary::default(),
        }
    }

    /// per-case summaries for `stage`. case keys are the strings supplied by
    /// the bench harness via [`mars_observability::bench_case::scope`].
    pub(crate) fn case_summaries(&self, stage: &str) -> BTreeMap<String, StageSummary> {
        self.by_case
            .iter()
            .filter(|((s, case), _)| s == stage && !case.is_empty() && case != "default")
            .map(|((_, case), hist)| (case.clone(), StageSummary::from_hist(hist)))
            .collect()
    }

    pub(crate) fn write_csv(&self, path: &Path) -> Result<()> {
        let mut s = String::from("stage,case,count,sum_seconds,mean_ms,p50_ms,p95_ms,p99_ms\n");
        // emit canonical stages in render-pipeline order for human-friendly
        // reading; unknown stages append alphabetically. for each stage,
        // emit the aggregate (case="") row first, then the per-case rows in
        // sorted order so diffs against a prior run line up.
        let order: &[&str] = &[
            mars_observability::render_stage::PARSE,
            mars_observability::render_stage::FETCH,
            mars_observability::render_stage::DECODE,
            mars_observability::render_stage::COLLIDE,
            mars_observability::render_stage::PAINT,
            mars_observability::render_stage::ENCODE,
            mars_observability::render_stage::RENDER_TOTAL,
        ];
        let mut seen_stages = std::collections::BTreeSet::new();
        for stage in order {
            if let Some(hist) = self.stages.get(*stage) {
                self.writeln_stage_block(&mut s, stage, hist)?;
                seen_stages.insert((*stage).to_owned());
            }
        }
        for (stage, hist) in &self.stages {
            if !seen_stages.contains(stage) {
                self.writeln_stage_block(&mut s, stage, hist)?;
            }
        }
        std::fs::write(path, s).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }

    fn writeln_stage_block(&self, s: &mut String, stage: &str, agg: &StageHist) -> Result<()> {
        writeln_row(s, stage, "", agg)?;
        for ((s_name, case), hist) in &self.by_case {
            if s_name == stage && !case.is_empty() && case != "default" {
                writeln_row(s, stage, case, hist)?;
            }
        }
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

fn writeln_row(s: &mut String, stage: &str, case: &str, hist: &StageHist) -> Result<()> {
    writeln!(
        s,
        "{},{},{},{:.6},{:.3},{:.3},{:.3},{:.3}",
        stage,
        case,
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
