//! Reusable forward `Transformer` between two CRSes plus bbox densification.

use std::cell::RefCell;
use std::ffi::{CStr, CString};

use mars_types::{Bbox, CrsCode};
use proj_sys::PJ;

use crate::context::{PROJ_CTX, proj_ctx_error};
use crate::{DEFAULT_DENSIFY_SEGMENTS, ProjError};

/// Construction-time options for `Transformer`.
#[derive(Debug, Clone, Copy)]
pub struct TransformerOptions {
    /// Segments per edge used when densifying bbox transforms. Must be >= 1.
    pub densify_segments: usize,
}

impl Default for TransformerOptions {
    fn default() -> Self {
        Self {
            densify_segments: DEFAULT_DENSIFY_SEGMENTS,
        }
    }
}

/// A reusable forward transformer between two CRSes.
///
/// The underlying `*mut PJ` is bound to the thread-local `PJ_CONTEXT` that was
/// active at construction time. PROJ docs are explicit that a PJ must only be
/// used with its construction context, so the type is statically `!Send` and
/// `!Sync` (compile-time-guarded below); a `RefCell` is enough to gate the
/// `&mut PJ` access required by the C API without paying for a `Mutex` whose
/// guard would never contend.
#[derive(Debug)]
pub struct Transformer {
    inner: RefCell<TransformerInner>,
    densify_segments: usize,
}

#[derive(Debug)]
struct TransformerInner {
    pj: *mut PJ,
}

// no Send/Sync: the inner *mut PJ is bound to its construction-time
// thread_local context. v1 keeps Transformer single-thread-bound; cross-thread
// reuse would require lifting to a per-thread pool.
//
// compile-time guard: `*mut PJ` is `!Send + !Sync` automatically, but a future
// derive or unsafe impl could relax this and segfault via the thread-local
// PROJ_CTX. the trait disambiguation trick below errors with `multiple
// applicable items in scope` if Transformer ever gains Send or Sync.
const _: fn() = || {
    struct Invalid;
    trait AmbiguousIfSend<A> {
        fn _check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<Invalid> for T {}
    <Transformer as AmbiguousIfSend<_>>::_check();

    trait AmbiguousIfSync<A> {
        fn _check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<Invalid> for T {}
    <Transformer as AmbiguousIfSync<_>>::_check();
};

impl Drop for TransformerInner {
    fn drop(&mut self) {
        if !self.pj.is_null() {
            // SAFETY: pj was created by proj_create_crs_to_crs (or normalize) and
            // is not used after this point; the !Send / !Sync invariant on
            // Transformer guarantees no concurrent use.
            unsafe { proj_sys::proj_destroy(self.pj) };
        }
    }
}

impl Transformer {
    /// Construct a transformer between two CRS authority codes with defaults.
    pub fn new(from: &CrsCode, to: &CrsCode) -> Result<Self, ProjError> {
        Self::with_options(from, to, TransformerOptions::default())
    }

    /// Construct a transformer with explicit options.
    pub fn with_options(from: &CrsCode, to: &CrsCode, opts: TransformerOptions) -> Result<Self, ProjError> {
        if opts.densify_segments == 0 {
            return Err(ProjError::Transform("densify_segments must be >= 1".into()));
        }
        let from_c = CString::new(from.as_str())
            .map_err(|e| ProjError::UnknownCrs(format!("invalid source CRS string: {e}")))?;
        let to_c =
            CString::new(to.as_str()).map_err(|e| ProjError::UnknownCrs(format!("invalid target CRS string: {e}")))?;

        PROJ_CTX.with(|ctx| {
            let ctx_ptr = ctx.as_ptr();
            if ctx_ptr.is_null() {
                return Err(ProjError::Transform("failed to create PROJ context".into()));
            }
            // SAFETY: ctx_ptr is a live thread-local context; from_c/to_c are
            // valid NUL-terminated C strings. proj_create_crs_to_crs returns
            // null on failure. The returned PJ is then normalized for
            // visualization (lon/lat axis order independent of CRS metadata),
            // matching what every WMS-style caller in this codebase expects.
            unsafe {
                let raw =
                    proj_sys::proj_create_crs_to_crs(ctx_ptr, from_c.as_ptr(), to_c.as_ptr(), std::ptr::null_mut());
                if raw.is_null() {
                    return Err(ProjError::UnknownCrs(format!(
                        "{from} -> {to}: {}",
                        proj_ctx_error(ctx_ptr)
                    )));
                }
                let normalized = proj_sys::proj_normalize_for_visualization(ctx_ptr, raw);
                proj_sys::proj_destroy(raw);
                if normalized.is_null() {
                    return Err(ProjError::Transform(format!(
                        "proj_normalize_for_visualization failed for {from} -> {to}: {}",
                        proj_ctx_error(ctx_ptr)
                    )));
                }
                Ok(Self {
                    inner: RefCell::new(TransformerInner { pj: normalized }),
                    densify_segments: opts.densify_segments,
                })
            }
        })
    }

    /// Forward-transform a single point.
    pub fn transform_point(&self, x: f64, y: f64) -> Result<(f64, f64), ProjError> {
        let guard = self.inner.borrow();
        transform_one(guard.pj, x, y)
    }

    /// Forward-transform a bounding box, densifying each edge before computing
    /// the axis-aligned bounding box of the transformed samples.
    pub fn transform_bbox(&self, bbox: Bbox) -> Result<Bbox, ProjError> {
        let guard = self.inner.borrow();
        densified_bbox(guard.pj, bbox, self.densify_segments)
    }

    /// Forward-transform an in-place array of `[x, y]` pairs in a single FFI
    /// call. For a 1000-vertex ring this collapses 1000 FFI hops into one,
    /// which is where most of the per-feature reproject cost lives.
    pub fn transform_points(&self, points: &mut [[f64; 2]]) -> Result<(), ProjError> {
        if points.is_empty() {
            return Ok(());
        }
        let guard = self.inner.borrow();
        let n = points.len();
        // [f64; 2] has well-defined layout: sizeof == 2*sizeof::<f64>(), no padding.
        let stride = std::mem::size_of::<[f64; 2]>();
        // SAFETY: `points` is &mut so we have exclusive access for the call.
        // x_ptr / y_ptr cover the same allocation; PROJ reads/writes each lane
        // with the given stride, which the layout guarantee makes well-defined.
        unsafe {
            let base = points.as_mut_ptr().cast::<f64>();
            let x_ptr = base;
            let y_ptr = base.add(1);
            let count = proj_sys::proj_trans_generic(
                guard.pj,
                proj_sys::PJ_DIRECTION_PJ_FWD,
                x_ptr,
                stride,
                n,
                y_ptr,
                stride,
                n,
                std::ptr::null_mut(),
                0,
                0,
                std::ptr::null_mut(),
                0,
                0,
            );
            if count != n {
                let err = proj_sys::proj_errno(guard.pj);
                let msg = if err != 0 {
                    let p = proj_sys::proj_errno_string(err);
                    if p.is_null() {
                        format!("PROJ errno {err}")
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                } else {
                    format!("proj_trans_generic transformed {count}/{n} points")
                };
                proj_sys::proj_errno_reset(guard.pj);
                return Err(ProjError::Transform(msg));
            }
        }
        // PROJ writes HUGE_VAL on per-point failure without setting errno;
        // a final scan surfaces those rather than poisoning downstream math.
        for [x, y] in points.iter() {
            if !x.is_finite() || !y.is_finite() {
                return Err(ProjError::Transform("transform produced non-finite output".into()));
            }
        }
        Ok(())
    }
}

fn transform_one(pj: *mut PJ, x: f64, y: f64) -> Result<(f64, f64), ProjError> {
    // SAFETY: pj is a non-null PJ handle held under Mutex; proj_coord/proj_trans
    // are pure value-in/value-out C entry points. We re-check errno to surface
    // transform failures (PROJ returns HUGE_VAL on error rather than panicking).
    unsafe {
        let input = proj_sys::proj_coord(x, y, 0.0, 0.0);
        let out = proj_sys::proj_trans(pj, proj_sys::PJ_DIRECTION_PJ_FWD, input);
        let err = proj_sys::proj_errno(pj);
        if err != 0 {
            let msg_ptr = proj_sys::proj_errno_string(err);
            let msg = if msg_ptr.is_null() {
                format!("PROJ errno {err}")
            } else {
                CStr::from_ptr(msg_ptr).to_string_lossy().into_owned()
            };
            // reset errno on the handle so subsequent transforms aren't
            // contaminated by this failure.
            proj_sys::proj_errno_reset(pj);
            return Err(ProjError::Transform(msg));
        }
        let xy = out.xy;
        if !xy.x.is_finite() || !xy.y.is_finite() {
            return Err(ProjError::Transform("transform produced non-finite output".into()));
        }
        Ok((xy.x, xy.y))
    }
}

fn densified_bbox(pj: *mut PJ, bbox: Bbox, segments: usize) -> Result<Bbox, ProjError> {
    debug_assert!(segments >= 1);
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    let n = segments;
    let dx = (bbox.max_x - bbox.min_x) / n as f64;
    let dy = (bbox.max_y - bbox.min_y) / n as f64;

    let mut visit = |x: f64, y: f64| -> Result<(), ProjError> {
        let (tx, ty) = transform_one(pj, x, y)?;
        if tx < min_x {
            min_x = tx;
        }
        if ty < min_y {
            min_y = ty;
        }
        if tx > max_x {
            max_x = tx;
        }
        if ty > max_y {
            max_y = ty;
        }
        Ok(())
    };

    // bottom + top edges (full width, including corners)
    for i in 0..=n {
        let x = bbox.min_x + dx * i as f64;
        visit(x, bbox.min_y)?;
        visit(x, bbox.max_y)?;
    }
    // left + right edges (interior y only, corners already covered)
    for j in 1..n {
        let y = bbox.min_y + dy * j as f64;
        visit(bbox.min_x, y)?;
        visit(bbox.max_x, y)?;
    }

    Ok(Bbox::new(min_x, min_y, max_x, max_y))
}
