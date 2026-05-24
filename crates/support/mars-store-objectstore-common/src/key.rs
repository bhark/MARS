//! Key + prefix helpers shared across object-store adapters.

use mars_store::StoreError;
use object_store::path::Path as OsPath;

/// Reject obvious key abuses. The bucket-side key space is flat, but we still
/// want our keys looking like the fs adapter so the cache layout mirrors.
/// Forbidden: empty, leading slash, parent-dir, NUL, backslash.
pub fn validate_key(key: &str) -> Result<(), StoreError> {
    if key.is_empty() {
        return Err(StoreError::Backend("empty key".into()));
    }
    if key.starts_with('/') {
        return Err(StoreError::Backend("leading slash in key".into()));
    }
    if key.contains('\\') {
        return Err(StoreError::Backend("backslash in key".into()));
    }
    if key.contains('\0') {
        return Err(StoreError::Backend("NUL byte in key".into()));
    }
    for seg in key.split('/') {
        match seg {
            "" => return Err(StoreError::Backend("empty path segment".into())),
            "." | ".." => return Err(StoreError::Backend("relative segment in key".into())),
            _ => {}
        }
    }
    Ok(())
}

/// Normalise a configured bucket prefix: no leading or trailing slash; may be
/// empty.
#[must_use]
pub fn normalise_prefix(p: &str) -> String {
    p.trim_matches('/').to_owned()
}

/// Join a configured prefix with a key into an `object_store::Path`. An empty
/// prefix passes the key through verbatim.
#[must_use]
pub fn join_prefix(prefix: &str, key: &str) -> OsPath {
    if prefix.is_empty() {
        OsPath::from(key)
    } else {
        OsPath::from(format!("{prefix}/{key}"))
    }
}

/// Strip a configured prefix from a backend-returned path. An empty prefix
/// returns the input unchanged.
#[must_use]
pub fn strip_prefix(prefix: &str, full: &str) -> String {
    if prefix.is_empty() {
        return full.to_owned();
    }
    let p = format!("{prefix}/");
    full.strip_prefix(&p).unwrap_or(full).to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
