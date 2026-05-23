//! Resolved within-protocol base URL for an OGC API surface. Sibling to
//! [`PublicRoot`]: where `PublicRoot` composes the cross-protocol root
//! (`https://host` -> `/ogc/<protocol>`), `ProtocolBase` composes from the
//! protocol root downwards (e.g. `https://host/ogc/styles` -> `/styles/{id}`).
//!
//! the invariant - "no trailing slash on the stored base" - is owned by the
//! constructor so child URLs concatenate cleanly. callers pass the already
//! resolved base as a string; normalisation happens here once.
//!
//! [`PublicRoot`]: crate::PublicRoot

/// resolved within-protocol base URL. carries a fully-qualified protocol
/// base (`https://host/ogc/styles`) or the empty string for relative URLs;
/// never a trailing slash. callers compose child paths via [`Self::join`]
/// so the invariant lives in exactly one place.
#[derive(Debug, Clone)]
pub struct ProtocolBase {
    base: String,
}

impl ProtocolBase {
    /// build a `ProtocolBase` from any string. trailing slashes are stripped
    /// so child URLs concatenate cleanly without double-slashes.
    pub fn new(base: impl Into<String>) -> Self {
        let mut s: String = base.into();
        while s.ends_with('/') {
            s.pop();
        }
        Self { base: s }
    }

    /// raw base string. exposed for the rare consumer that needs the bare
    /// base without joining a suffix.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.base
    }

    /// join a suffix onto the base. leading slashes on the suffix are
    /// collapsed so the result has exactly one `/` between base and suffix.
    /// passing `"/"` or `""` yields the base with a single trailing `/`
    /// (the landing-page self-link shape).
    #[must_use]
    pub fn join(&self, suffix: &str) -> String {
        let trimmed = suffix.trim_start_matches('/');
        if trimmed.is_empty() {
            format!("{}/", self.base)
        } else {
            format!("{}/{}", self.base, trimmed)
        }
    }
}

#[cfg(test)]
mod tests;
