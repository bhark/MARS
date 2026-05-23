//! computed-attrs section codec: ascending [(u32 feature_slot, [u8; 4] rgba)].
//!
//! Bakes per-feature style values that the compiler resolved by evaluating a
//! `mars_expr::ValueExpr` against the row. v1 carries only fill colour
//! (4 bytes per feature); stroke / opacity / stroke-width follow the same
//! shape but in their own sections, so adding them is additive.
//!
//! Sparse: entries cover only the slots whose class fill is computed.
//! Decoders materialise into a `Vec<Option<[u8; 4]>>` indexed by slot for
//! O(1) lookup.

use bytes::Bytes;

use crate::ArtifactError;

const ENTRY_LEN: usize = 4 + 4;

/// encoder mirrors decoder's invariants: feature_slot strictly ascending, no
/// duplicates (at most one computed fill per slot in this v1 section). a class
/// configuration with two computed-fill passes on the same feature would trip
/// this and is rejected at the compile site.
pub fn encode_computed_fill(items: &[(u32, [u8; 4])]) -> Result<Bytes, ArtifactError> {
    let mut prev: Option<u32> = None;
    for (slot, _) in items {
        if let Some(p) = prev {
            if *slot == p {
                return Err(ArtifactError::Malformed("duplicate feature_slot"));
            }
            if *slot < p {
                return Err(ArtifactError::Malformed(
                    "computed-attr entries must be ascending by feature_slot",
                ));
            }
        }
        prev = Some(*slot);
    }
    let mut out = Vec::with_capacity(4 + items.len() * ENTRY_LEN);
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for (slot, rgba) in items {
        out.extend_from_slice(&slot.to_le_bytes());
        out.extend_from_slice(rgba);
    }
    Ok(Bytes::from(out))
}

pub fn decode_computed_fill(bytes: &[u8]) -> Result<Vec<(u32, [u8; 4])>, ArtifactError> {
    if bytes.len() < 4 {
        return Err(ArtifactError::Truncated);
    }
    let n = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let expected = 4usize
        .checked_add(n.checked_mul(ENTRY_LEN).ok_or(ArtifactError::Truncated)?)
        .ok_or(ArtifactError::Truncated)?;
    if bytes.len() < expected {
        return Err(ArtifactError::Truncated);
    }
    if bytes.len() > expected {
        return Err(ArtifactError::Malformed("trailing bytes"));
    }
    let mut out = Vec::with_capacity(n);
    let mut prev: Option<u32> = None;
    for i in 0..n {
        let off = 4 + i * ENTRY_LEN;
        let slot = u32::from_le_bytes(bytes[off..off + 4].try_into().map_err(|_| ArtifactError::Truncated)?);
        let rgba: [u8; 4] = bytes[off + 4..off + 8]
            .try_into()
            .map_err(|_| ArtifactError::Truncated)?;
        if let Some(p) = prev {
            if slot == p {
                return Err(ArtifactError::Malformed("duplicate feature_slot"));
            }
            if slot < p {
                return Err(ArtifactError::Malformed(
                    "computed-attr entries must be ascending by feature_slot",
                ));
            }
        }
        prev = Some(slot);
        out.push((slot, rgba));
    }
    Ok(out)
}
