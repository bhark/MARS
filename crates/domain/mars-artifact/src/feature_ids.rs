//! feature_ids section codec: source-supplied identifiers keyed by per-page
//! slot index.
//!
//! Layout:
//! - 16-byte header: magic "FIDS" (4) + version u32 = 1 (4) + kind u8 (1) +
//!   3 reserved zero bytes + count u32 (4).
//! - Body, dispatched on kind:
//!     - I64    : `count * 8` bytes, fixed-stride i64 little-endian.
//!     - Uuid   : `count * 16` bytes, raw rfc 4122 byte form.
//!     - String : `(count + 1) * 4` bytes of u32 offsets (`offsets[i]` is the
//!       start of slot `i`'s utf-8 bytes, `offsets[count]` is the end of the
//!       blob) followed by the concatenated utf-8 bytes.
//!
//! Determinism: identical (kind, ids) inputs produce byte-identical output.
//! Resolution is by slot - the section length must match the geometry
//! payload's feature count when present.

use bytes::Bytes;
use mars_types::{FeatureId, FeatureIdKind};

use crate::ArtifactError;

pub(crate) const MAGIC: &[u8; 4] = b"FIDS";
pub(crate) const VERSION: u32 = 1;
pub(crate) const HEADER_LEN: usize = 4 + 4 + 1 + 3 + 4;

const KIND_I64: u8 = 0;
const KIND_UUID: u8 = 1;
const KIND_STRING: u8 = 2;

fn kind_byte(kind: FeatureIdKind) -> u8 {
    match kind {
        FeatureIdKind::I64 => KIND_I64,
        FeatureIdKind::Uuid => KIND_UUID,
        FeatureIdKind::String => KIND_STRING,
    }
}

fn kind_from_byte(b: u8) -> Result<FeatureIdKind, ArtifactError> {
    match b {
        KIND_I64 => Ok(FeatureIdKind::I64),
        KIND_UUID => Ok(FeatureIdKind::Uuid),
        KIND_STRING => Ok(FeatureIdKind::String),
        _ => Err(ArtifactError::Malformed("feature_ids: bad kind discriminant")),
    }
}

/// Encode a feature-ids section into `out` from `ids`. The caller-supplied
/// `kind` is the on-wire discriminator; every id must match it or the
/// function returns `Malformed`.
pub fn write_feature_ids(out: &mut Vec<u8>, kind: FeatureIdKind, ids: &[FeatureId]) -> Result<(), ArtifactError> {
    let count: u32 = ids
        .len()
        .try_into()
        .map_err(|_| ArtifactError::Malformed("feature_ids: too many ids"))?;

    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(kind_byte(kind));
    out.extend_from_slice(&[0u8; 3]);
    out.extend_from_slice(&count.to_le_bytes());

    match kind {
        FeatureIdKind::I64 => {
            for id in ids {
                let FeatureId::I64(v) = id else {
                    return Err(ArtifactError::Malformed("feature_ids: id does not match section kind"));
                };
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        FeatureIdKind::Uuid => {
            for id in ids {
                let FeatureId::Uuid(u) = id else {
                    return Err(ArtifactError::Malformed("feature_ids: id does not match section kind"));
                };
                out.extend_from_slice(u.as_bytes());
            }
        }
        FeatureIdKind::String => {
            // build the offset table first; offsets index into the blob that
            // follows the table.
            let mut offsets: Vec<u32> = Vec::with_capacity(ids.len() + 1);
            let mut blob: Vec<u8> = Vec::new();
            for id in ids {
                let FeatureId::String(s) = id else {
                    return Err(ArtifactError::Malformed("feature_ids: id does not match section kind"));
                };
                let off: u32 = blob
                    .len()
                    .try_into()
                    .map_err(|_| ArtifactError::Malformed("feature_ids: string blob too large"))?;
                offsets.push(off);
                blob.extend_from_slice(s.as_bytes());
            }
            let end: u32 = blob
                .len()
                .try_into()
                .map_err(|_| ArtifactError::Malformed("feature_ids: string blob too large"))?;
            offsets.push(end);
            for o in &offsets {
                out.extend_from_slice(&o.to_le_bytes());
            }
            out.extend_from_slice(&blob);
        }
    }
    Ok(())
}

/// Convenience: encode into a fresh `Bytes` buffer.
pub fn encode_feature_ids(kind: FeatureIdKind, ids: &[FeatureId]) -> Result<Bytes, ArtifactError> {
    let mut out = Vec::with_capacity(HEADER_LEN + ids.len() * 8);
    write_feature_ids(&mut out, kind, ids)?;
    Ok(Bytes::from(out))
}

/// Mmap-safe reader: borrows the underlying section bytes, validates the
/// header on `open`, and resolves any slot in O(1) for fixed-stride kinds
/// and O(1) for String (one offset pair + UTF-8 validation).
#[derive(Debug, Clone, Copy)]
pub struct FeatureIdsReader<'a> {
    bytes: &'a [u8],
    kind: FeatureIdKind,
    count: u32,
}

impl<'a> FeatureIdsReader<'a> {
    /// Parse the header. Returns `Malformed` for bad magic / unsupported
    /// version / truncated body, and `Truncated` when the bytes don't even
    /// reach the header.
    pub fn open(bytes: &'a [u8]) -> Result<Self, ArtifactError> {
        if bytes.len() < HEADER_LEN {
            return Err(ArtifactError::Truncated);
        }
        if &bytes[..4] != MAGIC {
            return Err(ArtifactError::Malformed("feature_ids: bad magic"));
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != VERSION {
            return Err(ArtifactError::Malformed("feature_ids: unsupported version"));
        }
        let kind = kind_from_byte(bytes[8])?;
        // bytes[9..12] reserved; require zero for forward-compat clarity.
        if bytes[9] != 0 || bytes[10] != 0 || bytes[11] != 0 {
            return Err(ArtifactError::Malformed("feature_ids: reserved bytes nonzero"));
        }
        let count = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);

        // sanity-check body length matches kind-dependent layout.
        let body = &bytes[HEADER_LEN..];
        match kind {
            FeatureIdKind::I64 => {
                let want = (count as usize)
                    .checked_mul(8)
                    .ok_or(ArtifactError::Malformed("feature_ids: body length overflow"))?;
                if body.len() != want {
                    return Err(ArtifactError::Malformed("feature_ids: body length mismatch (i64)"));
                }
            }
            FeatureIdKind::Uuid => {
                let want = (count as usize)
                    .checked_mul(16)
                    .ok_or(ArtifactError::Malformed("feature_ids: body length overflow"))?;
                if body.len() != want {
                    return Err(ArtifactError::Malformed("feature_ids: body length mismatch (uuid)"));
                }
            }
            FeatureIdKind::String => {
                // offsets table is (count + 1) * 4 bytes, then the blob.
                let table_len = (count as usize)
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or(ArtifactError::Malformed("feature_ids: offsets table overflow"))?;
                if body.len() < table_len {
                    return Err(ArtifactError::Truncated);
                }
                let end_off = u32::from_le_bytes([
                    body[table_len - 4],
                    body[table_len - 3],
                    body[table_len - 2],
                    body[table_len - 1],
                ]) as usize;
                if body.len() != table_len + end_off {
                    return Err(ArtifactError::Malformed("feature_ids: body length mismatch (string)"));
                }
                // verify offsets are ascending so per-slot reads can trust them.
                let mut prev: u32 = 0;
                for i in 0..=count as usize {
                    let off = u32::from_le_bytes([body[i * 4], body[i * 4 + 1], body[i * 4 + 2], body[i * 4 + 3]]);
                    if i > 0 && off < prev {
                        return Err(ArtifactError::Malformed("feature_ids: offsets not ascending"));
                    }
                    prev = off;
                }
            }
        }

        Ok(Self { bytes, kind, count })
    }

    #[must_use]
    pub fn kind(&self) -> FeatureIdKind {
        self.kind
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        self.count
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Resolve the id at `slot`. Returns `Malformed` for out-of-range slots
    /// or unparseable strings; callers feeding well-formed slots from the
    /// geometry payload never hit these in practice.
    pub fn feature_id_at(&self, slot: u32) -> Result<FeatureId, ArtifactError> {
        if slot >= self.count {
            return Err(ArtifactError::Malformed("feature_ids: slot out of range"));
        }
        let body = &self.bytes[HEADER_LEN..];
        match self.kind {
            FeatureIdKind::I64 => {
                let off = slot as usize * 8;
                let v = i64::from_le_bytes([
                    body[off],
                    body[off + 1],
                    body[off + 2],
                    body[off + 3],
                    body[off + 4],
                    body[off + 5],
                    body[off + 6],
                    body[off + 7],
                ]);
                Ok(FeatureId::I64(v))
            }
            FeatureIdKind::Uuid => {
                let off = slot as usize * 16;
                let mut buf = [0u8; 16];
                buf.copy_from_slice(&body[off..off + 16]);
                Ok(FeatureId::Uuid(uuid::Uuid::from_bytes(buf)))
            }
            FeatureIdKind::String => {
                let table_len = (self.count as usize + 1) * 4;
                let i = slot as usize;
                let start =
                    u32::from_le_bytes([body[i * 4], body[i * 4 + 1], body[i * 4 + 2], body[i * 4 + 3]]) as usize;
                let end = u32::from_le_bytes([
                    body[(i + 1) * 4],
                    body[(i + 1) * 4 + 1],
                    body[(i + 1) * 4 + 2],
                    body[(i + 1) * 4 + 3],
                ]) as usize;
                let blob = &body[table_len..];
                if end > blob.len() || start > end {
                    return Err(ArtifactError::Malformed("feature_ids: string offset out of range"));
                }
                let s = std::str::from_utf8(&blob[start..end])
                    .map_err(|_| ArtifactError::Malformed("feature_ids: invalid utf-8 in string id"))?;
                Ok(FeatureId::String(s.to_owned()))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
