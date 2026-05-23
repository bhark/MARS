use std::io::Write;
use std::path::Path;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::tarball::{extract, is_gzip, normalise_tar_path};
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

fn build_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, body) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder.append_data(&mut header, name, &body[..]).unwrap();
    }
    builder.into_inner().unwrap()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

#[test]
fn gzip_magic_detected() {
    let tar = build_tar(&[("a", b"a")]);
    assert!(!is_gzip(&tar));
    let gz = gzip(&tar);
    assert!(is_gzip(&gz));
}

#[test]
fn extract_plain_tar_reads_every_regular_file() {
    let tar = build_tar(&[
        ("service.cue", b"service"),
        ("tokens.cue", b"tokens"),
        ("cue.mod/module.cue", b"mod"),
    ]);
    let files = extract(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files["service.cue"], b"service");
    assert_eq!(files["cue.mod/module.cue"], b"mod");
}

#[test]
fn extract_gzipped_tar_reads_every_regular_file() {
    let tar = build_tar(&[("service.cue", b"hi")]);
    let gz = gzip(&tar);
    let files = extract(Bytes::from(gz)).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files["service.cue"], b"hi");
}

#[test]
fn normaliser_rejects_absolute_and_parent_escape() {
    assert!(normalise_tar_path(Path::new("/etc/passwd")).is_none());
    assert!(normalise_tar_path(Path::new("../escape.cue")).is_none());
    assert!(normalise_tar_path(Path::new("ok/../also-escape")).is_none());
    assert_eq!(
        normalise_tar_path(Path::new("./service.cue")).as_deref(),
        Some("service.cue"),
    );
}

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
