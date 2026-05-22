//! Resolver middleware: synthesise a [`ResolvedPublicUrl`] from forwarded
//! headers (when the immediate peer is trusted) or fall back to request URI
//! inference. The resolved value is inserted as a request extension; the
//! capabilities and status handlers read it through the extension.
//!
//! Trust model: an explicit override (`service.public_url_override`)
//! beats everything; otherwise, `Forwarded` (RFC 7239) / `X-Forwarded-*`
//! are honoured only when [`crate::trust::TrustPolicy::trusts`] approves
//! the connection peer. Untrusted peers fall through to request-URI
//! inference. The override is plumbed in a later commit; for now the
//! resolver always sees `None`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use mars_ows_common::PublicUrl;

use super::HOST_MAX_LEN;
use crate::trust::TrustPolicy;

/// Where the resolved public URL came from. Surfaced via the `/status`
/// endpoint so operators can diagnose forwarded-header misconfiguration
/// without tracing logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicUrlSource {
    /// Explicit `service.public_url_override` config value.
    Override,
    /// Derived from `Forwarded` / `X-Forwarded-*` headers from a trusted peer.
    Forwarded,
    /// Derived from the request URI (`Host` header + scheme inference).
    HostHeader,
}

/// Resolved public URL plus diagnostic provenance. Inserted as a request
/// extension by [`resolve_public_url`].
#[derive(Debug, Clone)]
pub struct ResolvedPublicUrl {
    pub url: PublicUrl,
    pub source: PublicUrlSource,
    pub trusted_peer: bool,
}

/// Per-service resolver state. Cloned cheaply into the layer.
#[derive(Clone)]
pub struct ResolverState {
    pub trust: Arc<TrustPolicy>,
    /// Verbatim override - if `Some`, used as the public URL for every
    /// request without further parsing. CDN / signed-URL deployments only.
    pub override_url: Option<Arc<PublicUrl>>,
}

/// axum middleware: resolve the request's public URL and stash the result
/// as a `ResolvedPublicUrl` request extension. Tolerates missing
/// `ConnectInfo` (e.g. `tower::ServiceExt::oneshot` tests) by treating the
/// peer as a sentinel that no trust policy can match.
pub async fn resolve_public_url(State(state): State<ResolverState>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0)
        .unwrap_or(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
    let resolved = resolve(&state, peer, &req);
    req.extensions_mut().insert(resolved);
    next.run(req).await
}

/// Pure resolver logic, separated from axum plumbing for testability.
pub(crate) fn resolve(state: &ResolverState, peer: SocketAddr, req: &Request) -> ResolvedPublicUrl {
    if let Some(override_url) = state.override_url.as_deref() {
        return ResolvedPublicUrl {
            url: override_url.clone(),
            source: PublicUrlSource::Override,
            trusted_peer: state.trust.trusts(peer.ip()),
        };
    }
    let trusted = state.trust.trusts(peer.ip());
    let headers = req.headers();
    if trusted && let Some(url) = from_forwarded_headers(headers) {
        return ResolvedPublicUrl {
            url,
            source: PublicUrlSource::Forwarded,
            trusted_peer: true,
        };
    }
    ResolvedPublicUrl {
        url: from_request_uri(req),
        source: PublicUrlSource::HostHeader,
        trusted_peer: trusted,
    }
}

/// Build a [`PublicUrl`] from forwarded headers. Returns `None` if neither
/// `Forwarded` nor `X-Forwarded-Host` carries a usable host. Prefers RFC
/// 7239 `Forwarded` for scheme + host; path prefix only comes from
/// `X-Forwarded-Prefix` since RFC 7239 does not standardise one.
fn from_forwarded_headers(headers: &HeaderMap) -> Option<PublicUrl> {
    let rfc7239 = headers
        .get("forwarded")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_rfc7239_first);
    let xfwd_proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(first_token);
    let xfwd_host = headers
        .get("x-forwarded-host")
        .and_then(|v| v.to_str().ok())
        .and_then(first_token);
    let xfwd_prefix = headers.get("x-forwarded-prefix").and_then(|v| v.to_str().ok());

    let scheme = rfc7239
        .as_ref()
        .and_then(|r| r.proto.clone())
        .or_else(|| xfwd_proto.map(str::to_owned))
        .filter(|s| valid_scheme(s))?;
    let host = rfc7239
        .as_ref()
        .and_then(|r| r.host.clone())
        .or_else(|| xfwd_host.map(str::to_owned))
        .filter(|h| valid_host(h))?;
    let prefix = xfwd_prefix.unwrap_or("");
    PublicUrl::new(scheme, host, prefix)
}

/// Fallback: derive a [`PublicUrl`] from the request itself. Scheme is
/// inferred from `uri.scheme()`, defaulting to `http` when absent. Host
/// comes from the `Host` header; an unset / invalid Host yields
/// `localhost`, which is fine for direct hits in tests and dev.
fn from_request_uri(req: &Request) -> PublicUrl {
    let scheme = req
        .uri()
        .scheme_str()
        .filter(|s| valid_scheme(s))
        .unwrap_or("http")
        .to_owned();
    let host = req
        .headers()
        .get("host")
        .and_then(|v| v.to_str().ok())
        .filter(|h| valid_host(h))
        .unwrap_or("localhost")
        .to_owned();
    PublicUrl::new(scheme, host, "").unwrap_or_else(|| PublicUrl {
        scheme: "http".into(),
        host: "localhost".into(),
        prefix: String::new(),
    })
}

/// Take the leftmost comma-separated token from a header value, trimming
/// surrounding whitespace. Empty input yields `None`.
fn first_token(v: &str) -> Option<&str> {
    let token = v.split(',').next()?.trim();
    if token.is_empty() { None } else { Some(token) }
}

/// Parse the leftmost element of an RFC 7239 `Forwarded` header. Yields
/// the originator's `proto` / `host` (the values closest to the client).
fn parse_rfc7239_first(raw: &str) -> Option<Rfc7239Element> {
    let element = split_top_level_comma(raw).next()?;
    let mut out = Rfc7239Element::default();
    for param in split_top_level_semicolon(element) {
        let (k, v) = match param.split_once('=') {
            Some(p) => p,
            None => continue,
        };
        let key = k.trim().to_ascii_lowercase();
        let value = unquote(v.trim());
        match key.as_str() {
            "proto" => out.proto = Some(value),
            "host" => out.host = Some(value),
            _ => {}
        }
    }
    if out.proto.is_some() || out.host.is_some() {
        Some(out)
    } else {
        None
    }
}

#[derive(Debug, Default)]
struct Rfc7239Element {
    proto: Option<String>,
    host: Option<String>,
}

/// Split on commas at the top level (not inside `"..."`).
fn split_top_level_comma(raw: &str) -> impl Iterator<Item = &str> {
    split_top_level(raw, ',')
}

fn split_top_level_semicolon(raw: &str) -> impl Iterator<Item = &str> {
    split_top_level(raw, ';')
}

fn split_top_level(raw: &str, sep: char) -> impl Iterator<Item = &str> {
    let mut start = 0;
    let mut in_quotes = false;
    let mut prev_backslash = false;
    let mut out = Vec::new();
    for (i, c) in raw.char_indices() {
        if prev_backslash {
            prev_backslash = false;
            continue;
        }
        match c {
            '\\' if in_quotes => prev_backslash = true,
            '"' => in_quotes = !in_quotes,
            c if c == sep && !in_quotes => {
                out.push(&raw[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&raw[start..]);
    out.into_iter()
}

/// Strip surrounding double quotes and undo `\"` / `\\` escapes per RFC 7230
/// quoted-string rules. Unquoted values pass through unchanged.
fn unquote(s: &str) -> String {
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"' {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut esc = false;
        for c in inner.chars() {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else {
                out.push(c);
            }
        }
        out
    } else {
        s.to_owned()
    }
}

fn valid_scheme(s: &str) -> bool {
    matches!(s.to_ascii_lowercase().as_str(), "http" | "https")
}

/// Permissive host validation: bounded length, printable ASCII, no
/// control characters or whitespace. Accepts `host`, `host:port`, and
/// `[ipv6]:port` shapes without trying to fully parse them.
fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= HOST_MAX_LEN && h.bytes().all(|b| matches!(b, 0x21..=0x7e)) && !h.contains(',')
}

#[cfg(test)]
mod tests;
