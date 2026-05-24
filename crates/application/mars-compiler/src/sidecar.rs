//! page-membership sidecar codec, v2.
//!
//! per binding, a flat mmap-friendly binary file pairing every source
//! `FeatureId` with its hilbert key. ids are allowed to repeat - a source row
//! exploded into multiple parts contributes one entry per part, all sharing
//! the same id but landing on (potentially) different hilbert keys. used by
//! the incremental compile path to resolve change-feed events to dirty page
//! sets without round-tripping through cells; written atomically alongside
//! the manifest in the snapshot path so the runtime / GFI can rely on the
//! manifest's `BindingMetadata::page_membership_sidecar` reference.
//!
//! on-disk format (little-endian):
//! ```text
//!   [magic "PMSC" u32]
//!   [version u32 = 2]
//!   [kind u8][3 reserved zero]
//!   [count u64]
//!   entries: count × (encoded(feature_id) || hilbert_key u64)
//!     where encoded(feature_id) is
//!       - I64    : 8 bytes (little-endian)
//!       - Uuid   : 16 bytes (raw)
//!       - String : u32 length LE + utf-8 bytes
//!     entries are sorted ascending by
//!       (feature_id.sort_key_bytes(), hilbert_key);
//!     ids may repeat
//! ```

use bytes::Bytes;
use mars_types::{FeatureId, FeatureIdKind, HilbertKey};

const MAGIC: u32 = 0x_434D_5350; // "PMSC" little-endian
pub(crate) const VERSION: u32 = 2;
const HEADER_LEN: usize = 4 + 4 + 1 + 3 + 8;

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

fn kind_from_byte(b: u8) -> Result<FeatureIdKind, SidecarError> {
    match b {
        KIND_I64 => Ok(FeatureIdKind::I64),
        KIND_UUID => Ok(FeatureIdKind::Uuid),
        KIND_STRING => Ok(FeatureIdKind::String),
        _ => Err(SidecarError::BadHeader),
    }
}

/// Errors produced while encoding or decoding a page-membership sidecar.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SidecarError {
    #[error("sidecar: bad magic, version, or kind")]
    BadHeader,
    #[error("sidecar: truncated buffer")]
    Truncated,
    #[error("sidecar: declared count {declared} does not match buffer size")]
    BadCount {
        /// count declared in the header
        declared: u64,
    },
    #[error("sidecar: entries not sorted ascending by (feature_id, hilbert_key)")]
    Unsorted,
    #[error("sidecar: id kind mismatch (header {header:?}, entry {entry:?})")]
    KindMismatch {
        header: FeatureIdKind,
        entry: FeatureIdKind,
    },
    #[error("sidecar: string id length exceeds u32")]
    StringTooLong,
    #[error("sidecar: invalid utf-8 in string id")]
    InvalidUtf8,
    #[error("sidecar: count {0} exceeds usize budget")]
    CountTooLarge(usize),
}

/// Encode a v2 page-membership sidecar from `(FeatureId, HilbertKey)` pairs.
/// The slice is sorted in place by `(feature_id_bytes, hilbert_key)`; ids
/// are permitted to repeat (multimap semantics - a source row exploded into
/// N parts contributes N entries with the same id). `kind` must match every
/// entry's variant.
pub fn encode_sidecar(entries: &mut [(FeatureId, HilbertKey)], kind: FeatureIdKind) -> Result<Bytes, SidecarError> {
    for (id, _) in entries.iter() {
        if id.kind() != kind {
            return Err(SidecarError::KindMismatch {
                header: kind,
                entry: id.kind(),
            });
        }
    }
    entries.sort_unstable_by(|a, b| {
        a.0.sort_key_bytes()
            .cmp(&b.0.sort_key_bytes())
            .then_with(|| a.1.cmp(&b.1))
    });

    let count = entries.len();
    let mut out = Vec::with_capacity(HEADER_LEN + count * 16);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(kind_byte(kind));
    out.extend_from_slice(&[0u8; 3]);
    out.extend_from_slice(&(count as u64).to_le_bytes());

    for (id, key) in entries {
        encode_id(&mut out, id)?;
        out.extend_from_slice(&key.get().to_le_bytes());
    }
    Ok(Bytes::from(out))
}

fn encode_id(out: &mut Vec<u8>, id: &FeatureId) -> Result<(), SidecarError> {
    match id {
        FeatureId::I64(v) => out.extend_from_slice(&v.to_le_bytes()),
        FeatureId::Uuid(u) => out.extend_from_slice(u.as_bytes()),
        FeatureId::String(s) => {
            let len: u32 = s.len().try_into().map_err(|_| SidecarError::StringTooLong)?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
    }
    Ok(())
}

/// Read-only view over a v2 page-membership sidecar payload.
#[derive(Debug, Clone)]
pub struct SidecarReader<'a> {
    bytes: &'a [u8],
    kind: FeatureIdKind,
    count: usize,
    // per-entry start offsets into `bytes`. for fixed-stride kinds this is
    // derivable from kind alone; we materialise it uniformly so iteration
    // and lookup share one path.
    offsets: Vec<usize>,
}

impl<'a> SidecarReader<'a> {
    /// Validate the header, scan once to build per-entry offsets, and
    /// verify ascending order. ascending order is verified up front so
    /// binary search is meaningful and forged blobs cannot drive a panic.
    pub fn open(bytes: &'a [u8]) -> Result<Self, SidecarError> {
        if bytes.len() < HEADER_LEN {
            return Err(SidecarError::Truncated);
        }
        let magic = u32::from_le_bytes(bytes[0..4].try_into().map_err(|_| SidecarError::BadHeader)?);
        let version = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| SidecarError::BadHeader)?);
        if magic != MAGIC || version != VERSION {
            return Err(SidecarError::BadHeader);
        }
        let kind = kind_from_byte(bytes[8])?;
        if bytes[9] != 0 || bytes[10] != 0 || bytes[11] != 0 {
            return Err(SidecarError::BadHeader);
        }
        let declared = u64::from_le_bytes(bytes[12..20].try_into().map_err(|_| SidecarError::BadHeader)?);
        let count: usize = declared.try_into().map_err(|_| SidecarError::BadCount { declared })?;

        // build offsets + verify ascending order in one pass.
        let mut offsets: Vec<usize> = Vec::with_capacity(count + 1);
        let mut pos = HEADER_LEN;
        let mut prev_key: Option<Vec<u8>> = None;
        for _ in 0..count {
            offsets.push(pos);
            let (id_bytes_len, decoded) = decode_id_at(bytes, pos, kind)?;
            pos = pos
                .checked_add(id_bytes_len)
                .ok_or(SidecarError::CountTooLarge(count))?;
            if pos + 8 > bytes.len() {
                return Err(SidecarError::Truncated);
            }
            let key = u64::from_le_bytes(bytes[pos..pos + 8].try_into().map_err(|_| SidecarError::Truncated)?);
            pos += 8;

            let key_bytes = decoded.sort_key_bytes();
            let mut combined = key_bytes.clone();
            combined.extend_from_slice(&key.to_be_bytes());
            if let Some(prev) = &prev_key
                && &combined < prev
            {
                return Err(SidecarError::Unsorted);
            }
            prev_key = Some(combined);
        }
        offsets.push(pos);
        if pos != bytes.len() {
            return Err(SidecarError::BadCount { declared });
        }
        Ok(Self {
            bytes,
            kind,
            count,
            offsets,
        })
    }

    #[must_use]
    pub fn kind(&self) -> FeatureIdKind {
        self.kind
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Iterate every `(FeatureId, HilbertKey)` pair in ascending sort order.
    /// O(N); intended for incremental rebuilds that scan the whole binding
    /// once per cycle.
    pub fn iter(&self) -> impl Iterator<Item = (FeatureId, HilbertKey)> + '_ {
        (0..self.count).map(move |i| self.entry_at(i))
    }

    /// Collect every `FeatureId` whose hilbert key falls in any of `ranges`.
    /// Each range is `(lo, hi)` inclusive. Single-pass over the sidecar; the
    /// returned vec may contain repeats when multiple multimap entries for
    /// the same id land in the dirty range. Used by the rebuild path to
    /// resolve dirty-page member sets.
    #[must_use]
    pub fn feature_ids_in_ranges(&self, ranges: &[(HilbertKey, HilbertKey)]) -> Vec<FeatureId> {
        if ranges.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<FeatureId> = Vec::new();
        for (id, key) in self.iter() {
            if ranges.iter().any(|(lo, hi)| key >= *lo && key <= *hi) {
                out.push(id);
            }
        }
        out
    }

    /// Yield every `hilbert_key` recorded for `target` in the sidecar.
    /// Returns an empty iterator when the id is absent. Multimap semantics:
    /// a source row exploded into N parts produces N keys here.
    pub fn lookup_all(&self, target: &FeatureId) -> impl Iterator<Item = HilbertKey> + '_ {
        let target_bytes = target.sort_key_bytes();
        // binary search the first entry with id_bytes >= target.
        let start = self.lower_bound(&target_bytes);
        SidecarRangeIter {
            sidecar: self,
            cursor: start,
            target: target_bytes,
        }
    }

    fn entry_at(&self, slot: usize) -> (FeatureId, HilbertKey) {
        let off = self.offsets[slot];
        let (id_len, id) = decode_id_at(self.bytes, off, self.kind).unwrap_or((0, FeatureId::I64(0)));
        let kbase = off + id_len;
        let key = u64::from_le_bytes([
            self.bytes[kbase],
            self.bytes[kbase + 1],
            self.bytes[kbase + 2],
            self.bytes[kbase + 3],
            self.bytes[kbase + 4],
            self.bytes[kbase + 5],
            self.bytes[kbase + 6],
            self.bytes[kbase + 7],
        ]);
        (id, HilbertKey::new(key))
    }

    fn id_bytes_at(&self, slot: usize) -> Vec<u8> {
        let off = self.offsets[slot];
        let (id_len, id) = decode_id_at(self.bytes, off, self.kind).unwrap_or((0, FeatureId::I64(0)));
        let _ = id_len;
        id.sort_key_bytes()
    }

    fn lower_bound(&self, target: &[u8]) -> usize {
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.id_bytes_at(mid).as_slice() < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

fn decode_id_at(bytes: &[u8], pos: usize, kind: FeatureIdKind) -> Result<(usize, FeatureId), SidecarError> {
    match kind {
        FeatureIdKind::I64 => {
            if pos + 8 > bytes.len() {
                return Err(SidecarError::Truncated);
            }
            let v = i64::from_le_bytes(bytes[pos..pos + 8].try_into().map_err(|_| SidecarError::Truncated)?);
            Ok((8, FeatureId::I64(v)))
        }
        FeatureIdKind::Uuid => {
            if pos + 16 > bytes.len() {
                return Err(SidecarError::Truncated);
            }
            let mut buf = [0u8; 16];
            buf.copy_from_slice(&bytes[pos..pos + 16]);
            Ok((16, FeatureId::Uuid(uuid::Uuid::from_bytes(buf))))
        }
        FeatureIdKind::String => {
            if pos + 4 > bytes.len() {
                return Err(SidecarError::Truncated);
            }
            let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().map_err(|_| SidecarError::Truncated)?) as usize;
            if pos + 4 + len > bytes.len() {
                return Err(SidecarError::Truncated);
            }
            let s = std::str::from_utf8(&bytes[pos + 4..pos + 4 + len]).map_err(|_| SidecarError::InvalidUtf8)?;
            Ok((4 + len, FeatureId::String(s.to_owned())))
        }
    }
}

struct SidecarRangeIter<'a> {
    sidecar: &'a SidecarReader<'a>,
    cursor: usize,
    target: Vec<u8>,
}

impl<'a> Iterator for SidecarRangeIter<'a> {
    type Item = HilbertKey;

    fn next(&mut self) -> Option<HilbertKey> {
        if self.cursor >= self.sidecar.count {
            return None;
        }
        let id_bytes = self.sidecar.id_bytes_at(self.cursor);
        if id_bytes != self.target {
            return None;
        }
        let (_, key) = self.sidecar.entry_at(self.cursor);
        self.cursor += 1;
        Some(key)
    }
}

#[cfg(test)]
mod tests;
