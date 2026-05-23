use std::io::Write;
use std::path::Path;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::tarball::{extract, normalise_tar_path};
use crate::{AzureConfigError, AzureCredentials, AzureDefinitionSource, strip_etag_quotes};

const ACCOUNT: &str = "marsstg";
const CONTAINER: &str = "defs";
const KEY: &str = "dagi/module.tar.gz";

#[test]
fn rejects_empty_account() {
    let r = AzureDefinitionSource::new("  ".into(), CONTAINER.into(), KEY.into(), None, None, None);
    assert!(matches!(r, Err(AzureConfigError::EmptyAccount)));
}

#[test]
fn rejects_empty_container() {
    let r = AzureDefinitionSource::new(ACCOUNT.into(), "  ".into(), KEY.into(), None, None, None);
    assert!(matches!(r, Err(AzureConfigError::EmptyContainer)));
}

#[test]
fn rejects_empty_key() {
    let r = AzureDefinitionSource::new(ACCOUNT.into(), CONTAINER.into(), String::new(), None, None, None);
    assert!(matches!(r, Err(AzureConfigError::EmptyKey)));
}

#[test]
fn rejects_empty_access_key() {
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::AccessKey(String::new())),
    );
    assert!(matches!(r, Err(AzureConfigError::EmptyCredential { .. })));
}

#[test]
fn rejects_empty_sas_token() {
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::SasToken(String::new())),
    );
    assert!(matches!(r, Err(AzureConfigError::EmptyCredential { .. })));
}

#[test]
fn rejects_empty_bearer() {
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::Bearer(String::new())),
    );
    assert!(matches!(r, Err(AzureConfigError::EmptyCredential { .. })));
}

#[test]
fn default_cred_chain_when_no_secret() {
    let r = AzureDefinitionSource::new(ACCOUNT.into(), CONTAINER.into(), KEY.into(), None, None, None);
    assert!(r.is_ok());
}

#[test]
fn access_key_constructs() {
    // a base64 dummy; object_store only validates length & charset.
    let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::AccessKey(key.into())),
    );
    assert!(r.is_ok());
}

#[test]
fn sas_token_constructs() {
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::SasToken("sv=2024-11-04&sig=fake".into())),
    );
    assert!(r.is_ok());
}

#[test]
fn bearer_token_constructs() {
    let r = AzureDefinitionSource::new(
        ACCOUNT.into(),
        CONTAINER.into(),
        KEY.into(),
        None,
        None,
        Some(AzureCredentials::Bearer("eyJ...token...".into())),
    );
    assert!(r.is_ok());
}

#[test]
fn custom_endpoint_accepted() {
    let r = AzureDefinitionSource::new(
        "devstoreaccount1".into(),
        CONTAINER.into(),
        KEY.into(),
        Some("http://127.0.0.1:10000/devstoreaccount1".into()),
        None,
        None,
    );
    assert!(r.is_ok());
}

#[test]
fn etag_quote_stripping() {
    assert_eq!(strip_etag_quotes("\"deadbeef\"".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("deadbeef".into()), "deadbeef");
    assert_eq!(strip_etag_quotes("\"\"".into()), "");
}

#[test]
fn credentials_debug_redacts() {
    for c in [
        AzureCredentials::AccessKey("super-secret".into()),
        AzureCredentials::SasToken("super-secret".into()),
        AzureCredentials::Bearer("super-secret".into()),
    ] {
        let dbg = format!("{c:?}");
        assert!(!dbg.contains("super-secret"));
        assert!(dbg.contains("<redacted>"));
    }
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
    let tar = build_tar(&[("service.cue", b"service"), ("cue.mod/module.cue", b"mod")]);
    let files = extract(Bytes::from(tar)).unwrap();
    assert_eq!(files.len(), 2);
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
