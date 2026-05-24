use crate::{HttpAuth, HttpConfigError, HttpDefinitionSource, TlsBundle, strip_etag_quotes};

const HTTPS_URL: &str = "https://example.com/defs/module.tar.gz";
const HTTP_URL: &str = "http://example.com/defs/module.tar.gz";

#[test]
fn rejects_empty_url() {
    let r = HttpDefinitionSource::new(String::new(), None, HttpAuth::None, None, None, Vec::new());
    assert!(matches!(r, Err(HttpConfigError::EmptyUrl)));
}

#[test]
fn rejects_unsupported_scheme() {
    let r = HttpDefinitionSource::new("ftp://x/y".into(), None, HttpAuth::None, None, None, Vec::new());
    assert!(matches!(r, Err(HttpConfigError::UnsupportedScheme)));
}

#[test]
fn basic_auth_requires_https() {
    let r = HttpDefinitionSource::new(
        HTTP_URL.into(),
        None,
        HttpAuth::Basic {
            username: "u".into(),
            password: "p".into(),
        },
        None,
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::SchemeMismatch { .. })));
}

#[test]
fn bearer_requires_https() {
    let r = HttpDefinitionSource::new(
        HTTP_URL.into(),
        None,
        HttpAuth::Bearer("t".into()),
        None,
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::SchemeMismatch { .. })));
}

#[test]
fn basic_auth_requires_nonempty_fields() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::Basic {
            username: "u".into(),
            password: String::new(),
        },
        None,
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::EmptyCredentials { .. })));
}

#[test]
fn bearer_requires_nonempty_token() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::Bearer(String::new()),
        None,
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::EmptyCredentials { .. })));
}

#[test]
fn tls_bundle_requires_matched_pair() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::None,
        Some(TlsBundle {
            client_cert: Some(b"cert".to_vec()),
            client_key: None,
            ca_cert: None,
        }),
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::TlsBundle { .. })));
}

#[test]
fn tls_bundle_empty_is_rejected() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::None,
        Some(TlsBundle::default()),
        None,
        Vec::new(),
    );
    assert!(matches!(r, Err(HttpConfigError::TlsBundle { .. })));
}

#[test]
fn invalid_header_name_rejected() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::None,
        None,
        None,
        vec![("Bad Header".into(), "v".into())],
    );
    assert!(matches!(r, Err(HttpConfigError::InvalidHeaderName { .. })));
}

#[test]
fn invalid_header_value_rejected() {
    let r = HttpDefinitionSource::new(
        HTTPS_URL.into(),
        None,
        HttpAuth::None,
        None,
        None,
        vec![("X-Ok".into(), "bad\nvalue".into())],
    );
    assert!(matches!(r, Err(HttpConfigError::InvalidHeaderValue { .. })));
}

#[test]
fn public_url_constructs() {
    let r = HttpDefinitionSource::new(HTTPS_URL.into(), None, HttpAuth::None, None, None, Vec::new());
    assert!(r.is_ok());
}

#[test]
fn http_url_with_none_auth_ok() {
    let r = HttpDefinitionSource::new(HTTP_URL.into(), None, HttpAuth::None, None, None, Vec::new());
    assert!(r.is_ok());
}

#[test]
fn etag_quote_stripping() {
    assert_eq!(strip_etag_quotes("\"deadbeef\"".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("deadbeef".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("\"\"".into()), "");
    // weak validator W/"abc" is left intact (only one end matches '"')
    assert_eq!(strip_etag_quotes("W/\"abc\"".into()), "W/\"abc\"");
}

// tarball extraction + path normalisation coverage lives in
// mars-definition-source-common::tests (shared with the other backends).

#[test]
fn cache_round_trip_through_disk() {
    use crate::{CacheEntry, CacheState};
    let dir = tempfile::tempdir().unwrap();
    let url = "https://example.com/defs/v1.tar";
    let body = b"hello world";
    let body_sha = crate::sha256_hex(body);
    let entry = CacheEntry {
        etag: Some("\"abc\"".into()),
        last_modified: Some("Wed, 21 Oct 2026 07:28:00 GMT".into()),
        body_sha: body_sha.clone(),
    };
    entry.persist(dir.path(), url, body);

    let loaded = CacheState::load_from_disk(dir.path(), url);
    let got = loaded.entry.expect("entry loaded");
    assert_eq!(got.etag.as_deref(), Some("\"abc\""));
    assert_eq!(got.body_sha, body_sha);
    assert_eq!(loaded.body.unwrap().as_ref(), body);
}

#[test]
fn cache_with_torn_body_is_discarded() {
    use crate::{CacheEntry, CacheState};
    let dir = tempfile::tempdir().unwrap();
    let url = "https://example.com/defs/v1.tar";
    let entry = CacheEntry {
        etag: Some("\"abc\"".into()),
        last_modified: None,
        body_sha: "deadbeef".into(),
    };
    entry.persist(dir.path(), url, b"some body");
    // simulate body corruption: overwrite body file with different content
    let stem = crate::cache_key(url);
    let body_path = dir.path().join(format!("{stem}.body"));
    std::fs::write(&body_path, b"tampered").unwrap();
    let loaded = CacheState::load_from_disk(dir.path(), url);
    assert!(loaded.entry.is_none(), "torn cache should be discarded");
}

#[test]
fn revision_prefers_etag_then_last_modified_then_sha() {
    use crate::CacheEntry;
    let e = CacheEntry {
        etag: Some("\"abc\"".into()),
        last_modified: Some("LM".into()),
        body_sha: "xx".into(),
    };
    assert_eq!(e.revision(), "abc");

    let e = CacheEntry {
        etag: None,
        last_modified: Some("LM".into()),
        body_sha: "xx".into(),
    };
    assert_eq!(e.revision(), "LM");

    let e = CacheEntry {
        etag: None,
        last_modified: None,
        body_sha: "xx".into(),
    };
    assert_eq!(e.revision(), "xx");
}
