#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn manifest_v(generation: u64) -> Arc<Manifest> {
    Arc::new(Manifest::empty(generation, "test"))
}

#[test]
fn caches_on_first_hit_returns_same_arc_on_second() {
    let cache = CapabilitiesCache::new(manifest_v(1), |_m, p| Ok(format!("body for {p}")));
    let url = PublicUrl::new("https", "a.example", "").unwrap();
    let first = cache.resolve(&url).unwrap();
    let second = cache.resolve(&url).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn distinct_public_urls_get_distinct_docs() {
    let cache = CapabilitiesCache::new(manifest_v(1), |_m, p| Ok(format!("body for {p}")));
    let url_a = PublicUrl::new("https", "a.example", "").unwrap();
    let url_b = PublicUrl::new("https", "b.example", "").unwrap();
    let doc_a = cache.resolve(&url_a).unwrap();
    let doc_b = cache.resolve(&url_b).unwrap();
    assert_ne!(doc_a.body, doc_b.body);
}

#[test]
fn invalidate_renders_fresh_on_next_hit() {
    let counter = Arc::new(AtomicUsize::new(0));
    let c = counter.clone();
    let cache = CapabilitiesCache::new(manifest_v(1), move |_m, _p| {
        c.fetch_add(1, Ordering::SeqCst);
        Ok("body".to_owned())
    });
    let url = PublicUrl::new("https", "a.example", "").unwrap();
    let _ = cache.resolve(&url).unwrap();
    let _ = cache.resolve(&url).unwrap();
    assert_eq!(counter.load(Ordering::SeqCst), 1, "second hit should be cached");
    cache.invalidate(manifest_v(2));
    let _ = cache.resolve(&url).unwrap();
    assert_eq!(
        counter.load(Ordering::SeqCst),
        2,
        "invalidate must drop the cached entry"
    );
}

#[test]
fn cache_caps_at_constant_under_many_urls() {
    let cache = CapabilitiesCache::new(manifest_v(1), |_m, p| Ok(format!("body for {p}")));
    for i in 0..(CACHE_CAP + 5) {
        let url = PublicUrl::new("https", format!("host-{i}.example"), "").unwrap();
        cache.resolve(&url).unwrap();
    }
    let state = cache.state.lock();
    assert!(state.entries.len() <= CACHE_CAP);
}

#[test]
fn render_error_is_propagated() {
    let cache: CapabilitiesCache = CapabilitiesCache::new(manifest_v(1), |_m, _p| Err("boom".into()));
    let url = PublicUrl::new("https", "a.example", "").unwrap();
    assert!(cache.resolve(&url).is_err());
}
