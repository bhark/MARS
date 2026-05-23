//! Tiny text helpers reused when building OGC API resource documents.

/// `Some(owned)` when `s` is non-empty, `None` otherwise. Used to drop
/// optional title/description fields rather than serialising empty strings.
#[must_use]
pub fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}
