use std::io::Write;
use std::time::Duration;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use std::path::Path;

use crate::{S3ConfigError, S3Credentials, S3DefinitionSource, extract_tarball, normalise_tar_path, strip_etag_quotes};

const REGION: &str = "us-east-1";
const BUCKET: &str = "mars-defs";
const KEY: &str = "dagi/module.tar.gz";

#[test]
fn rejects_empty_bucket() {
    let r = S3DefinitionSource::new(None, REGION.into(), "  ".into(), KEY.into(), None, None);
    assert!(matches!(r, Err(S3ConfigError::EmptyBucket)));
}

#[test]
fn rejects_empty_key() {
    let r = S3DefinitionSource::new(None, REGION.into(), BUCKET.into(), String::new(), None, None);
    assert!(matches!(r, Err(S3ConfigError::EmptyKey)));
}

#[test]
fn rejects_empty_region() {
    let r = S3DefinitionSource::new(None, String::new(), BUCKET.into(), KEY.into(), None, None);
    assert!(matches!(r, Err(S3ConfigError::EmptyRegion)));
}

#[test]
fn rejects_partial_credentials() {
    let r = S3DefinitionSource::new(
        None,
        REGION.into(),
        BUCKET.into(),
        KEY.into(),
        None,
        Some(S3Credentials {
            access_key: "AKIA".into(),
            secret_key: String::new(),
            session_token: None,
        }),
    );
    assert!(matches!(r, Err(S3ConfigError::IncompleteCredentials)));
}

#[test]
fn default_cred_chain_when_no_secret() {
    // omitting `credentials` => default cred chain; constructor must succeed
    // without any AWS env vars set (resolution is deferred to the first I/O).
    let r = S3DefinitionSource::new(None, REGION.into(), BUCKET.into(), KEY.into(), None, None);
    assert!(r.is_ok());
}

#[test]
fn explicit_credentials_with_session_token() {
    let r = S3DefinitionSource::new(
        None,
        REGION.into(),
        BUCKET.into(),
        KEY.into(),
        Some(Duration::from_secs(30)),
        Some(S3Credentials {
            access_key: "AKIA".into(),
            secret_key: "secret".into(),
            session_token: Some("sts-token".into()),
        }),
    );
    assert!(r.is_ok());
}

#[test]
fn custom_endpoint_accepted() {
    let r = S3DefinitionSource::new(
        Some("http://minio.local:9000".into()),
        REGION.into(),
        BUCKET.into(),
        KEY.into(),
        None,
        Some(S3Credentials {
            access_key: "minio".into(),
            secret_key: "minio-secret".into(),
            session_token: None,
        }),
    );
    assert!(r.is_ok());
}

#[test]
fn etag_quote_stripping() {
    assert_eq!(strip_etag_quotes("\"deadbeef\"".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("deadbeef".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("\"\"".into()), "");
    // weak validator: W/"abc". the leading W/ is part of the value; the
    // surrounding quotes are inside, so strip only when both ends are quotes.
    assert_eq!(strip_etag_quotes("W/\"abc\"".into()), "W/\"abc\"");
}

#[test]
fn credentials_debug_redacts() {
    let c = S3Credentials {
        access_key: "AKIAIOSFODNN7EXAMPLE".into(),
        secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        session_token: Some("FQoGZXIvYXdz...".into()),
    };
    let dbg = format!("{c:?}");
    assert!(!dbg.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!dbg.contains("wJalrXUtnFEMI"));
    assert!(!dbg.contains("FQoGZXIvYXdz"));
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
        ("service.cue", b"service content"),
        ("tokens.cue", b"tokens content"),
        ("cue.mod/module.cue", b"module: \"x\""),
    ]);
    let files = extract_tarball(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files["service.cue"], b"service content");
    assert_eq!(files["cue.mod/module.cue"], b"module: \"x\"");
}

#[test]
fn extract_gzipped_tar_reads_every_regular_file() {
    let tar = build_tar(&[("service.cue", b"hi")]);
    let gz = gzip(&tar);
    let files = extract_tarball(Bytes::from(gz)).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files["service.cue"], b"hi");
}

#[test]
fn normaliser_rejects_absolute_and_parent_escape() {
    // tar::Builder's safe API blocks both at write time, but the normaliser
    // is the in-process defence against hostile tarballs from outside the
    // workspace. Test it directly.
    assert!(normalise_tar_path(Path::new("/etc/passwd")).is_none());
    assert!(normalise_tar_path(Path::new("../escape.cue")).is_none());
    assert!(normalise_tar_path(Path::new("ok/../also-escape")).is_none());
    assert_eq!(
        normalise_tar_path(Path::new("./service.cue")).as_deref(),
        Some("service.cue"),
    );
    assert_eq!(
        normalise_tar_path(Path::new("cue.mod/module.cue")).as_deref(),
        Some("cue.mod/module.cue"),
    );
}

#[test]
fn extract_skips_directory_entries() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut dir_header = tar::Header::new_gnu();
    dir_header.set_size(0);
    dir_header.set_mode(0o755);
    dir_header.set_entry_type(tar::EntryType::Directory);
    dir_header.set_cksum();
    builder.append_data(&mut dir_header, "cue.mod/", &b""[..]).unwrap();
    let mut file_header = tar::Header::new_gnu();
    let body = b"x";
    file_header.set_size(body.len() as u64);
    file_header.set_mode(0o644);
    file_header.set_entry_type(tar::EntryType::Regular);
    file_header.set_cksum();
    builder
        .append_data(&mut file_header, "cue.mod/module.cue", &body[..])
        .unwrap();
    let tar = builder.into_inner().unwrap();
    let files = extract_tarball(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 1);
    assert!(files.contains_key("cue.mod/module.cue"));
}

// live S3 / MinIO coverage is deferred to the operator's integration tier
// behind `#[cfg(feature = "integration")]`, mirroring mars-source-postgres
// and the git adapter.
