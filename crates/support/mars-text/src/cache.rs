//! bounded LRU cache for per-glyph rasterisation results.
//!
//! key is `(face_id, size_bits, glyph_id)`: `face_id` is the `fontdb::ID`
//! returned by [`crate::Fonts::select`], `size_bits` is `font_size.to_bits()`
//! so identical f32 inputs hit while non-bitwise-equal inputs miss, and
//! `glyph_id` is the post-shape ttf glyph index.
//!
//! values are `Arc<GlyphMask>` so callers can keep zero-copy references
//! without re-allocating the coverage buffer on every paint pass.

use std::sync::Arc;

use fontdb::ID;
use hashlink::LinkedHashMap;
use parking_lot::Mutex;

use crate::raster::GlyphMask;

/// default entry budget. sized for realistic label workloads on a single
/// face/size mix; can be revisited once we have observability on hit-rate.
pub(crate) const DEFAULT_CAPACITY: usize = 4096;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) struct GlyphKey {
    pub(crate) face_id: ID,
    pub(crate) size_bits: u32,
    pub(crate) glyph_id: u16,
}

impl GlyphKey {
    pub(crate) fn new(face_id: ID, size_px: f32, glyph_id: u16) -> Self {
        Self {
            face_id,
            size_bits: size_px.to_bits(),
            glyph_id,
        }
    }
}

/// thread-safe bounded LRU. `LinkedHashMap` keeps insertion order; we
/// move-to-back on hit and pop-front on overflow.
#[derive(Debug)]
pub(crate) struct GlyphCache {
    inner: Mutex<LinkedHashMap<GlyphKey, Arc<GlyphMask>>>,
    capacity: usize,
}

impl GlyphCache {
    pub(crate) fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            inner: Mutex::new(LinkedHashMap::with_capacity(capacity)),
            capacity,
        }
    }

    pub(crate) fn get(&self, key: &GlyphKey) -> Option<Arc<GlyphMask>> {
        let mut g = self.inner.lock();
        let _ = g.to_back(key);
        g.get(key).cloned()
    }

    /// insert or overwrite. evicts the least-recently-used entry when over
    /// capacity. returns the canonical Arc stored in the cache so concurrent
    /// inserts of the same key collapse to a single shared mask.
    pub(crate) fn insert(&self, key: GlyphKey, value: Arc<GlyphMask>) -> Arc<GlyphMask> {
        let mut g = self.inner.lock();
        if let Some(existing) = g.get(&key) {
            // a parallel worker filled the slot first; keep theirs to maximise
            // sharing and let ours drop.
            let shared = existing.clone();
            let _ = g.to_back(&key);
            return shared;
        }
        g.insert(key, value.clone());
        while g.len() > self.capacity {
            let _ = g.pop_front();
        }
        value
    }
}

impl Default for GlyphCache {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}
