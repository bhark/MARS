//! dimension addressing: typed `(name, value)` pairs that partition page-sets
//! alongside `(binding, level)`. an empty `DimensionTuple` is the identity -
//! dimension-free layers keep byte-identical object-store keys and the same
//! sort + lookup paths they had before.
//!
//! the axis is intentionally lean: time is wall-clock UTC milliseconds,
//! elevation is a finite f64, custom dimensions carry an opaque short string.
//! all three coerce to a stable canonical byte string so two tuples hash
//! identically iff they decode identically.

use core::cmp::Ordering;
use core::fmt;

use serde::{Deserialize, Serialize};

/// canonical dimension name. `Time` and `Elevation` are well-known WMS
/// dimensions; `Custom` carries any other DIM_* name the layer declares.
/// kept as an enum (not a free-form string) so the parse + lookup paths are
/// type-safe and the WMS surface can reject unknown names early.
///
/// serialised as the bare wire-name string (`"time"`, `"elevation"`, or the
/// custom token) so the type is usable as a map key in `BTreeMap` /
/// `HashMap` serde shapes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum DimensionName {
    /// WMS `TIME=`.
    Time,
    /// WMS `ELEVATION=`.
    Elevation,
    /// WMS `DIM_<name>=`. inner string is the suffix after `DIM_`, lowercased.
    Custom(String),
}

impl DimensionName {
    /// wire-form name as it appears in capabilities + KVP parsing: `time`,
    /// `elevation`, or the custom suffix. matches the WMS spec `<Dimension
    /// name=...>` attribute.
    #[must_use]
    pub fn wire_name(&self) -> &str {
        match self {
            Self::Time => "time",
            Self::Elevation => "elevation",
            Self::Custom(n) => n.as_str(),
        }
    }

    /// inverse of [`Self::wire_name`]. `"time"` and `"elevation"` resolve to
    /// the canonical variants; everything else lands as `Custom`. lowercases
    /// the input so the round-trip stays stable.
    #[must_use]
    pub fn from_wire(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "time" => Self::Time,
            "elevation" => Self::Elevation,
            _ => Self::Custom(s.to_ascii_lowercase()),
        }
    }
}

impl fmt::Display for DimensionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

impl Serialize for DimensionName {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(self.wire_name())
    }
}

impl<'de> Deserialize<'de> for DimensionName {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let s = String::deserialize(de)?;
        Ok(Self::from_wire(&s))
    }
}

/// canonical dimension value. each variant carries a representation that
/// supports total `Eq+Ord+Hash` so a `DimensionTuple` is a usable HashMap
/// key and manifest sort key.
///
/// `Instant` is milliseconds since the unix epoch (UTC). this avoids
/// pulling chrono into the workspace and round-trips ISO8601 instants without
/// information loss at the second/millisecond resolution WMS clients need.
///
/// `Number` is bit-pattern-compared via `to_bits` so the type implements
/// `Eq+Ord+Hash`. callers must reject NaN at the trust boundary
/// (`DimensionValue::number`); production paths never see NaN here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum DimensionValue {
    /// ISO8601 instant encoded as milliseconds since the unix epoch (UTC).
    Instant(i64),
    /// finite f64. NaN is rejected at construction.
    Number(f64),
    /// opaque short string (custom-dimension token).
    Text(String),
}

impl DimensionValue {
    /// constructor for `Number` that rejects NaN. callers must use this at
    /// the trust boundary (config parse, WMS parse) so the variant's
    /// `Eq+Ord+Hash` invariants hold downstream.
    pub fn number(v: f64) -> Result<Self, DimensionValueError> {
        if v.is_nan() {
            return Err(DimensionValueError::NaN);
        }
        Ok(Self::Number(v))
    }

    /// canonical byte encoding for hashing into object-store key segments
    /// and for sort ordering inside the `DimensionTuple`. stable across
    /// runs; do not change the byte shape without bumping the manifest
    /// format version.
    pub(crate) fn canonical_bytes(&self) -> Vec<u8> {
        match self {
            Self::Instant(ms) => {
                let mut v = Vec::with_capacity(9);
                v.push(b'i');
                v.extend_from_slice(&ms.to_be_bytes());
                v
            }
            Self::Number(f) => {
                let mut v = Vec::with_capacity(9);
                v.push(b'n');
                v.extend_from_slice(&f.to_bits().to_be_bytes());
                v
            }
            Self::Text(s) => {
                let mut v = Vec::with_capacity(1 + s.len());
                v.push(b't');
                v.extend_from_slice(s.as_bytes());
                v
            }
        }
    }
}

impl PartialEq for DimensionValue {
    fn eq(&self, other: &Self) -> bool {
        self.canonical_bytes() == other.canonical_bytes()
    }
}

impl Eq for DimensionValue {}

impl core::hash::Hash for DimensionValue {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.canonical_bytes().hash(state);
    }
}

impl PartialOrd for DimensionValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DimensionValue {
    fn cmp(&self, other: &Self) -> Ordering {
        self.canonical_bytes().cmp(&other.canonical_bytes())
    }
}

impl fmt::Display for DimensionValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Instant(ms) => write!(f, "{ms}"),
            Self::Number(v) => write!(f, "{v}"),
            Self::Text(s) => f.write_str(s),
        }
    }
}

/// failure modes when constructing a `DimensionValue` at the trust boundary.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DimensionValueError {
    /// `Number` was constructed with NaN. only finite values are allowed
    /// so the `Eq+Ord+Hash` invariants hold downstream.
    #[error("dimension number value must be finite (not NaN)")]
    NaN,
}

/// sorted `(name, value)` tuple identifying a dimension bucket. the empty
/// tuple is the identity: dimension-free layers' tuples compare-equal across
/// every page, and `dim_segment()` returns `None` so object-store keys are
/// byte-identical to the pre-dimensions layout.
///
/// canonicalisation: the inner vec is always sorted by `DimensionName` so
/// two tuples with the same `(name, value)` set hash identically regardless
/// of the order they were declared in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct DimensionTuple {
    entries: Vec<(DimensionName, DimensionValue)>,
}

impl DimensionTuple {
    /// the empty tuple - identity element used by dimension-free layers.
    #[must_use]
    pub fn empty() -> Self {
        Self { entries: Vec::new() }
    }

    /// build a tuple from an iterator of `(name, value)` pairs. the result
    /// is canonicalised (sorted by name). duplicate names are rejected with
    /// `DimensionTupleError::Duplicate` - callers must dedup upstream so the
    /// tuple stays a clean map.
    pub fn from_pairs<I>(iter: I) -> Result<Self, DimensionTupleError>
    where
        I: IntoIterator<Item = (DimensionName, DimensionValue)>,
    {
        let mut entries: Vec<(DimensionName, DimensionValue)> = iter.into_iter().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for w in entries.windows(2) {
            if w[0].0 == w[1].0 {
                return Err(DimensionTupleError::Duplicate { name: w[0].0.clone() });
            }
        }
        Ok(Self { entries })
    }

    /// true when no dimensions are declared - the identity case.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// number of `(name, value)` pairs.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// borrow the canonicalised entries.
    #[must_use]
    pub fn entries(&self) -> &[(DimensionName, DimensionValue)] {
        &self.entries
    }

    /// look up the value for `name` if present.
    #[must_use]
    pub fn get(&self, name: &DimensionName) -> Option<&DimensionValue> {
        self.entries
            .binary_search_by(|(n, _)| n.cmp(name))
            .ok()
            .map(|i| &self.entries[i].1)
    }

    /// optional object-store key segment for this tuple. `None` when the
    /// tuple is empty (so dimension-free layers' keys are unchanged); a
    /// `d{16-hex}` string otherwise. the hex is a stable FNV-1a-64 over the
    /// canonical bytes of every `(name, value)` pair.
    #[must_use]
    pub fn dim_segment(&self) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        Some(format!("d{:016x}", self.fnv1a_64()))
    }

    /// stable FNV-1a-64 hash of the canonical entries. the empty tuple maps
    /// to the FNV offset basis - a stable, well-known value that is the
    /// identity for dim-free lookups across both serialised and in-memory
    /// page indices.
    #[must_use]
    pub fn hash(&self) -> DimensionTupleHash {
        DimensionTupleHash(self.fnv1a_64())
    }

    fn fnv1a_64(&self) -> u64 {
        const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut h = OFFSET;
        for (name, value) in &self.entries {
            for b in name.wire_name().as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(PRIME);
            }
            // separator between name and value bytes - 0xff is not a valid
            // utf-8 byte, so it can't appear inside the wire_name.
            h ^= 0xff;
            h = h.wrapping_mul(PRIME);
            for b in value.canonical_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(PRIME);
            }
            // separator between entries.
            h ^= 0xfe;
            h = h.wrapping_mul(PRIME);
        }
        h
    }
}

/// stable hash of a `DimensionTuple` suitable as a HashMap key on the runtime
/// hot path. derived from the same FNV-1a-64 that drives `dim_segment()` so
/// the in-memory page index aligns with the on-disk key layout. the empty
/// tuple maps to the FNV offset basis - the identity used by dim-free
/// (binding, level) lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DimensionTupleHash(pub u64);

impl DimensionTupleHash {
    /// raw 64-bit hash value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for DimensionTupleHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// failure modes when constructing a `DimensionTuple` from a `(name, value)`
/// sequence.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DimensionTupleError {
    /// two entries share the same name. callers must dedup before
    /// constructing.
    #[error("dimension tuple has duplicate name '{name}'")]
    Duplicate { name: DimensionName },
}

/// semantic bucket projection for a dimension. technology-agnostic: each
/// source adapter lowers it to its own SELECT shape. config-shaped
/// `BucketSpec` (with iso8601 wire form) maps to this at compile time so
/// the port stays free of parsing concerns.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BucketProjection {
    /// no bucketing: each distinct value spawns its own page-set.
    None,
    /// time bucket sized in seconds. adapters pick `date_trunc` for the
    /// canonical hour/day/month/year sizes and fall back to `date_bin`
    /// otherwise.
    TimeBucketSecs(i64),
    /// numeric step. `floor(col / step) * step`.
    NumericStep(NumericStep),
}

/// finite-positive numeric step. wraps an `f64` so the `Eq+Hash` invariants
/// on `BucketProjection` hold: comparisons go through the bit pattern.
/// callers must construct via `NumericStep::new` which rejects NaN /
/// non-positive values.
#[derive(Debug, Clone, Copy)]
pub struct NumericStep(f64);

impl NumericStep {
    /// construct from an f64. rejects non-finite and non-positive values
    /// up front so downstream lowering can't trip on division-by-zero or
    /// nan bucket boundaries.
    pub fn new(step: f64) -> Result<Self, NumericStepError> {
        if !step.is_finite() {
            return Err(NumericStepError::NotFinite);
        }
        if step <= 0.0 {
            return Err(NumericStepError::NonPositive);
        }
        Ok(Self(step))
    }

    /// underlying step value.
    #[must_use]
    pub fn get(&self) -> f64 {
        self.0
    }
}

impl PartialEq for NumericStep {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for NumericStep {}

impl core::hash::Hash for NumericStep {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

/// failure modes when constructing a `NumericStep`.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NumericStepError {
    /// step is NaN or infinite.
    #[error("numeric step must be finite")]
    NotFinite,
    /// step is zero or negative.
    #[error("numeric step must be positive")]
    NonPositive,
}

/// pick policy when the WMS request value lies between bucket boundaries.
/// mirrors `mars_config::ResolveMode` (which lowers to this at compile time)
/// so the runtime + capabilities surface stays free of the config crate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ResolveMode {
    /// only an exact bucket boundary matches; anything else errors out.
    Exact,
    /// snap to the highest bucket <= the requested value. WMS default for
    /// time ("latest snapshot before t").
    #[default]
    Floor,
    /// snap to the nearest bucket (ties round down).
    Nearest,
}

/// manifest-side per-dimension declaration. carries the shape the runtime
/// and capabilities emitter need to talk about one dimension axis on one
/// layer: the canonical name, an optional `units=` override, the default
/// fallback value, and the resolve policy. mirrors the per-layer config
/// declaration but stays in `mars-types` so manifest readers don't reach
/// for `mars-config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DimensionDeclaration {
    pub name: DimensionName,
    /// `units=` attribute for capabilities. defaults to `ISO8601` for time,
    /// `m` for elevation, empty for custom - resolved at config-load time.
    pub unit: String,
    /// fallback value when the request omits this dimension.
    pub default: DimensionValue,
    /// pick policy when the request value lies between buckets.
    pub resolve: ResolveMode,
}

/// per-binding dimension projection. each entry tells the source adapter
/// which source field to project, how to bucket it, and which canonical
/// dimension name the result corresponds to. compiler-side mapping from
/// `mars_config::LayerDimension` lowers `BucketSpec` to `BucketProjection`
/// so the port stays config-free.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DimensionSpec {
    /// canonical dimension name (`Time`, `Elevation`, or `Custom`).
    pub name: DimensionName,
    /// source-side field the adapter buckets on. must resolve to a column
    /// (or expression alias) the adapter understands.
    pub field: String,
    /// bucket policy applied to the field.
    pub bucket: BucketProjection,
}

#[cfg(test)]
mod tests;
