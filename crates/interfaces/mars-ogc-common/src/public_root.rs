//! Resolved root URL for the MARS OGC API surface. Centralises the
//! per-protocol prefix construction so each interface crate (Tiles, Maps,
//! Styles, ...) builds cross-protocol links via a typed accessor instead
//! of stripping suffixes from sibling base URLs.

/// Resolved public root for the MARS OGC API surface. carries either a
/// fully-qualified origin (`https://maps.example.com`) or the empty string
/// for relative URLs; never a trailing slash. each protocol crate composes
/// child URLs via the protocol-specific accessors so the prefix lives in
/// exactly one place.
#[derive(Debug, Clone)]
pub struct PublicRoot {
    root: String,
}

impl PublicRoot {
    /// build a `PublicRoot` from any string. trailing slashes are stripped
    /// so child URLs concatenate cleanly without double-slashes.
    pub fn new(root: impl Into<String>) -> Self {
        let mut s: String = root.into();
        while s.ends_with('/') {
            s.pop();
        }
        Self { root: s }
    }

    /// raw root string. exposed for callers that need to compose URLs
    /// outside the protocol accessors below (e.g. a landing page).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.root
    }

    /// `<root>/ogc/tiles`.
    #[must_use]
    pub fn tiles(&self) -> String {
        format!("{}/ogc/tiles", self.root)
    }

    /// `<root>/ogc/maps`.
    #[must_use]
    pub fn maps(&self) -> String {
        format!("{}/ogc/maps", self.root)
    }

    /// `<root>/ogc/styles`.
    #[must_use]
    pub fn styles(&self) -> String {
        format!("{}/ogc/styles", self.root)
    }

    /// derive a `PublicRoot` from a known-protocol base URL by stripping
    /// the protocol suffix. backcompat helper for callers that today only
    /// have a base like `.../ogc/styles` and want the sibling root without
    /// rewiring config plumbing.
    #[must_use]
    pub fn from_protocol_base(base: &str, protocol_suffix: &str) -> Self {
        Self::new(base.trim_end_matches('/').trim_end_matches(protocol_suffix))
    }
}

#[cfg(test)]
mod tests;
