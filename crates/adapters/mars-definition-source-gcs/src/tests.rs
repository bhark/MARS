use std::io::Write;
use std::path::Path;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::tarball::{extract, normalise_tar_path};
use crate::{GcsConfigError, GcsCredentials, GcsDefinitionSource, strip_etag_quotes};

const BUCKET: &str = "mars-defs";
const KEY: &str = "dagi/module.tar.gz";

#[test]
fn rejects_empty_bucket() {
    let r = GcsDefinitionSource::new("  ".into(), KEY.into(), None, None);
    assert!(matches!(r, Err(GcsConfigError::EmptyBucket)));
}

#[test]
fn rejects_empty_key() {
    let r = GcsDefinitionSource::new(BUCKET.into(), String::new(), None, None);
    assert!(matches!(r, Err(GcsConfigError::EmptyKey)));
}

#[test]
fn rejects_empty_service_account_json() {
    let r = GcsDefinitionSource::new(
        BUCKET.into(),
        KEY.into(),
        None,
        Some(GcsCredentials::ServiceAccountJson("   ".into())),
    );
    assert!(matches!(r, Err(GcsConfigError::EmptyServiceAccount)));
}

#[test]
fn default_cred_chain_when_no_secret() {
    // omitting `credentials` => default cred chain; constructor must succeed
    // without any GCS env vars set (resolution is deferred to first I/O).
    let r = GcsDefinitionSource::new(BUCKET.into(), KEY.into(), None, None);
    assert!(r.is_ok());
}

#[test]
fn rejects_invalid_service_account_json() {
    // object_store eagerly validates the JSON shape + PEM payload; we surface
    // the rejection as a Build error rather than letting a malformed bundle
    // slip through to first I/O.
    let bad = r#"{"type":"service_account","client_email":"x"}"#;
    let r = GcsDefinitionSource::new(
        BUCKET.into(),
        KEY.into(),
        None,
        Some(GcsCredentials::ServiceAccountJson(bad.into())),
    );
    assert!(matches!(r, Err(GcsConfigError::Build(_))));
}

#[test]
fn etag_quote_stripping() {
    assert_eq!(strip_etag_quotes("\"deadbeef\"".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("deadbeef".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("\"\"".into()), "");
}

#[test]
fn credentials_debug_redacts() {
    let c = GcsCredentials::ServiceAccountJson("super-secret-key".into());
    let dbg = format!("{c:?}");
    assert!(!dbg.contains("super-secret-key"));
    assert!(dbg.contains("<redacted>"));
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
fn extract_plain_tar_reads_every_regular_file() {
    let tar = build_tar(&[
        ("service.cue", b"service"),
        ("tokens.cue", b"tokens"),
        ("cue.mod/module.cue", b"mod"),
    ]);
    let files = extract(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files["service.cue"], b"service");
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
    assert_eq!(
        normalise_tar_path(Path::new("./service.cue")).as_deref(),
        Some("service.cue"),
    );
}
