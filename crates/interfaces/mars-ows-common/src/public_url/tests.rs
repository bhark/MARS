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
