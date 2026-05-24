//! decoded-page LRU caches for the render hot path.
//!
//! every render request that hits a page used to re-run `ArtifactReader::open`,
//! `SpatialIndex::open`, `GeometryPayload::open` and `decode_one_geom` for
//! every surviving slot. bytes are mmap-backed (free), but the decode itself
//! allocates per-feature `Vec`s and walks the codec. for hot pages the same
//! work happens on every request.
//!
//! three caches sit at module scope, keyed by `ContentHash` (the artifact
//! content addresses each cached structure uniquely - manifest swaps that
//! reuse identical bytes keep the entry alive; rebuilt artifacts get a
//! fresh key and a clean miss).
//!
//! the page cache stores the fully-decoded `Vec<FeatureGeom>` for all slots
//! in slot order alongside the parsed `SpatialIndex`. first miss pays
//! whole-page decode; every subsequent hit returns O(1) slot lookups. for
//! tile-sized pages with hundreds-to-low-thousands of features this trades a
//! small upfront cost for amortised zero-decode on hot pages.

use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};

use bytes::Bytes;
use hashlink::LruCache;
use mars_artifact::{
    ArtifactReader, AttrValue, FeatureGeom, SectionKind, SpatialIndex, decode_class_assignment, decode_computed_fill,
    decode_geometry_payload, decode_row, decode_style_refs,
};
use mars_observability::{Metrics, decode_cache_kind, decode_cache_outcome};
use mars_types::ContentHash;
use parking_lot::Mutex;

use crate::RuntimeError;

use super::super::map_artifact_err;

/// per-page decoded data. mmap bytes are zero-copy under the `SpatialIndex`
/// handle; `features` carries the per-slot decoded `FeatureGeom`s in slot
/// order so the render path can resolve each slot in O(1) without re-running
/// `decode_one_geom` per request.
pub(super) struct DecodedPage {
    pub spatial: SpatialIndex,
    pub features: Vec<FeatureGeom>,
    /// retained so per-slot attribute reads (`needs_attrs` / per-request FILTER)
    /// can drive `attributes_by_slot` without re-opening the artifact.
    pub reader: ArtifactReader,
}

/// decoded class sidecar. dense per-slot class index plus the style-refs
/// table the slot indices resolve into.
pub(in crate::render) struct ClassResolver {
    by_slot: Vec<Option<u16>>,
    style_refs: Vec<String>,
}

impl ClassResolver {
    pub(in crate::render) fn style_ref_for(&self, feature_idx: u32) -> Option<&str> {
        let cls = (*self.by_slot.get(feature_idx as usize)?)? as usize;
        self.style_refs.get(cls).map(String::as_str)
    }

    pub(in crate::render) fn class_idx_for(&self, feature_idx: u32) -> Option<u16> {
        *self.by_slot.get(feature_idx as usize)?
    }

    pub(in crate::render) fn style_refs(&self) -> &[String] {
        &self.style_refs
    }
}

/// decoded computed-attrs sidecar. dense per-slot computed fill rgba; absent
/// slots stay `None` and fall through to the renderer's transparent stub.
pub(super) struct ComputedAttrs {
    fill_by_slot: Vec<Option<[u8; 4]>>,
}

impl ComputedAttrs {
    pub(super) fn fill_for(&self, slot: u32) -> Option<[u8; 4]> {
        *self.fill_by_slot.get(slot as usize)?
    }
}

/// thin wrapper bundling the three LRU caches with one shared `Metrics` for
/// hit/miss/eviction accounting. one instance per process; held in a
/// `OnceLock` so tests and bins share the same cache without each one
/// having to thread it through the `Deps` set.
struct DecodeCaches {
    page: Mutex<LruCache<ContentHash, Arc<DecodedPage>>>,
    class: Mutex<LruCache<ContentHash, Arc<ClassResolver>>>,
    computed: Mutex<LruCache<ContentHash, Arc<ComputedAttrs>>>,
}

// cap chosen to fit a few hundred hot tiles per pod; tile catalogs typically
// see request locality on a small set, so 256 is a deliberately conservative
// default that keeps the worst-case memory ceiling bounded (each entry is at
// most a few MB on dense pages). operators can lift it via the env var if
// they observe an elevated eviction rate.
const CAP_ENV: &str = "MARS_DECODE_CACHE_CAP";

// resolves the cache cap, preferring `MARS_DECODE_CACHE_CAP` over the
// 256-entry default. saturates at 1 if the env var is set to 0.
fn cap() -> NonZeroUsize {
    let from_env = std::env::var(CAP_ENV)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(NonZeroUsize::new);
    // 256 nonzero const at the type level: NonZeroUsize::MIN saturates at
    // 1, the .saturating_add picks 255 deterministically and stays in const.
    let default_cap = NonZeroUsize::MIN.saturating_add(255);
    from_env.unwrap_or(default_cap)
}

static CACHES: OnceLock<DecodeCaches> = OnceLock::new();

fn caches() -> &'static DecodeCaches {
    CACHES.get_or_init(|| {
        let n = cap().get();
        DecodeCaches {
            page: Mutex::new(LruCache::new(n)),
            class: Mutex::new(LruCache::new(n)),
            computed: Mutex::new(LruCache::new(n)),
        }
    })
}

/// fetch-or-decode the page-level decoded structure for `hash`. emits a
/// hit / miss / eviction event per call to the per-kind LRU metric.
pub(super) fn get_or_decode_page(
    metrics: &Metrics,
    hash: &ContentHash,
    bytes: Bytes,
) -> Result<Arc<DecodedPage>, RuntimeError> {
    if let Some(arc) = caches().page.lock().get(hash).cloned() {
        metrics.inc_decode_cache(decode_cache_kind::PAGE, decode_cache_outcome::HIT);
        return Ok(arc);
    }
    metrics.inc_decode_cache(decode_cache_kind::PAGE, decode_cache_outcome::MISS);
    let arc = Arc::new(decode_page(bytes)?);
    insert_with_eviction(
        metrics,
        decode_cache_kind::PAGE,
        &mut caches().page.lock(),
        *hash,
        arc.clone(),
    );
    Ok(arc)
}

pub(super) fn get_or_decode_class(
    metrics: &Metrics,
    hash: &ContentHash,
    bytes: Bytes,
    page_feature_count: usize,
) -> Result<Arc<ClassResolver>, RuntimeError> {
    if let Some(arc) = caches().class.lock().get(hash).cloned() {
        metrics.inc_decode_cache(decode_cache_kind::CLASS, decode_cache_outcome::HIT);
        return Ok(arc);
    }
    metrics.inc_decode_cache(decode_cache_kind::CLASS, decode_cache_outcome::MISS);
    let arc = Arc::new(decode_class(bytes, page_feature_count)?);
    insert_with_eviction(
        metrics,
        decode_cache_kind::CLASS,
        &mut caches().class.lock(),
        *hash,
        arc.clone(),
    );
    Ok(arc)
}

pub(super) fn get_or_decode_computed(
    metrics: &Metrics,
    hash: &ContentHash,
    bytes: Bytes,
    page_feature_count: usize,
) -> Result<Arc<ComputedAttrs>, RuntimeError> {
    if let Some(arc) = caches().computed.lock().get(hash).cloned() {
        metrics.inc_decode_cache(decode_cache_kind::COMPUTED, decode_cache_outcome::HIT);
        return Ok(arc);
    }
    metrics.inc_decode_cache(decode_cache_kind::COMPUTED, decode_cache_outcome::MISS);
    let arc = Arc::new(decode_computed(bytes, page_feature_count)?);
    insert_with_eviction(
        metrics,
        decode_cache_kind::COMPUTED,
        &mut caches().computed.lock(),
        *hash,
        arc.clone(),
    );
    Ok(arc)
}

fn insert_with_eviction<V>(
    metrics: &Metrics,
    kind: &str,
    lru: &mut LruCache<ContentHash, V>,
    key: ContentHash,
    val: V,
) {
    // hashlink::LruCache::insert returns the displaced value when the key
    // already existed; capacity-driven evictions surface via the cache's
    // length crossing the cap. observe by comparing before/after.
    let len_before = lru.len();
    let cap = lru.capacity();
    let _ = lru.insert(key, val);
    if len_before >= cap {
        metrics.inc_decode_cache(kind, decode_cache_outcome::EVICTION);
    }
}

fn decode_page(bytes: Bytes) -> Result<DecodedPage, RuntimeError> {
    let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
    let spatial_bytes = reader.section(SectionKind::SpatialIndex).map_err(map_artifact_err)?;
    let geom_bytes = reader.section(SectionKind::GeometryPayload).map_err(map_artifact_err)?;
    let spatial = SpatialIndex::open(spatial_bytes).map_err(map_artifact_err)?;
    // pre-decode every slot in slot order so the per-request hot path is
    // O(1) per surviving slot rather than O(decode) per surviving slot.
    let features = decode_geometry_payload(&geom_bytes).map_err(map_artifact_err)?;
    Ok(DecodedPage {
        spatial,
        features,
        reader,
    })
}

fn decode_class(bytes: Bytes, page_feature_count: usize) -> Result<ClassResolver, RuntimeError> {
    let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
    let class_bytes = reader.section(SectionKind::ClassAssignment).map_err(map_artifact_err)?;
    let style_refs_bytes = reader.section(SectionKind::StyleRefs).map_err(map_artifact_err)?;
    let assignments = decode_class_assignment(&class_bytes).map_err(map_artifact_err)?;
    let style_refs = decode_style_refs(&style_refs_bytes).map_err(map_artifact_err)?;
    let mut by_slot: Vec<Option<u16>> = vec![None; page_feature_count];
    for (slot, cls) in assignments {
        let s = slot as usize;
        if s < by_slot.len() {
            by_slot[s] = Some(cls);
        }
    }
    Ok(ClassResolver { by_slot, style_refs })
}

fn decode_computed(bytes: Bytes, page_feature_count: usize) -> Result<ComputedAttrs, RuntimeError> {
    let reader = ArtifactReader::open(bytes).map_err(map_artifact_err)?;
    let section = reader.section(SectionKind::ComputedAttrs).map_err(map_artifact_err)?;
    let entries = decode_computed_fill(&section).map_err(map_artifact_err)?;
    let mut fill_by_slot: Vec<Option<[u8; 4]>> = vec![None; page_feature_count];
    for (slot, rgba) in entries {
        let i = slot as usize;
        if i < fill_by_slot.len() {
            fill_by_slot[i] = Some(rgba);
        }
    }
    Ok(ComputedAttrs { fill_by_slot })
}

/// read one attribute row for `slot`. used by the per-request FILTER path and
/// the per-feature style fields; lives here so the page cache's retained
/// `ArtifactReader` is the single point of contact with the attributes
/// section.
pub(super) fn attributes_for_slot(reader: &ArtifactReader, slot: u32) -> Vec<(String, AttrValue)> {
    match reader.attributes_by_slot(slot).ok().flatten() {
        Some(b) => decode_row(b).unwrap_or_default(),
        None => Vec::new(),
    }
}
