//! port-path -> tiny-skia path conversion and fillability gate.
//!
//! [`build_path`] returns a [`PooledPath`]: an RAII guard that round-trips
//! the path's backing `Vec` storage back to a per-thread `PathBuilder` pool
//! on drop via tiny-skia's `Path::clear -> PathBuilder` (which preserves
//! capacity). amortizes per-draw allocation of the verb/point Vecs in the
//! fill+stroke hot path without changing the port surface.

use std::cell::RefCell;

use mars_render_port::Path as PortPath;
use tiny_skia::{Path as SkPath, PathBuilder};

// per-thread free-list of PathBuilders. capacity is small: typical draw_path
// owns at most two paths concurrently (main + offset stroke), so 4 covers
// the live set with headroom and bounds the worst-case retained memory at
// ~4 * (verbs + points) per thread.
const POOL_CAP: usize = 4;

thread_local! {
    static BUILDER_POOL: RefCell<Vec<PathBuilder>> = const { RefCell::new(Vec::new()) };
}

fn take_builder() -> PathBuilder {
    BUILDER_POOL.with(|c| c.borrow_mut().pop()).unwrap_or_default()
}

fn return_builder(mut pb: PathBuilder) {
    pb.clear();
    BUILDER_POOL.with(|c| {
        let mut pool = c.borrow_mut();
        if pool.len() < POOL_CAP {
            pool.push(pb);
        }
    });
}

/// RAII wrapper around a `tiny_skia::Path`. Call-sites read the underlying
/// path with [`PooledPath::as_path`]; on drop, the path's verb + point Vecs
/// are handed back to the per-thread builder pool so the next `build_path`
/// reuses the allocation. `inner` is always `Some` for the entire wrapper
/// lifetime; the option exists solely so `Drop` can move the path out via
/// `Option::take` without `unsafe`.
pub(crate) struct PooledPath {
    inner: Option<SkPath>,
}

impl PooledPath {
    /// Borrow the underlying tiny-skia path. Stable across the wrapper's
    /// lifetime.
    #[inline]
    #[allow(clippy::expect_used)] // invariant: inner is Some until Drop
    pub(crate) fn as_path(&self) -> &SkPath {
        self.inner.as_ref().expect("PooledPath inner present until Drop")
    }
}

impl Drop for PooledPath {
    fn drop(&mut self) {
        if let Some(path) = self.inner.take() {
            return_builder(path.clear());
        }
    }
}

/// build a tiny-skia path from port subpaths. closed subpaths are finished
/// with `close()`, open ones are left open. returns None if no subpath has
/// at least 2 points (tiny-skia rejects empty paths). the returned path's
/// backing storage is borrowed from a per-thread pool and recycled on drop.
pub(crate) fn build_path(path: &PortPath) -> Option<PooledPath> {
    let mut pb = take_builder();
    let mut any = false;
    for sub in &path.subpaths {
        if sub.points.len() < 2 {
            continue;
        }
        let (x0, y0) = sub.points[0];
        pb.move_to(x0, y0);
        for &(x, y) in &sub.points[1..] {
            pb.line_to(x, y);
        }
        if sub.closed {
            pb.close();
        }
        any = true;
    }
    if !any {
        return_builder(pb);
        return None;
    }
    // finish() consumes the builder; on Some it moves verbs+points into the
    // Path, which Drop will hand back via Path::clear. on the unlikely None
    // path the storage is lost (we already drained `pb`), so we have nothing
    // to return.
    pb.finish().map(|p| PooledPath { inner: Some(p) })
}

#[cfg(test)]
pub(crate) fn pool_len_for_test() -> usize {
    BUILDER_POOL.with(|c| c.borrow().len())
}

/// true iff the path's AABB has non-zero extent on both axes. tiny-skia's
/// `fill_path` rejects degenerate-bbox paths (collapsed to a point or a
/// horizontal/vertical line) with a `log::warn`; gating here suppresses that
/// noise for the common case of subpixel polygons after world->pixel
/// projection. threshold mirrors tiny-skia's `SCALAR_NEARLY_ZERO` (1/4096).
pub(crate) fn is_fillable(path: &tiny_skia::Path) -> bool {
    const NEARLY_ZERO: f32 = 1.0 / 4096.0;
    let b = path.bounds();
    b.width() > NEARLY_ZERO && b.height() > NEARLY_ZERO
}

/// true iff at least one subpath is closed. tiny-skia's `fill_path` implicitly
/// closes any open subpath, which for an open polyline produces a huge filled
/// region nobody asked for (the classic symptom: a fill-styled coastline
/// painting an entire half-image). gating fill on this preserves the intended
/// "only closed shapes get filled" contract.
pub(crate) fn has_closed_subpath(path: &mars_render_port::Path) -> bool {
    path.subpaths.iter().any(|s| s.closed)
}

#[cfg(test)]
mod tests;
