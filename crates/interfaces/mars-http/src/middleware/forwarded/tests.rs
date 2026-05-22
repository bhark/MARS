#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;

use super::*;
use crate::trust::TrustPolicy;

fn trusted_state() -> ResolverState {
    ResolverState {
        trust: Arc::new(TrustPolicy::default()),
        override_url: None,
    }
}

fn override_state(url: PublicUrl) -> ResolverState {
    ResolverState {
        trust: Arc::new(TrustPolicy::default()),
        override_url: Some(Arc::new(url)),
    }
}

fn req(builder: axum::http::request::Builder) -> Request<Body> {
    builder.body(Body::empty()).unwrap()
}

fn loopback() -> SocketAddr {
    "127.0.0.1:54321".parse().unwrap()
}

fn public_peer() -> SocketAddr {
    "8.8.8.8:54321".parse().unwrap()
}

#[test]
fn trusted_peer_with_rfc7239_uses_forwarded() {
    let r = req(Request::builder()
        .header("forwarded", "proto=https;host=maps.example.org")
        .header("host", "internal-pod.cluster.local"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.source, PublicUrlSource::Forwarded);
    assert!(out.trusted_peer);
    assert_eq!(out.url.scheme, "https");
    assert_eq!(out.url.host, "maps.example.org");
    assert_eq!(out.url.prefix, "");
}

#[test]
fn trusted_peer_with_xfwd_falls_back_when_rfc7239_absent() {
    let r = req(Request::builder()
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-host", "maps.example.org")
        .header("x-forwarded-prefix", "/mars/foo")
        .header("host", "internal-pod"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.source, PublicUrlSource::Forwarded);
    assert_eq!(out.url.scheme, "https");
    assert_eq!(out.url.host, "maps.example.org");
    assert_eq!(out.url.prefix, "/mars/foo");
}

#[test]
fn rfc7239_wins_over_xfwd_when_both_present() {
    let r = req(Request::builder()
        .header("forwarded", "proto=https;host=rfc7239.example")
        .header("x-forwarded-proto", "http")
        .header("x-forwarded-host", "xfwd.example")
        .header("x-forwarded-prefix", "/p")
        .header("host", "internal-pod"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.scheme, "https");
    assert_eq!(out.url.host, "rfc7239.example");
    // prefix still comes from X-Forwarded-Prefix because RFC 7239 doesn't
    // standardize one.
    assert_eq!(out.url.prefix, "/p");
}

#[test]
fn rfc7239_multi_hop_takes_leftmost() {
    let r = req(Request::builder()
        .header(
            "forwarded",
            "proto=https;host=client-facing.example, proto=http;host=middlebox.internal",
        )
        .header("host", "internal-pod"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.host, "client-facing.example");
    assert_eq!(out.url.scheme, "https");
}

#[test]
fn rfc7239_quoted_values_unwrap() {
    let r = req(Request::builder()
        .header("forwarded", r#"proto=https;host="maps.example.org:8443""#)
        .header("host", "internal-pod"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.host, "maps.example.org:8443");
}

#[test]
fn untrusted_peer_ignores_forwarded_headers() {
    let r = req(Request::builder()
        .header("forwarded", "proto=https;host=evil.example")
        .header("x-forwarded-host", "evil.example")
        .header("host", "self-reported.example"));
    let out = resolve(&trusted_state(), public_peer(), &r);
    assert_eq!(out.source, PublicUrlSource::HostHeader);
    assert!(!out.trusted_peer);
    assert_eq!(out.url.host, "self-reported.example");
}

#[test]
fn fallback_uses_host_header() {
    let r = req(Request::builder().header("host", "client.example:8080"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.source, PublicUrlSource::HostHeader);
    assert_eq!(out.url.host, "client.example:8080");
    assert_eq!(out.url.scheme, "http");
}

#[test]
fn fallback_uses_localhost_when_host_missing() {
    let r = req(Request::builder());
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.host, "localhost");
}

#[test]
fn oversized_host_falls_back() {
    let oversized = "a".repeat(HOST_MAX_LEN + 1);
    let r = req(Request::builder().header("host", oversized));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.host, "localhost");
}

#[test]
fn comma_in_host_falls_back() {
    let r = req(Request::builder().header("host", "evil.example,real.example"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.host, "localhost");
}

#[test]
fn override_beats_forwarded_headers() {
    let r = req(Request::builder()
        .header("forwarded", "proto=https;host=ignored.example")
        .header("host", "also-ignored.example"));
    let url = PublicUrl::new("https", "cdn.example", "/mars").unwrap();
    let out = resolve(&override_state(url.clone()), loopback(), &r);
    assert_eq!(out.source, PublicUrlSource::Override);
    assert_eq!(out.url, url);
}

#[test]
fn invalid_scheme_falls_back() {
    let r = req(Request::builder()
        .header("forwarded", "proto=javascript;host=evil.example")
        .header("host", "fallback.example"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.source, PublicUrlSource::HostHeader);
    assert_eq!(out.url.host, "fallback.example");
}

#[test]
fn prefix_normalised() {
    let r = req(Request::builder()
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-host", "maps.example")
        .header("x-forwarded-prefix", "/mars//foo/")
        .header("host", "internal"));
    let out = resolve(&trusted_state(), loopback(), &r);
    assert_eq!(out.url.prefix, "/mars/foo");
}
