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

// tarball extraction + path normalisation coverage lives in
// mars-definition-source-common::tests (shared with the other backends).
