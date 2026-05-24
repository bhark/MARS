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

// tarball extraction + path normalisation coverage lives in
// mars-definition-source-common::tests (shared with the other backends).
