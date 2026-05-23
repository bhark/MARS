//! Per-(PublicUrl, manifest-generation) capabilities cache.
//!
//! The previous design precomputed one capabilities document per protocol
//! version at boot and atomically swapped it on manifest reload. With
//! request-derived public URLs the rendered bytes vary per ingress hop, so
//! a single doc no longer works. Per-deployment cardinality of distinct
//! public URLs is low (typically 1 ingress host plus the occasional canary),
//! so a small bounded linear-scan cache is the right shape - no LRU crate,
//! no concurrent-hashmap.
//!
//! On manifest reload, [`CapabilitiesCache::invalidate`] swaps in the new
//! manifest and drops cached entries; the next request renders fresh.

use std::sync::Arc;

use mars_ows_common::PublicUrl;
use mars_types::Manifest;
use parking_lot::Mutex;

use crate::state::CapabilitiesDoc;

/// Cap on the number of distinct public URLs we keep rendered documents
/// for. Real-world deployments hit one host; the cap exists to bound the
/// memory footprint if a probe walks many hosts.
const CACHE_CAP: usize = 8;

/// Render error type bubbled out of the cache. Boxed so the cache itself
/// stays protocol-agnostic; per-protocol callers translate WmsError /
/// WmtsError into a `Box<dyn Error>` at the closure boundary.
pub type RenderError = Box<dyn std::error::Error + Send + Sync>;

type RenderFn = dyn Fn(&Manifest, &PublicUrl) -> Result<String, RenderError> + Send + Sync;

/// Single-protocol capabilities cache. Construct one per protocol-version
/// (WMS 1.1.1, WMS 1.3.0, WMTS 1.0.0).
pub struct CapabilitiesCache {
    render: Arc<RenderFn>,
    state: Mutex<CacheState>,
}

struct CacheState {
    manifest: Arc<Manifest>,
    entries: Vec<(PublicUrl, Arc<CapabilitiesDoc>)>,
}

impl CapabilitiesCache {
    /// Build a cache seeded with `initial_manifest`. `render` is invoked
    /// once per (public-url, generation) cache miss; closures capture the
    /// `Config` slice they need.
    pub fn new<F>(initial_manifest: Arc<Manifest>, render: F) -> Self
    where
        F: Fn(&Manifest, &PublicUrl) -> Result<String, RenderError> + Send + Sync + 'static,
    {
        Self {
            render: Arc::new(render),
            state: Mutex::new(CacheState {
                manifest: initial_manifest,
                entries: Vec::new(),
            }),
        }
    }

    /// Swap in a new manifest and drop all cached entries. Called by the
    /// rebuild loop on every manifest watch event.
    pub fn invalidate(&self, new_manifest: Arc<Manifest>) {
        let mut state = self.state.lock();
        state.manifest = new_manifest;
        state.entries.clear();
    }

    /// Return the cached capabilities document for `public`, rendering on
    /// miss. The render happens outside the lock so concurrent capabilities
    /// requests on different public URLs do not serialise on rendering.
    pub fn resolve(&self, public: &PublicUrl) -> Result<Arc<CapabilitiesDoc>, RenderError> {
        // fast path: lookup with the lock held
        let manifest = {
            let state = self.state.lock();
            for (key, doc) in &state.entries {
                if key == public {
                    return Ok(doc.clone());
                }
            }
            state.manifest.clone()
        };
        // render outside the lock
        let body = (self.render)(&manifest, public)?;
        let doc = Arc::new(CapabilitiesDoc::new(body));
        // re-acquire and insert. double-check the entry hasn't been added
        // by a racing request; if the manifest swapped during render, the
        // freshly-rendered doc is dropped on the floor next invalidation.
        let mut state = self.state.lock();
        for (key, existing) in &state.entries {
            if key == public {
                return Ok(existing.clone());
            }
        }
        if state.entries.len() >= CACHE_CAP {
            state.entries.remove(0);
        }
        state.entries.push((public.clone(), doc.clone()));
        Ok(doc)
    }
}

/// Per-version WMS caches. The HTTP edge picks `for_version` to serve a
/// negotiated request.
#[derive(Clone)]
pub struct WmsCapabilitiesCache {
    pub v111: Arc<CapabilitiesCache>,
    pub v130: Arc<CapabilitiesCache>,
}

impl WmsCapabilitiesCache {
    /// Pick the cache for `version`.
    #[must_use]
    pub fn for_version(&self, version: mars_wms::WmsVersion) -> &CapabilitiesCache {
        match version {
            mars_wms::WmsVersion::V111 => &self.v111,
            mars_wms::WmsVersion::V130 => &self.v130,
        }
    }

    /// Drop all cached docs across both versions and swap in `new_manifest`.
    pub fn invalidate(&self, new_manifest: Arc<Manifest>) {
        self.v111.invalidate(new_manifest.clone());
        self.v130.invalidate(new_manifest);
    }
}

/// Per-version WFS caches. Phase 1 ships 2.0.0 only; the wrapper exists so
/// adding 1.1.0 / 1.0.0 is a one-field extension matching the WMS shape.
#[derive(Clone)]
pub struct WfsCapabilitiesCache {
    pub v200: Arc<CapabilitiesCache>,
}

impl WfsCapabilitiesCache {
    /// Pick the cache for `version`.
    #[must_use]
    pub fn for_version(&self, version: mars_wfs::WfsVersion) -> &CapabilitiesCache {
        match version {
            mars_wfs::WfsVersion::V200 => &self.v200,
        }
    }

    /// Drop all cached docs and swap in `new_manifest`.
    pub fn invalidate(&self, new_manifest: Arc<Manifest>) {
        self.v200.invalidate(new_manifest);
    }
}

/// Bundle of per-protocol caches threaded into [`crate::serve`]. Mirrors
/// the previous `CapabilitiesBundle` shape so the public surface stays
/// recognisable.
#[derive(Clone)]
pub struct CapabilitiesBundle {
    pub wms: WmsCapabilitiesCache,
    pub wmts: Arc<CapabilitiesCache>,
    /// WFS 2.0.0 capabilities cache. `None` disables the WFS endpoint at
    /// router construction; matching `interfaces.wfs.enabled: false`.
    pub wfs: Option<WfsCapabilitiesCache>,
}

impl CapabilitiesBundle {
    /// Convenience: invalidate every protocol cache with the same new
    /// manifest. Called by the rebuild loop on each manifest reload.
    pub fn invalidate(&self, new_manifest: Arc<Manifest>) {
        self.wms.invalidate(new_manifest.clone());
        self.wmts.invalidate(new_manifest.clone());
        if let Some(wfs) = &self.wfs {
            wfs.invalidate(new_manifest);
        }
    }
}

#[cfg(test)]
mod tests;
