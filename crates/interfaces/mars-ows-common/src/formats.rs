//! Output-format negotiation shared by capabilities builders. Resolves a
//! configured list of MIME strings into typed [`ImageFormat`]s, falling
//! back to a caller-supplied default when nothing parses (legacy WMS/WMTS
//! behaviour: PNG).

use std::borrow::Cow;

use mars_types::ImageFormat;

/// Resolve `configured` (a list of MIME strings) into [`ImageFormat`]s.
/// Unknown MIMEs are silently dropped; if the result is empty, `fallback`
/// is returned as a single-element vec.
#[must_use]
pub fn configured_formats(configured: &[String], fallback: ImageFormat) -> Vec<ImageFormat> {
    let parsed: Vec<ImageFormat> = configured
        .iter()
        .filter_map(|f| ImageFormat::from_mime(f.as_str()))
        .collect();
    if parsed.is_empty() { vec![fallback] } else { parsed }
}

/// Pick a default image format for a request that omitted `FORMAT=`. Returns
/// `None` to preserve strict-spec behaviour (the caller's parse layer will
/// then surface `MissingParam("format")`).
///
/// Precedence:
/// 1. `prefer_webp_when_accepted` + `Accept` advertises `image/webp` + webp
///    enabled in `formats` -> [`ImageFormat::Webp`].
/// 2. `pinned_default` (when set and present in `formats`).
/// 3. `None` (strict).
///
/// `accept` is the raw `Accept` header value (or `None` when absent). Parsing
/// is intentionally tolerant: any token containing `image/webp` matches; full
/// q-value parsing is overkill here (every browser sending webp does so
/// unconditionally).
#[must_use]
pub fn negotiate_default_format(
    accept: Option<&str>,
    enabled: &[ImageFormat],
    pinned_default: Option<ImageFormat>,
    prefer_webp_when_accepted: bool,
) -> Option<ImageFormat> {
    if prefer_webp_when_accepted && enabled.contains(&ImageFormat::Webp) && accept.is_some_and(accept_includes_webp) {
        return Some(ImageFormat::Webp);
    }
    pinned_default.filter(|fmt| enabled.contains(fmt))
}

/// Inject `format=<mime>` into a query string when (a) `default` is `Some`
/// and (b) the query does not already carry a non-empty `format` parameter.
/// The match is case-insensitive on the key (KVP keys are
/// case-insensitive in WMS/WMTS).
#[must_use]
pub fn inject_default_format(query: &str, default: Option<ImageFormat>) -> Cow<'_, str> {
    let Some(fmt) = default else {
        return Cow::Borrowed(query);
    };
    if query_has_nonempty_format(query) {
        return Cow::Borrowed(query);
    }
    let injection = format!("format={}", fmt.mime());
    if query.is_empty() {
        Cow::Owned(injection)
    } else {
        Cow::Owned(format!("{query}&{injection}"))
    }
}

fn accept_includes_webp(accept: &str) -> bool {
    accept.split(',').map(|s| s.trim()).any(|tok| {
        tok.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("image/webp"))
    })
}

fn query_has_nonempty_format(query: &str) -> bool {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k.eq_ignore_ascii_case("format") && !v.is_empty() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
