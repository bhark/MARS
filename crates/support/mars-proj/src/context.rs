//! Per-thread PROJ context handle and `(from, to) -> Transformer` cache.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CStr;
use std::rc::Rc;

use mars_types::CrsCode;
use proj_sys::PJ_CONTEXT;

use crate::ProjError;
use crate::transformer::Transformer;

thread_local! {
    // per-thread context used for one-shot lifecycle ops (is_projected) and as
    // the construction context for per-Transformer PJ handles.
    pub(crate) static PROJ_CTX: ContextHandle = ContextHandle::new();

    // per-thread (from,to) -> Transformer cache. Rc (not Arc) keeps the
    // single-thread invariant at the type level; Transformer is !Send because
    // its PJ binds to PROJ_CTX above. CrsCode is Arc<str> with content-based
    // Hash/Eq, so cache hits are zero-alloc and inserts only bump refcounts.
    static TRANSFORMER_CACHE: RefCell<HashMap<(CrsCode, CrsCode), Rc<Transformer>>> = RefCell::new(HashMap::new());
}

/// Look up a cached `(from, to)` transformer for the calling thread,
/// constructing one on the first miss. Returned `Rc` is `!Send`, keeping the
/// PJ-context invariant enforced at the type level.
pub fn cached_transformer(from: &CrsCode, to: &CrsCode) -> Result<Rc<Transformer>, ProjError> {
    TRANSFORMER_CACHE.with(|c| {
        let key = (from.clone(), to.clone());
        if let Some(existing) = c.borrow().get(&key) {
            return Ok(existing.clone());
        }
        let built = Rc::new(Transformer::new(from, to)?);
        c.borrow_mut().insert(key, built.clone());
        Ok(built)
    })
}

pub(crate) struct ContextHandle(*mut PJ_CONTEXT);

impl ContextHandle {
    fn new() -> Self {
        // SAFETY: proj_context_create is the documented PROJ entry point and
        // returns null on failure; callers check the pointer before use.
        let ctx = unsafe { proj_sys::proj_context_create() };
        Self(ctx)
    }

    pub(crate) fn as_ptr(&self) -> *mut PJ_CONTEXT {
        self.0
    }
}

impl Drop for ContextHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 0.0 was created by proj_context_create on this thread and is not used after this point.
            unsafe { proj_sys::proj_context_destroy(self.0) };
        }
    }
}

/// Read the last error registered on `ctx_ptr` as a human-readable string.
/// PROJ overwrites errno per-call on the same thread, so this must be called
/// immediately after the failing API.
///
/// # Safety
///
/// `ctx_ptr` must be a valid `PJ_CONTEXT*` (the thread-local context here is).
pub(crate) unsafe fn proj_ctx_error(ctx_ptr: *mut PJ_CONTEXT) -> String {
    unsafe {
        let errno = proj_sys::proj_context_errno(ctx_ptr);
        if errno == 0 {
            return "unknown".to_string();
        }
        let msg_ptr = proj_sys::proj_context_errno_string(ctx_ptr, errno);
        if msg_ptr.is_null() {
            return format!("errno {errno}");
        }
        match CStr::from_ptr(msg_ptr).to_str() {
            Ok(s) => s.to_string(),
            Err(_) => format!("errno {errno}"),
        }
    }
}
