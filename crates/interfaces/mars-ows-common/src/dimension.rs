//! Shared dimension KVP parsing for OGC request surfaces. WMS uses
//! `TIME=` / `ELEVATION=` / `DIM_<name>=`; OGC API (Tiles, Maps) uses bare
//! parameter names like `datetime=` / `elevation=` / per-axis names. Both
//! shapes lower to the same `(DimensionName, DimensionValue)` map so the
//! downstream resolver in each interface crate validates against the
//! manifest exactly once.
//!
//! Errors carry a locator string (`"TIME"`, `"ELEVATION"`, `"DIM_"`, or the
//! raw axis name for OGC) plus the offending value and a reason so callers
//! can map directly into their own structured error variants without
//! losing context.

use std::collections::BTreeMap;

use mars_types::{DimensionName, DimensionValue};

use crate::parse::Kvp;

/// Failure modes when lowering a KVP into a typed `DimensionValue`. carries
/// locator + raw value + reason so interface crates can construct their own
/// `InvalidDimensionValue { name, value, reason }` shape directly.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
#[error("invalid dimension value for `{name}`: '{value}' ({reason})")]
pub struct DimensionParseError {
    /// locator for client-facing diagnostics. for WMS this is the literal
    /// KVP token (`TIME`, `ELEVATION`, `DIM_`); for OGC API it's the axis
    /// name as it appears on the wire.
    pub name: String,
    /// raw value that failed to parse.
    pub value: String,
    /// human-readable reason.
    pub reason: String,
}

impl DimensionParseError {
    fn new(name: impl Into<String>, value: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            reason: reason.into(),
        }
    }
}

/// Lower a single raw KVP value to a typed `DimensionValue`. dispatches on
/// `name`: `Time` parses via `mars_config::parse_iso8601_to_ms`, `Elevation`
/// expects a finite f64 (NaN rejected), `Custom` passes through as text.
///
/// `locator` is the public-facing token surfaced in errors (`"TIME"`,
/// `"ELEVATION"`, `"DIM_"`, or the OGC axis name).
pub fn parse_dimension_scalar<E>(name: &DimensionName, raw: &str, locator: &str) -> Result<DimensionValue, E>
where
    E: From<DimensionParseError>,
{
    match name {
        DimensionName::Time => mars_config::parse_iso8601_to_ms(raw)
            .map(DimensionValue::Instant)
            .map_err(|e| DimensionParseError::new(locator, raw, e.to_string()).into()),
        DimensionName::Elevation => {
            let v: f64 = raw
                .parse()
                .map_err(|e: std::num::ParseFloatError| DimensionParseError::new(locator, raw, e.to_string()))?;
            DimensionValue::number(v).map_err(|e| DimensionParseError::new(locator, raw, e.to_string()).into())
        }
        DimensionName::Custom(_) => Ok(DimensionValue::Text(raw.to_owned())),
    }
}

/// Lower a WMS-flavoured KVP map. recognises `time` / `elevation` /
/// `dim_<name>` keys (already lowercased by `parse_kvp`); everything else
/// is ignored. empty values are skipped (treated as absent), matching the
/// behaviour the per-protocol parsers shipped before consolidation.
///
/// Time accepts a single ISO 8601 instant only - range and interval forms
/// surface as `DimensionParseError` when supplied with an unparseable shape.
pub fn parse_wms_dimensions<E>(kvp: &Kvp) -> Result<BTreeMap<DimensionName, DimensionValue>, E>
where
    E: From<DimensionParseError>,
{
    let mut out = BTreeMap::new();
    for (key, raw) in kvp {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (name, locator) = if key == "time" {
            (DimensionName::Time, "TIME".to_owned())
        } else if key == "elevation" {
            (DimensionName::Elevation, "ELEVATION".to_owned())
        } else if let Some(suffix) = key.strip_prefix("dim_") {
            if suffix.is_empty() {
                return Err(
                    DimensionParseError::new("DIM_", raw, "DIM_ prefix requires a non-empty name").into(),
                );
            }
            (DimensionName::Custom(suffix.to_owned()), "DIM".to_owned())
        } else {
            continue;
        };
        let value = parse_dimension_scalar::<E>(&name, raw, &locator)?;
        out.insert(name, value);
    }
    Ok(out)
}

/// Lower an OGC API KVP map (Tiles, Maps). recognises `datetime` as Time and
/// `elevation` as Elevation; every other key not present in `reserved` lands
/// as `Custom`. empty values are skipped (treated as absent).
///
/// `reserved` is the protocol's own first-class param allowlist (`bbox`,
/// `crs`, `width`, `height`, `f`, `transparent`, `bgcolor`, `subset`, ...).
/// callers pass their own list so the helper stays agnostic of which OGC API
/// family it serves.
pub fn parse_ogc_dimensions<E>(kvp: &Kvp, reserved: &[&str]) -> Result<BTreeMap<DimensionName, DimensionValue>, E>
where
    E: From<DimensionParseError>,
{
    let mut out = BTreeMap::new();
    for (key, raw) in kvp {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        if reserved.iter().any(|r| r.eq_ignore_ascii_case(key)) {
            continue;
        }
        let (name, locator) = if key == "datetime" {
            (DimensionName::Time, "datetime".to_owned())
        } else if key == "elevation" {
            (DimensionName::Elevation, "elevation".to_owned())
        } else {
            (DimensionName::Custom(key.clone()), key.clone())
        };
        let value = parse_dimension_scalar::<E>(&name, raw, &locator)?;
        out.insert(name, value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
