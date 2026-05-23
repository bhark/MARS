//! Manifest-derived extent shapes per OGC API - Common Part 2. Builds
//! `TemporalExtent` / `DimensionExtent` values directly from the manifest's
//! observed bucket sets so every protocol family surfaces identical extents
//! on `/collections{,/id}` documents.

use std::collections::{BTreeMap, BTreeSet};

use mars_types::{DimensionName, DimensionValue, LayerDimensionMetadata};
use serde_json::Value;

use crate::dto::collections::{DimensionExtent, TemporalExtent};

/// OGC API - Common Part 2 default temporal reference system URI: ISO 8601
/// Gregorian UTC. emitted as `trs` when we publish a temporal extent so
/// clients can disambiguate from non-default TRSes once they appear.
pub const TRS_ISO8601_GREGORIAN_UTC: &str = "http://www.opengis.net/def/uom/ISO-8601/0/Gregorian";

/// Build a `TemporalExtent` from the manifest's observed time buckets. emits
/// `None` when the layer has no `Time` dimension declared or the bucket set
/// is empty (a fresh deploy that hasn't produced any instants yet).
#[must_use]
pub fn derive_temporal_extent(meta: &LayerDimensionMetadata) -> Option<TemporalExtent> {
    let buckets = meta.available_buckets.get(&DimensionName::Time)?;
    let mut min_ms: Option<i64> = None;
    let mut max_ms: Option<i64> = None;
    for v in buckets {
        if let DimensionValue::Instant(ms) = v {
            min_ms = Some(min_ms.map_or(*ms, |m| m.min(*ms)));
            max_ms = Some(max_ms.map_or(*ms, |m| m.max(*ms)));
        }
    }
    let min = min_ms?;
    let max = max_ms?;
    Some(TemporalExtent {
        interval: vec![[
            Some(mars_config::format_ms_as_iso8601(min)),
            Some(mars_config::format_ms_as_iso8601(max)),
        ]],
        trs: Some(TRS_ISO8601_GREGORIAN_UTC.to_owned()),
    })
}

/// Build the custom-axis extent map from the manifest's observed buckets.
/// `Elevation` (numeric) emits as a closed interval. `Custom(name)` emits as
/// an enumerated `values` list (text) or an interval (numeric). axes with
/// empty bucket sets are omitted entirely. `Time` is skipped here - it
/// surfaces via [`derive_temporal_extent`] on the dedicated `TemporalExtent`.
#[must_use]
pub fn derive_custom_extents(meta: &LayerDimensionMetadata) -> BTreeMap<String, DimensionExtent> {
    let mut out = BTreeMap::new();
    for (name, buckets) in &meta.available_buckets {
        if buckets.is_empty() {
            continue;
        }
        let (key, ext) = match name {
            DimensionName::Time => continue,
            DimensionName::Elevation => ("elevation".to_owned(), numeric_interval_extent(buckets)),
            DimensionName::Custom(n) => (n.clone(), dynamic_extent(buckets)),
        };
        if ext.interval.is_some() || ext.values.is_some() {
            out.insert(key, ext);
        }
    }
    out
}

/// emit a closed numeric interval for a bucket set known to be numeric.
/// non-numeric variants are skipped silently and yield an empty extent when
/// no numeric value is present.
#[must_use]
pub fn numeric_interval_extent(buckets: &BTreeSet<DimensionValue>) -> DimensionExtent {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut any = false;
    for v in buckets {
        if let DimensionValue::Number(n) = v {
            any = true;
            if *n < min {
                min = *n;
            }
            if *n > max {
                max = *n;
            }
        }
    }
    if !any {
        return DimensionExtent {
            interval: None,
            values: None,
            reference: None,
        };
    }
    DimensionExtent {
        interval: Some([Some(min.to_string()), Some(max.to_string())]),
        values: None,
        reference: None,
    }
}

/// pick the right shape for a custom axis: numeric -> interval; text/mixed
/// -> enumerated values. preserves bucket iteration order (BTreeSet is sorted).
#[must_use]
pub fn dynamic_extent(buckets: &BTreeSet<DimensionValue>) -> DimensionExtent {
    let all_numeric = buckets.iter().all(|v| matches!(v, DimensionValue::Number(_)));
    if all_numeric {
        return numeric_interval_extent(buckets);
    }
    let values: Vec<Value> = buckets
        .iter()
        .map(|v| match v {
            DimensionValue::Instant(ms) => Value::String(mars_config::format_ms_as_iso8601(*ms)),
            DimensionValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
            DimensionValue::Text(s) => Value::String(s.clone()),
        })
        .collect();
    DimensionExtent {
        interval: None,
        values: Some(values),
        reference: None,
    }
}
