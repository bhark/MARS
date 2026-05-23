//! ETag + Cache-Control helpers for the OGC API - Tiles surface.
//!
//! Tile ETags are computed deterministically from a per-config seed combined
//! with the active manifest version and the request coordinates. Metadata
//! ETags hash the rendered JSON body directly (≤10 KB; blake3 is
//! sub-microsecond at that size).

use std::collections::BTreeMap;

use mars_config::TileMatrixSet;
use mars_ogc_tiles::OgcTilesConfig;
use mars_types::{DimensionName, DimensionValue, ImageFormat};

use crate::state::AppState;

pub(crate) use crate::cache_support::{
    apply_validators, body_etag as metadata_etag, if_none_match_hits, not_modified_response,
};

/// Tile ETag formula. Combines the per-config seed (stable across requests
/// for a given operator config) with the runtime's current manifest version
/// (changes on every artifact swap), the request coordinates, and any
/// dimension axes (`datetime` / `elevation` / custom) the caller resolved
/// off the query string. `BTreeMap` iteration is deterministic so identical
/// axis maps fold into identical bytes - two tiles at the same x/y/z that
/// differ only in `datetime=` hash apart. Truncated to 16 hex digits =
/// 64 bits, collision-safe for the cache key space.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tile_etag(
    state: &AppState,
    collection: &str,
    tms: &str,
    z: &str,
    row: u32,
    col: u32,
    fmt: ImageFormat,
    dimensions: &BTreeMap<DimensionName, DimensionValue>,
) -> String {
    let manifest_version = state.runtime.current_manifest_version().unwrap_or(0);
    let mut h = blake3::Hasher::new();
    h.update(&state.ogc_tiles_config_etag_seed.to_le_bytes());
    h.update(&manifest_version.to_le_bytes());
    let row_s = row.to_string();
    let col_s = col.to_string();
    for s in [collection, tms, z, row_s.as_str(), col_s.as_str(), fmt.mime()] {
        h.update(s.as_bytes());
        h.update(b"|");
    }
    h.update(b"DIMS");
    for (name, value) in dimensions {
        h.update(name.wire_name().as_bytes());
        h.update(b"=");
        h.update(value.to_string().as_bytes());
        h.update(b"|");
    }
    format!("\"{}\"", &h.finalize().to_hex().as_str()[..16])
}

/// Compute the per-config tile ETag seed. Folds the OGC Tiles config + the
/// raw TMS catalog into a 64-bit value so operator config changes (a new
/// format, a TMS rename, a renamed layer) invalidate every prior tile
/// validator without requiring a manifest swap.
#[must_use]
pub(crate) fn compute_etag_seed(cfg: &OgcTilesConfig) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(if cfg.enabled { b"E1" } else { b"E0" });
    h.update(if cfg.prefer_webp_when_accepted { b"W1" } else { b"W0" });
    h.update(&cfg.tile_cache_max_age_seconds.to_le_bytes());
    h.update(&cfg.metadata_cache_max_age_seconds.to_le_bytes());
    h.update(&cfg.max_bbox_coord.to_le_bytes());
    if let Some(df) = cfg.default_format {
        h.update(b"DF");
        h.update(df.mime().as_bytes());
    }
    h.update(b"FMTS");
    for f in &cfg.formats {
        h.update(f.mime().as_bytes());
        h.update(b"|");
    }
    h.update(b"TMS");
    for (name, tms) in &cfg.tile_matrix_sets {
        h.update(name.as_bytes());
        h.update(b"|");
        hash_tms(&mut h, tms);
    }
    h.update(b"POL");
    for (layer, policy) in &cfg.layer_policies {
        h.update(layer.as_str().as_bytes());
        h.update(b"|");
        h.update(if policy.get_tile { b"T1" } else { b"T0" });
        h.update(if policy.get_collection { b"C1" } else { b"C0" });
    }
    let hash = h.finalize();
    let bytes = hash.as_bytes();
    let mut head = [0u8; 8];
    head.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(head)
}

fn hash_tms(h: &mut blake3::Hasher, tms: &TileMatrixSet) {
    h.update(tms.crs.as_str().as_bytes());
    h.update(b"|");
    h.update(&tms.top_left[0].to_le_bytes());
    h.update(&tms.top_left[1].to_le_bytes());
    h.update(&tms.tile_size[0].to_le_bytes());
    h.update(&tms.tile_size[1].to_le_bytes());
    for level in &tms.levels {
        h.update(&level.id.to_le_bytes());
        h.update(&level.scale_denominator.to_le_bytes());
        h.update(&level.matrix_width.to_le_bytes());
        h.update(&level.matrix_height.to_le_bytes());
    }
}
