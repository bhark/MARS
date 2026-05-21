//! per-thread pool of `tiny_skia::Pixmap` allocations keyed on `(w, h)`.
//!
//! paint+encode runs on the named rayon workers (`mars-render-{i}`), so a
//! `thread_local!` map gives zero-contention reuse aligned with the dispatch
//! model. the port-level `Pixmap` still owns its `Vec<u8>` so `finish` copies
//! the bytes out before pushing the empty `SkPixmap` shell back here. that
//! makes the win cache-locality rather than allocation; the toggle in
//! `mars-config` keeps the experiment opt-in until a measured workload shows
//! the trade pays off.

use std::cell::RefCell;
use std::collections::HashMap;

use tiny_skia::Pixmap as SkPixmap;

const MAX_DEPTH_PER_SIZE: usize = 4;

thread_local! {
    static POOL: RefCell<HashMap<(u32, u32), Vec<SkPixmap>>> = RefCell::new(HashMap::new());
}

/// Pop a recycled pixmap for `(w, h)` if any are available. The buffer is
/// dirty from the previous render; callers MUST zero it before painting.
pub(crate) fn acquire(width: u32, height: u32) -> Option<SkPixmap> {
    POOL.with(|p| p.borrow_mut().get_mut(&(width, height)).and_then(Vec::pop))
}

/// Return a pixmap to the pool. Dropped silently when the bucket is full so
/// memory stays bounded per thread (`MAX_DEPTH_PER_SIZE` × distinct sizes).
pub(crate) fn release(pm: SkPixmap) {
    let key = (pm.width(), pm.height());
    POOL.with(|p| {
        let mut map = p.borrow_mut();
        let bucket = map.entry(key).or_default();
        if bucket.len() < MAX_DEPTH_PER_SIZE {
            bucket.push(pm);
        }
    });
}

#[cfg(test)]
mod tests;
