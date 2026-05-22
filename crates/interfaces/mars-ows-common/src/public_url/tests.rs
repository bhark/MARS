#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn join_empty_suffix_returns_base() {
    let p = PublicUrl::new("https", "example.org", "").unwrap();
    assert_eq!(p.join(""), "https://example.org");
}

#[test]
fn join_appends_suffix_with_slash() {
    let p = PublicUrl::new("https", "example.org", "").unwrap();
    assert_eq!(p.join("/wms"), "https://example.org/wms");
    assert_eq!(p.join("wms"), "https://example.org/wms");
}

#[test]
fn join_respects_prefix() {
    let p = PublicUrl::new("https", "example.org", "/mars/foo").unwrap();
    assert_eq!(p.join("/wms"), "https://example.org/mars/foo/wms");
    assert_eq!(p.join(""), "https://example.org/mars/foo");
}

#[test]
fn prefix_gets_leading_slash() {
    let p = PublicUrl::new("https", "example.org", "mars/foo").unwrap();
    assert_eq!(p.prefix, "/mars/foo");
}

#[test]
fn prefix_trailing_slash_stripped() {
    let p = PublicUrl::new("https", "example.org", "/mars/foo/").unwrap();
    assert_eq!(p.prefix, "/mars/foo");
}

#[test]
fn prefix_double_slashes_collapsed() {
    let p = PublicUrl::new("https", "example.org", "/mars//foo///bar").unwrap();
    assert_eq!(p.prefix, "/mars/foo/bar");
}

#[test]
fn prefix_just_slash_becomes_empty() {
    let p = PublicUrl::new("https", "example.org", "/").unwrap();
    assert_eq!(p.prefix, "");
}

#[test]
fn prefix_with_dotdot_rejected() {
    assert!(PublicUrl::new("https", "example.org", "/mars/../etc").is_none());
    assert!(PublicUrl::new("https", "example.org", "..").is_none());
}

#[test]
fn display_matches_join_empty() {
    let p = PublicUrl::new("https", "example.org", "/mars/foo").unwrap();
    assert_eq!(p.to_string(), p.join(""));
}

#[test]
fn parse_full_url_with_prefix() {
    let p = PublicUrl::parse("https://maps.example.org/mars/foo").unwrap();
    assert_eq!(p.scheme, "https");
    assert_eq!(p.host, "maps.example.org");
    assert_eq!(p.prefix, "/mars/foo");
}

#[test]
fn parse_bare_host() {
    let p = PublicUrl::parse("http://localhost:8080").unwrap();
    assert_eq!(p.host, "localhost:8080");
    assert_eq!(p.prefix, "");
}

#[test]
fn parse_strips_trailing_slash() {
    let p = PublicUrl::parse("https://maps.example.org/").unwrap();
    assert_eq!(p.prefix, "");
}

#[test]
fn parse_rejects_unknown_scheme() {
    assert!(PublicUrl::parse("ftp://x.example").is_none());
    assert!(PublicUrl::parse("javascript://evil").is_none());
}

#[test]
fn parse_rejects_query_or_fragment() {
    assert!(PublicUrl::parse("https://x.example/?q=1").is_none());
    assert!(PublicUrl::parse("https://x.example/#frag").is_none());
}

#[test]
fn parse_rejects_empty_host() {
    assert!(PublicUrl::parse("https:///path").is_none());
}
