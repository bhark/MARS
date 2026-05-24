//! Resolved within-protocol base URL for an OGC API surface.
//!
//! Each interface crate (Tiles, Maps, Styles, ...) constructs a
//! `ProtocolBase` once from its resolved base URL and the suffix that
//! identifies its own protocol (`/ogc/styles`, `/ogc/tiles`, ...). The
//! sibling-protocol accessors (`tiles()`, `maps()`, `styles()`) then
//! derive cross-protocol roots by stripping the owned suffix from the
//! base, so the per-protocol prefix lives in exactly one place.
//!
//! invariants - "no trailing slash on the stored base" and "leading
//! slashes on child suffixes collapse to one" - are owned by the
//! constructor and [`ProtocolBase::join`] so concatenation is uniform
//! across call sites.

/// resolved within-protocol base URL. carries a fully-qualified protocol
/// base (`https://host/ogc/styles`) or the empty string for relative URLs;
/// never a trailing slash. callers compose child paths via [`Self::join`]
/// and sibling-protocol URLs via [`Self::tiles`] / [`Self::maps`] /
/// [`Self::styles`].
#[derive(Debug, Clone)]
pub struct ProtocolBase {
    base: String,
    cross_root: String,
}

impl ProtocolBase {
    /// build a `ProtocolBase` from a within-protocol URL plus the suffix
    /// that identifies the owning protocol (`/ogc/styles`, `/ogc/tiles`,
    /// ...). pass `""` when the interface has no sibling protocols to
    /// derive (landing pages typically don't need them). trailing slashes
    /// on the base are stripped so child URLs concatenate cleanly.
    pub fn new(base: impl Into<String>, protocol_suffix: &str) -> Self {
        let mut base: String = base.into();
        while base.ends_with('/') {
            base.pop();
        }
        let cross_root = if protocol_suffix.is_empty() {
            base.clone()
        } else {
            base.trim_end_matches(protocol_suffix).trim_end_matches('/').to_owned()
        };
        Self { base, cross_root }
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

    /// raw cross-protocol root (`https://host`) derived from the base by
    /// stripping the owning protocol suffix supplied to [`Self::new`].
    /// callers that need to compose URLs across protocol boundaries (e.g.
    /// link a styles document to a sibling features endpoint) should use
    /// this or one of the typed accessors below.
    #[must_use]
    pub fn cross_root(&self) -> &str {
        &self.cross_root
    }

    /// `<cross-root>/ogc/tiles`.
    #[must_use]
    pub fn tiles(&self) -> String {
        format!("{}/ogc/tiles", self.cross_root)
    }

    /// `<cross-root>/ogc/maps`.
    #[must_use]
    pub fn maps(&self) -> String {
        format!("{}/ogc/maps", self.cross_root)
    }

    /// `<cross-root>/ogc/styles`.
    #[must_use]
    pub fn styles(&self) -> String {
        format!("{}/ogc/styles", self.cross_root)
    }
}

#[cfg(test)]
mod tests;
