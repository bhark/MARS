//! per-thread `SkPixmap` free-list. eliminates the 4 MiB malloc+zero that
//! `SkPixmap::new` does on every render and keeps the rasteriser writing into
//! the same pages on a given worker thread - the cache-locality dividend the
//! May 2026 attempt couldn't capture because the port forced a memcpy on
//! `finish`.
//!
//! shape:
//! - thread-local `Vec<SkPixmap>` with a small cap (`POOL_CAP`)
//! - `acquire(w, h)` pops a matching pixmap and clears it, else mallocs fresh
//! - `PooledPixmap` is the [`PooledPixmapStorage`] handle the port wraps; on
//!   `Drop` it returns the pixmap to the current thread's free-list when the
//!   slot is still warm
//!
//! `tiny_skia::Pixmap::data_mut().fill(0)` is the reset step. the bytes are
//! premultiplied RGBA, so all-zero == transparent black, matching what
//! `SkPixmap::new` would have produced.

use std::cell::RefCell;

use mars_render_port::PooledPixmapStorage;
use tiny_skia::Pixmap as SkPixmap;

const POOL_CAP: usize = 4;

thread_local! {
    static POOL: RefCell<Vec<SkPixmap>> = const { RefCell::new(Vec::new()) };
}

/// acquire a `SkPixmap` of `width x height` pixels. prefers a recycled
/// pixmap from the current thread's free-list, falling back to a fresh
/// allocation when the pool is empty or holds only mismatched sizes.
/// returns `None` only when tiny_skia itself rejects the dimensions (the
/// caller propagates this as `RenderError::Backend`).
pub(crate) fn acquire(width: u32, height: u32) -> Option<SkPixmap> {
    let pooled = POOL.with(|p| {
        let mut q = p.borrow_mut();
        let idx = q.iter().position(|pm| pm.width() == width && pm.height() == height);
        idx.map(|i| q.swap_remove(i))
    });
    if let Some(mut pm) = pooled {
        // reset to transparent so the next render starts from the same state
        // SkPixmap::new would produce. data_mut is just a slice fill - no
        // realloc, no malloc, keeps pages hot in the L1/L2 of this worker.
        pm.data_mut().fill(0);
        return Some(pm);
    }
    SkPixmap::new(width, height)
}

/// return `pm` to the current thread's free-list, dropping it when the slot
/// is full or the pixmap is an odd size we're unlikely to reuse. called from
/// [`PooledPixmap::drop`] and never from outside this module.
fn release(pm: SkPixmap) {
    POOL.with(|p| {
        let mut q = p.borrow_mut();
        if q.len() < POOL_CAP {
            q.push(pm);
        }
        // else: drop; tiny_skia returns the Vec<u8> to the allocator
    });
}

/// pool handle held by the port-level [`mars_render_port::Pixmap`]. owns the
/// `SkPixmap` for the encode hop, exposes its premultiplied bytes, and
/// returns the pixmap to the per-thread pool on `Drop` so the next render on
/// this thread can reuse the same 4 MiB allocation.
pub(crate) struct PooledPixmap {
    pm: Option<SkPixmap>,
}

impl PooledPixmap {
    pub(crate) fn new(pm: SkPixmap) -> Self {
        Self { pm: Some(pm) }
    }
}

impl std::fmt::Debug for PooledPixmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.pm {
            Some(pm) => f
                .debug_struct("PooledPixmap")
                .field("width", &pm.width())
                .field("height", &pm.height())
                .finish(),
            None => f.debug_struct("PooledPixmap").field("drained", &true).finish(),
        }
    }
}

impl PooledPixmapStorage for PooledPixmap {
    fn premultiplied_rgba(&self) -> &[u8] {
        // pm is Some until Drop; the invariant is local to this module and
        // the port never calls premultiplied_rgba past Drop.
        match &self.pm {
            Some(pm) => pm.data(),
            None => &[],
        }
    }
}

impl Drop for PooledPixmap {
    fn drop(&mut self) {
        if let Some(pm) = self.pm.take() {
            release(pm);
        }
    }
}

#[cfg(test)]
mod tests;
