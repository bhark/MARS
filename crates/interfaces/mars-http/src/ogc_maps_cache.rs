//! ETag + Cache-Control helpers for the OGC API - Maps surface.
//!
//! Map ETags are computed deterministically from a per-config seed combined
//! with the active manifest version and the full request shape (collection,
//! style, bbox, crs, dimensions, format, transparency). Metadata ETags hash
//! the rendered JSON body directly.

use std::collections::BTreeMap;

use mars_ogc_maps::OgcMapsConfig;
use mars_style::Colour;
use mars_types::{Bbox, CrsCode, DimensionName, DimensionValue, ImageFormat};

use crate::state::AppState;

/// Map ETag formula. Combines the per-config seed with the runtime's current
/// manifest version and every input that affects the rendered bytes. Two
/// requests with identical inputs produce identical validators across
/// replicas. Truncated to 16 hex digits = 64 bits.
///
/// `collections` is order-preserving: `[a, b]` and `[b, a]` produce distinct
/// validators because z-order changes the rendered bytes. Single-collection
/// callers pass `&[id]` and stay byte-compatible with the dataset endpoint
/// for the same single-id slice.
///
/// Dimensions are folded in deterministically (BTreeMap iteration order =
/// sorted by canonical name) AFTER the existing fields so prior validators
/// stay backward-compatible for dimension-free requests via the
/// dimension-block sentinel.
#[allow(clippy::too_many_arguments)]
pub(crate) fn map_etag(
    state: &AppState,
    collections: &[&str],
    style: Option<&str>,
    bbox: Bbox,
    crs: &CrsCode,
    bbox_crs: &str,
    width: u32,
    height: u32,
    fmt: ImageFormat,
    transparent: bool,
    bgcolor: Option<Colour>,
    dimensions: &BTreeMap<DimensionName, DimensionValue>,
) -> String {
    let manifest_version = state.runtime.current_manifest_version().unwrap_or(0);
    let mut h = blake3::Hasher::new();
    h.update(&state.ogc_maps_config_etag_seed.to_le_bytes());
    h.update(&manifest_version.to_le_bytes());
    // null-separated, order-preserving fold so distinct z-orders diverge.
    for (idx, name) in collections.iter().enumerate() {
        if idx > 0 {
            h.update(&[0u8]);
        }
        h.update(name.as_bytes());
    }
    h.update(b"|");
    h.update(style.unwrap_or("").as_bytes());
    h.update(b"|");
    h.update(&bbox.min_x.to_le_bytes());
    h.update(&bbox.min_y.to_le_bytes());
    h.update(&bbox.max_x.to_le_bytes());
    h.update(&bbox.max_y.to_le_bytes());
    h.update(crs.as_str().as_bytes());
    h.update(b"|");
    h.update(bbox_crs.as_bytes());
    h.update(b"|");
    h.update(&width.to_le_bytes());
    h.update(&height.to_le_bytes());
    h.update(fmt.mime().as_bytes());
    h.update(b"|");
    h.update(&[u8::from(transparent)]);
    if let Some(c) = bgcolor {
        h.update(&[c.r, c.g, c.b, c.a]);
    }
    h.update(b"|DIMS|");
    for (name, value) in dimensions {
        h.update(name.wire_name().as_bytes());
        h.update(b"=");
        match value {
            DimensionValue::Instant(ms) => {
                h.update(b"i");
                h.update(&ms.to_le_bytes());
            }
            DimensionValue::Number(n) => {
                h.update(b"n");
                h.update(&n.to_le_bytes());
            }
            DimensionValue::Text(s) => {
                h.update(b"t");
                h.update(s.as_bytes());
            }
        }
        h.update(b"|");
    }
    format!("\"{}\"", &h.finalize().to_hex().as_str()[..16])
}

/// Compute the per-config map ETag seed. Folds the OGC Maps config into a
/// 64-bit value so operator changes (a new format, a renamed layer policy,
/// adjusted dimension caps) invalidate every prior validator without
/// requiring a manifest swap.
#[must_use]
pub(crate) fn compute_etag_seed(cfg: &OgcMapsConfig) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(if cfg.enabled { b"E1" } else { b"E0" });
    h.update(if cfg.prefer_webp_when_accepted { b"W1" } else { b"W0" });
    h.update(&cfg.map_cache_max_age_seconds.to_le_bytes());
    h.update(&cfg.metadata_cache_max_age_seconds.to_le_bytes());
    h.update(&cfg.max_bbox_coord.to_le_bytes());
    h.update(&cfg.max_image_dimension.to_le_bytes());
    h.update(&cfg.max_pixels.to_le_bytes());
    if let Some(df) = cfg.default_format {
        h.update(b"DF");
        h.update(df.mime().as_bytes());
    }
    h.update(b"FMTS");
    for f in &cfg.formats {
        h.update(f.mime().as_bytes());
        h.update(b"|");
    }
    h.update(b"POL");
    for (layer, policy) in &cfg.layer_policies {
        h.update(layer.as_str().as_bytes());
        h.update(b"|");
        h.update(if policy.get_map { b"M1" } else { b"M0" });
    }
    h.update(b"STY");
    for (layer, styles) in &cfg.layer_styles {
        h.update(layer.as_str().as_bytes());
        h.update(b"|");
        for s in styles {
            h.update(s.as_bytes());
            h.update(b",");
        }
    }
    let hash = h.finalize();
    let bytes = hash.as_bytes();
    let mut head = [0u8; 8];
    head.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(head)
}
