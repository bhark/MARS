//! per-layer dimension declarations. each `LayerDimension` declares one
//! axis (time, elevation, or a custom DIM_*) the layer's pages are
//! partitioned along. the wire shape is verbose-but-typed so authors can't
//! accidentally smuggle malformed durations or NaN defaults past the parser.

use mars_types::{
    BucketProjection, DimensionDeclaration, DimensionName, DimensionSpec, DimensionTuple, DimensionTupleError,
    DimensionValue, NumericStep, ResolveMode as RuntimeResolveMode,
};
use serde::{Deserialize, Serialize};

use crate::ConfigError;

/// declarations of dimensions a layer's pages are partitioned along. each
/// entry projects one source attribute, buckets it, and exposes it through
/// WMS as a `<Dimension>` element + KVP parameter. dimension-free layers
/// leave the vec empty.
pub type LayerDimensions = Vec<LayerDimension>;

/// one dimension declaration. `name` identifies the WMS axis (`TIME`,
/// `ELEVATION`, or `DIM_<name>`); `field` is the source-side attribute the
/// compiler buckets rows on; `bucket` is the partitioning rule; `default` is
/// the value the runtime falls back to when the WMS request omits the
/// dimension; `resolve` controls the floor/exact/nearest pick when the
/// requested value is not a bucket boundary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LayerDimension {
    /// dimension name. `time`, `elevation`, or `custom: <name>` for DIM_*.
    pub name: LayerDimensionName,
    /// source attribute the compiler buckets rows on. must appear in the
    /// binding's `attributes` list or be an alias the source can project.
    pub field: String,
    /// optional `units=` override surfaced through capabilities. when
    /// omitted, defaults match the dimension kind: `ISO8601` for time, `m`
    /// for elevation, empty string for custom.
    #[serde(default)]
    pub unit: Option<String>,
    /// default value the runtime substitutes when the WMS request omits
    /// this dimension.
    pub default: LayerDimensionValue,
    /// bucket policy. drives the SQL `date_trunc` / numeric step the source
    /// adapter projects per row and the bucket set advertised in
    /// capabilities.
    pub bucket: BucketSpec,
    /// pick policy when the WMS request value lands between bucket
    /// boundaries. defaults to `floor` (matches WMS time conventions).
    #[serde(default)]
    pub resolve: ResolveMode,
}

impl LayerDimension {
    /// default `units=` advertised in capabilities when the layer config
    /// leaves `unit` unset. `ISO8601` for time, `m` for elevation, empty
    /// for custom (custom dimensions are opaque - operators set their own).
    fn default_unit(&self) -> &'static str {
        match self.name {
            LayerDimensionName::Time => "ISO8601",
            LayerDimensionName::Elevation => "m",
            LayerDimensionName::Custom(_) => "",
        }
    }

    /// resolved unit string, applying [`Self::default_unit`] when the
    /// config leaves `unit` unset.
    #[must_use]
    pub fn resolved_unit(&self) -> String {
        self.unit.clone().unwrap_or_else(|| self.default_unit().to_string())
    }

    /// lower to the manifest-side `DimensionDeclaration` consumed by the
    /// runtime and WMS capabilities.
    pub fn to_declaration(&self) -> Result<DimensionDeclaration, ConfigError> {
        Ok(DimensionDeclaration {
            name: self.name.to_runtime(),
            unit: self.resolved_unit(),
            default: self.default.to_runtime()?,
            resolve: self.resolve.to_runtime(),
        })
    }

    /// lower to the port-side `DimensionSpec` consumed by the source
    /// adapter when projecting bucketed columns.
    pub fn to_spec(&self) -> Result<DimensionSpec, ConfigError> {
        Ok(DimensionSpec {
            name: self.name.to_runtime(),
            field: self.field.clone(),
            bucket: self.bucket.to_projection()?,
        })
    }
}

impl BucketSpec {
    /// lower to the port-side `BucketProjection`. surfaces invalid bucket
    /// shapes (non-finite step, malformed duration) as typed config errors.
    pub fn to_projection(&self) -> Result<BucketProjection, ConfigError> {
        match self {
            Self::None => Ok(BucketProjection::None),
            Self::Iso8601 { duration } => {
                let secs = parse_iso8601_duration_secs(duration)
                    .map_err(|e| ConfigError::Invalid(format!("invalid iso8601 bucket duration '{duration}': {e}")))?;
                Ok(BucketProjection::TimeBucketSecs(secs))
            }
            Self::Step { step } => {
                let step = NumericStep::new(*step).map_err(|e| ConfigError::Invalid(e.to_string()))?;
                Ok(BucketProjection::NumericStep(step))
            }
        }
    }
}

impl ResolveMode {
    /// lower to the runtime `ResolveMode` consumed by the dimension-aware
    /// page picker.
    #[must_use]
    pub fn to_runtime(self) -> RuntimeResolveMode {
        match self {
            Self::Exact => RuntimeResolveMode::Exact,
            Self::Floor => RuntimeResolveMode::Floor,
            Self::Nearest => RuntimeResolveMode::Nearest,
        }
    }
}

/// wire form of [`DimensionName`]. authors write `name: time` (or
/// `elevation` / `custom: <name>`); the parser maps to the typed domain
/// enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LayerDimensionName {
    Time,
    Elevation,
    /// custom DIM_* name. the inner string is lowercased before reaching
    /// the WMS surface.
    Custom(String),
}

impl LayerDimensionName {
    #[must_use]
    pub fn to_runtime(&self) -> DimensionName {
        match self {
            Self::Time => DimensionName::Time,
            Self::Elevation => DimensionName::Elevation,
            Self::Custom(s) => DimensionName::Custom(s.to_ascii_lowercase()),
        }
    }
}

/// wire form of [`DimensionValue`]. tagged so the parser steers strings vs
/// numbers vs instants explicitly - YAML's loose typing would otherwise
/// guess wrong on borderline tokens (e.g. `2026-05-23T14:00:00Z` parsed as
/// a string is fine but `0` could be an instant or a number).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LayerDimensionValue {
    /// ISO8601 instant (e.g. `2026-05-23T14:00:00Z`). the parser converts
    /// to UTC milliseconds since the unix epoch at validation time.
    Instant(String),
    /// finite f64.
    Number(f64),
    /// opaque string token.
    Text(String),
}

impl LayerDimensionValue {
    /// resolve to the runtime `DimensionValue`. instants parse via
    /// [`parse_iso8601_to_ms`]; numbers are validated to be finite (NaN
    /// rejected).
    pub fn to_runtime(&self) -> Result<DimensionValue, ConfigError> {
        match self {
            Self::Instant(s) => {
                let ms = parse_iso8601_to_ms(s)?;
                Ok(DimensionValue::Instant(ms))
            }
            Self::Number(v) => DimensionValue::number(*v).map_err(|e| ConfigError::Invalid(e.to_string())),
            Self::Text(s) => Ok(DimensionValue::Text(s.clone())),
        }
    }
}

/// bucket policy for a dimension. each policy projects to a SQL bucket
/// expression in the source adapter and to a per-bucket page-set in the
/// compiler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum BucketSpec {
    /// no bucketing: each distinct value spawns its own page-set. only
    /// safe when the source domain is small (categorical dimensions, low-
    /// cardinality custom DIM_*).
    None,
    /// ISO 8601 duration (e.g. `PT1H`, `P1D`). only valid on time
    /// dimensions. parsed by [`parse_iso8601_duration_secs`]; months/years
    /// are flattened to 30/365 days respectively, matching the WMS bucket
    /// use case (authors of `PT15M` and `P1D` don't want calendar
    /// arithmetic).
    Iso8601 {
        /// duration string. validated at config-load time.
        duration: String,
    },
    /// fixed numeric step. valid on elevation + custom-numeric dimensions.
    /// rows are bucketed to `floor(value / step) * step`.
    Step {
        /// finite, > 0.
        step: f64,
    },
}

impl BucketSpec {
    /// resolve to the bucket bytes used downstream: seconds for time,
    /// step for number, no encoding for `None`. surfaces parse errors at
    /// config-validation time.
    pub fn validate(&self) -> Result<(), ConfigError> {
        match self {
            Self::None => Ok(()),
            Self::Iso8601 { duration } => {
                parse_iso8601_duration_secs(duration)
                    .map_err(|e| ConfigError::Invalid(format!("invalid iso8601 bucket duration '{duration}': {e}")))?;
                Ok(())
            }
            Self::Step { step } => {
                if !step.is_finite() || *step <= 0.0 {
                    return Err(ConfigError::Invalid(format!(
                        "bucket step must be a finite positive number; got {step}"
                    )));
                }
                Ok(())
            }
        }
    }

    /// bucket size in seconds for time dimensions. returns `None` for
    /// non-time buckets or unparseable durations (callers should have
    /// already gone through `validate`).
    #[must_use]
    pub fn time_bucket_secs(&self) -> Option<i64> {
        match self {
            Self::Iso8601 { duration } => parse_iso8601_duration_secs(duration).ok(),
            _ => None,
        }
    }
}

/// minimal iso 8601 duration parser. accepts `P[nY][nM][nD][T[nH][nM][nS]]`
/// where each `n` is an unsigned integer. months/years are 30/365 days for
/// the bucketing purposes here - the WMS time-bucket use case calls for
/// `PT1H` / `PT15M` / `P1D` style durations where exact calendar arithmetic
/// is not what authors want. fractional units are rejected (no need yet;
/// can land when an author actually wants them).
pub fn parse_iso8601_duration_secs(s: &str) -> Result<i64, String> {
    let Some(rest) = s.strip_prefix('P') else {
        return Err(format!("'{s}' missing leading 'P'"));
    };
    if rest.is_empty() {
        return Err(format!("'{s}' has no component after 'P'"));
    }
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (rest, None),
    };
    let mut secs: i64 = 0;
    if !date_part.is_empty() {
        let mut buf = String::new();
        for c in date_part.chars() {
            if c.is_ascii_digit() {
                buf.push(c);
                continue;
            }
            let n: i64 = buf.parse().map_err(|e| format!("expected integer before '{c}': {e}"))?;
            buf.clear();
            let mult = match c {
                'Y' => 365 * 86_400,
                'M' => 30 * 86_400,
                'D' => 86_400,
                'W' => 7 * 86_400,
                _ => return Err(format!("unknown date unit '{c}'")),
            };
            secs = secs.saturating_add(n.saturating_mul(mult));
        }
        if !buf.is_empty() {
            return Err(format!("trailing digits '{buf}' in date part"));
        }
    }
    if let Some(t) = time_part {
        if t.is_empty() {
            return Err(format!("'{s}' has empty time part after 'T'"));
        }
        let mut buf = String::new();
        for c in t.chars() {
            if c.is_ascii_digit() {
                buf.push(c);
                continue;
            }
            let n: i64 = buf.parse().map_err(|e| format!("expected integer before '{c}': {e}"))?;
            buf.clear();
            let mult = match c {
                'H' => 3_600,
                'M' => 60,
                'S' => 1,
                _ => return Err(format!("unknown time unit '{c}'")),
            };
            secs = secs.saturating_add(n.saturating_mul(mult));
        }
        if !buf.is_empty() {
            return Err(format!("trailing digits '{buf}' in time part"));
        }
    }
    if secs <= 0 {
        return Err(format!("'{s}' resolves to zero or negative seconds"));
    }
    Ok(secs)
}

/// pick policy for a dimension request whose value lies between buckets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ResolveMode {
    /// only an exact bucket boundary is accepted. anything else is a
    /// typed `InvalidDimensionValue` error.
    Exact,
    /// snap to the highest bucket <= the requested value. default for
    /// time; matches WMS conventions ("latest snapshot before t").
    #[default]
    Floor,
    /// snap to the nearest bucket (ties round down).
    Nearest,
}

/// parse an ISO 8601 instant string to UTC milliseconds since the unix
/// epoch. handles the common subset used by WMS clients:
/// `YYYY-MM-DDThh:mm:ssZ` and `YYYY-MM-DDThh:mm:ss.sssZ`. anything else is
/// rejected with a typed error.
///
/// chrono is intentionally avoided here to keep mars-config's dep graph
/// lean; the subset above covers the WMS use case and the parser stays
/// trivial to audit.
pub fn parse_iso8601_to_ms(s: &str) -> Result<i64, ConfigError> {
    // expected shape: 'YYYY-MM-DDThh:mm:ss[.fff]Z' (UTC only).
    let Some(stripped) = s.strip_suffix('Z') else {
        return Err(ConfigError::Invalid(format!(
            "iso8601 instant '{s}' must end with 'Z' (UTC)"
        )));
    };
    let Some((date_s, time_s)) = stripped.split_once('T') else {
        return Err(ConfigError::Invalid(format!(
            "iso8601 instant '{s}' missing 'T' separator"
        )));
    };
    let dparts: Vec<&str> = date_s.split('-').collect();
    if dparts.len() != 3 {
        return Err(ConfigError::Invalid(format!(
            "iso8601 instant '{s}' date part must be YYYY-MM-DD"
        )));
    }
    let year: i32 = dparts[0]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 year '{}': {e}", dparts[0])))?;
    let month: u32 = dparts[1]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 month '{}': {e}", dparts[1])))?;
    let day: u32 = dparts[2]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 day '{}': {e}", dparts[2])))?;

    let (hms_s, frac_ms) = match time_s.split_once('.') {
        Some((hms, frac)) => {
            // accept 1-3 digit fractional seconds, pad to ms.
            if frac.is_empty() || frac.len() > 3 || !frac.chars().all(|c| c.is_ascii_digit()) {
                return Err(ConfigError::Invalid(format!(
                    "iso8601 fractional seconds '{frac}' must be 1-3 digits"
                )));
            }
            let mut padded = frac.to_owned();
            while padded.len() < 3 {
                padded.push('0');
            }
            let ms: i64 = padded
                .parse()
                .map_err(|e| ConfigError::Invalid(format!("iso8601 ms '{padded}': {e}")))?;
            (hms, ms)
        }
        None => (time_s, 0),
    };
    let tparts: Vec<&str> = hms_s.split(':').collect();
    if tparts.len() != 3 {
        return Err(ConfigError::Invalid(format!(
            "iso8601 instant '{s}' time part must be HH:MM:SS"
        )));
    }
    let hh: u32 = tparts[0]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 hour '{}': {e}", tparts[0])))?;
    let mm: u32 = tparts[1]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 minute '{}': {e}", tparts[1])))?;
    let ss: u32 = tparts[2]
        .parse()
        .map_err(|e| ConfigError::Invalid(format!("iso8601 second '{}': {e}", tparts[2])))?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return Err(ConfigError::Invalid(format!(
            "iso8601 instant '{s}' has out-of-range field"
        )));
    }
    let secs = civil_to_unix_secs(year, month as i32, day as i32, hh as i32, mm as i32, ss as i32);
    Ok(secs * 1000 + frac_ms)
}

/// proleptic-gregorian civil -> unix seconds, after Howard Hinnant's
/// algorithm. handles negative years correctly; no leap-second logic
/// (WMS does not produce them in the wire form).
fn civil_to_unix_secs(y: i32, m: i32, d: i32, hh: i32, mm: i32, ss: i32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64;
    let doy = ((153_i64 * (i64::from(m) + (if m > 2 { -3 } else { 9 })) + 2) / 5) + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = i64::from(era) * 146_097 + doe - 719_468;
    days * 86_400 + i64::from(hh) * 3_600 + i64::from(mm) * 60 + i64::from(ss)
}

/// inverse of [`civil_to_unix_secs`]: proleptic-gregorian unix seconds ->
/// `(year, month, day, hour, minute, second)`. mirrors the same Hinnant
/// algorithm. handles negative inputs via euclid-style division so the
/// time-of-day fields stay non-negative for pre-1970 instants.
fn unix_secs_to_civil(secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y } as i32;
    let hh = (tod / 3_600) as u32;
    let mm = ((tod % 3_600) / 60) as u32;
    let ss = (tod % 60) as u32;
    (y, m, d, hh, mm, ss)
}

/// format a unix-epoch milliseconds value as a canonical ISO 8601 UTC
/// instant (`YYYY-MM-DDThh:mm:ssZ` or `YYYY-MM-DDThh:mm:ss.sssZ` when the
/// sub-second part is non-zero). round-trips [`parse_iso8601_to_ms`] for
/// inputs that fit the WMS subset; pre-1970 instants stay valid via euclid
/// time-of-day math.
#[must_use]
pub fn format_ms_as_iso8601(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let frac = ms.rem_euclid(1000) as u32;
    let (y, mo, d, hh, mm, ss) = unix_secs_to_civil(secs);
    if frac == 0 {
        format!("{y:04}-{mo:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
    } else {
        format!("{y:04}-{mo:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{frac:03}Z")
    }
}

/// build a typed `DimensionTuple` from a sequence of resolved
/// `(LayerDimensionName, DimensionValue)` pairs. surfaces duplicate names
/// as `ConfigError::Invalid`.
pub fn build_dim_tuple(pairs: Vec<(DimensionName, DimensionValue)>) -> Result<DimensionTuple, ConfigError> {
    DimensionTuple::from_pairs(pairs).map_err(|e: DimensionTupleError| ConfigError::Invalid(e.to_string()))
}

#[cfg(test)]
mod tests;
