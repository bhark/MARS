//! Request-derived public base URL.
//!
//! Capabilities emitters need the absolute URL clients should reach the
//! service on. Static config can't satisfy that honestly for multi-protocol
//! services (one string can't address both `/wms` and `/wmts`), so this is
//! resolved per-request from ingress-forwarded headers (or inferred from the
//! request URI) and threaded into the emitters as `&PublicUrl`.
//!
//! The type carries scheme + host + optional path prefix separately so
//! emitters can append their own protocol suffix (`/wms`, `/wmts`,
//! `/wmts/{layer}/...`) by calling [`PublicUrl::join`].

use std::fmt;

/// Resolved public base URL for the current request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PublicUrl {
    /// `http` or `https`.
    pub scheme: String,
    /// `Host[:port]`. No scheme, no path.
    pub host: String,
    /// Optional path prefix the ingress mounts MARS under. Empty or starts
    /// with `/`. No trailing `/`. Use [`PublicUrl::new`] to construct so the
    /// invariants are enforced.
    pub prefix: String,
}

impl PublicUrl {
    /// Construct with prefix normalisation: strips trailing `/`, collapses
    /// repeated `/`, ensures a leading `/` when non-empty. `..` segments
    /// are rejected (returns `None`).
    #[must_use]
    pub fn new(scheme: impl Into<String>, host: impl Into<String>, prefix: impl AsRef<str>) -> Option<Self> {
        let prefix = normalise_prefix(prefix.as_ref())?;
        Some(Self {
            scheme: scheme.into(),
            host: host.into(),
            prefix,
        })
    }

    /// Append a protocol-suffix path to the public base. `suffix` may be
    /// empty, in which case the bare base is returned. Always emits a
    /// leading `/` between prefix and suffix.
    #[must_use]
    pub fn join(&self, suffix: &str) -> String {
        let suffix = suffix.trim_start_matches('/');
        let mut out =
            String::with_capacity(self.scheme.len() + 3 + self.host.len() + self.prefix.len() + 1 + suffix.len());
        out.push_str(&self.scheme);
        out.push_str("://");
        out.push_str(&self.host);
        out.push_str(&self.prefix);
        if !suffix.is_empty() {
            out.push('/');
            out.push_str(suffix);
        }
        out
    }

    /// Parse a `scheme://host[:port][/prefix]` URL into a [`PublicUrl`].
    /// Query strings and fragments are rejected (the public base must
    /// not carry them). Scheme is lower-cased and limited to `http` /
    /// `https`. Used by the composition root to decode
    /// `service.public_url_override`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let (scheme, rest) = raw.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        if rest.contains('?') || rest.contains('#') {
            return None;
        }
        let (host, prefix) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        if host.is_empty() {
            return None;
        }
        Self::new(scheme, host, prefix)
    }

    /// Test helper. Yields a deterministic localhost base.
    #[must_use]
    pub fn for_test() -> Self {
        Self {
            scheme: "http".into(),
            host: "127.0.0.1:8080".into(),
            prefix: String::new(),
        }
    }
}

impl fmt::Display for PublicUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}{}", self.scheme, self.host, self.prefix)
    }
}

/// Normalise a path prefix. Returns `None` if the prefix contains `..`
/// segments (we never want capabilities to advertise a traversal).
fn normalise_prefix(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let mut out = String::with_capacity(trimmed.len() + 1);
    let mut last_was_slash = false;
    if !trimmed.starts_with('/') {
        out.push('/');
        last_was_slash = true;
    }
    for ch in trimmed.chars() {
        if ch == '/' {
            if last_was_slash {
                continue;
            }
            last_was_slash = true;
            out.push('/');
        } else {
            last_was_slash = false;
            out.push(ch);
        }
    }
    while out.ends_with('/') && out.len() > 1 {
        out.pop();
    }
    if out == "/" {
        return Some(String::new());
    }
    if out.split('/').any(|seg| seg == "..") {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests;
