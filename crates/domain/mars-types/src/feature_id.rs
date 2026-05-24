//! user-facing feature identifier.
//!
//! the substrate primary key is the per-page slot index (a `u32`). a
//! `FeatureId` is the source-supplied label that surfaces to interface
//! protocols (WMS GetFeatureInfo, WFS, OGC API Features). adapters that
//! cannot resolve a sensible label fall back to `I64(0)` and downstream
//! consumers should treat that as opaque.
//!
//! sort contract: the page planner uses feature_id only as a secondary
//! tiebreaker after the hilbert key, so non-numeric variants are sort-safe.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// canonical length of an rfc 4122 uuid in its textual `8-4-4-4-12` form.
const UUID_TEXT_LEN: usize = 36;

/// user-facing feature identifier. emitted by sources, threaded through
/// the compiler and runtime, and surfaced on output protocols. equality
/// is structural: `I64(1)` is not equal to `String("1")`.
///
/// `Ord` / `PartialOrd` exist so the compiler can stash ids in `BTreeMap`s
/// and `BTreeSet`s; the order is stable but not meaningful across variants.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FeatureId {
    /// integer label, the historical default. covers postgres int2/int4/int8.
    I64(i64),
    /// rfc 4122 uuid label.
    Uuid(uuid::Uuid),
    /// opaque textual label.
    String(String),
}

/// peer enum carried on the source binding so adapters and downstream
/// layers know which variant a binding's ids will land as without
/// inspecting a row first.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FeatureIdKind {
    /// integer labels.
    #[default]
    I64,
    /// rfc 4122 uuid labels.
    Uuid,
    /// opaque textual labels.
    String,
}

impl FeatureId {
    /// which variant this id belongs to.
    #[must_use]
    pub fn kind(&self) -> FeatureIdKind {
        match self {
            Self::I64(_) => FeatureIdKind::I64,
            Self::Uuid(_) => FeatureIdKind::Uuid,
            Self::String(_) => FeatureIdKind::String,
        }
    }

    // stable ordering bytes for use as a sort tiebreaker only; not meaningful
    // as a value comparator. I64 encodes big-endian with the sign bit flipped
    // so signed order matches lexicographic byte order; uuid uses its 16-byte
    // form; string uses its utf-8 bytes.
    #[must_use]
    pub fn sort_key_bytes(&self) -> Vec<u8> {
        match self {
            Self::I64(v) => {
                let mut b = v.to_be_bytes();
                b[0] ^= 0x80;
                b.to_vec()
            }
            Self::Uuid(u) => u.as_bytes().to_vec(),
            Self::String(s) => s.as_bytes().to_vec(),
        }
    }
}

impl Default for FeatureId {
    fn default() -> Self {
        Self::I64(0)
    }
}

impl From<i64> for FeatureId {
    fn from(value: i64) -> Self {
        Self::I64(value)
    }
}

impl From<uuid::Uuid> for FeatureId {
    fn from(value: uuid::Uuid) -> Self {
        Self::Uuid(value)
    }
}

impl fmt::Display for FeatureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::I64(v) => write!(f, "{v}"),
            Self::Uuid(v) => write!(f, "{v}"),
            Self::String(v) => f.write_str(v),
        }
    }
}

// serde emits the wrapped value verbatim. on the wire an `I64` is a json
// number, a `Uuid` is its rfc 4122 textual form, a `String` is itself -
// callers (json schema emitters, WFS xsd, the postgres adapter) never
// need to know the enum exists.
impl Serialize for FeatureId {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::I64(v) => ser.serialize_i64(*v),
            Self::Uuid(v) => ser.collect_str(v),
            Self::String(v) => ser.serialize_str(v),
        }
    }
}

impl<'de> Deserialize<'de> for FeatureId {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        use serde::de::{Error, Visitor};

        struct V;

        impl<'de> Visitor<'de> for V {
            type Value = FeatureId;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a feature id (integer, uuid string, or string)")
            }

            fn visit_i64<E: Error>(self, v: i64) -> Result<FeatureId, E> {
                Ok(FeatureId::I64(v))
            }

            fn visit_u64<E: Error>(self, v: u64) -> Result<FeatureId, E> {
                i64::try_from(v)
                    .map(FeatureId::I64)
                    .map_err(|_| E::custom("feature id integer exceeds i64::MAX"))
            }

            fn visit_str<E: Error>(self, v: &str) -> Result<FeatureId, E> {
                self.visit_string(v.to_owned())
            }

            fn visit_string<E: Error>(self, v: String) -> Result<FeatureId, E> {
                if v.len() == UUID_TEXT_LEN
                    && let Ok(u) = uuid::Uuid::parse_str(&v)
                {
                    return Ok(FeatureId::Uuid(u));
                }
                Ok(FeatureId::String(v))
            }
        }

        de.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests;
