#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use super::*;
use crate::crd::definition::{AzureRef, ConfigMapRef, GcsRef, GitRef, GitRevision, HttpRef, OciRef, S3Ref, SecretRef};

fn bytes(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn make_bundle(name: &str, entries: &[(&str, &str)]) -> ResolvedSecret {
    let mut data: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (k, v) in entries {
        data.insert((*k).into(), bytes(v));
    }
    ResolvedSecret {
        name: name.into(),
        data,
    }
}

fn spec_inline(payload: &str) -> DefinitionSpec {
    let mut files = BTreeMap::new();
    files.insert("service.cue".to_string(), payload.to_string());
    DefinitionSpec {
        inline: Some(files),
        ..Default::default()
    }
}

fn spec_config_map(name: &str, entry: &str) -> DefinitionSpec {
    DefinitionSpec {
        config_map_ref: Some(ConfigMapRef {
            name: name.into(),
            entry: Some(entry.into()),
        }),
        ..Default::default()
    }
}

fn spec_git_https(secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        git_ref: Some(GitRef {
            url: "https://example.com/repo.git".into(),
            git_ref: GitRevision {
                branch: Some("main".into()),
                ..Default::default()
            },
            path: "def.yaml".into(),
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

fn spec_git_ssh(secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        git_ref: Some(GitRef {
            url: "git@example.com:org/repo.git".into(),
            git_ref: GitRevision {
                branch: Some("main".into()),
                ..Default::default()
            },
            path: "def.yaml".into(),
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

fn spec_s3(secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        s3_ref: Some(S3Ref {
            endpoint: None,
            region: "us-east-1".into(),
            bucket: "defs".into(),
            key: "def.yaml".into(),
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

// Box<dyn DefinitionSource> has no Debug, so .expect_err/.unwrap don't compile.
// helpers narrow the result before assertion.
fn err_of(res: Result<Box<dyn DefinitionSource>, ResolveError>) -> ResolveError {
    match res {
        Ok(_) => panic!("expected Err, got Ok"),
        Err(e) => e,
    }
}

fn ok_of(res: Result<Box<dyn DefinitionSource>, ResolveError>) {
    if let Err(e) = res {
        panic!("expected Ok, got Err: {e:?}");
    }
}

// ---- variant detection ------------------------------------------------------

#[test]
fn zero_variants_rejected() {
    let spec = DefinitionSpec::default();
    let err = err_of(resolve_from_resolved(&spec, None));
    assert!(matches!(err, ResolveError::ExactlyOneVariant { got: 0 }));
}

#[test]
fn two_variants_rejected() {
    let mut spec = spec_inline("hello");
    spec.config_map_ref = Some(ConfigMapRef {
        name: "x".into(),
        entry: Some("y".into()),
    });
    let err = err_of(resolve_from_resolved(&spec, None));
    assert!(matches!(err, ResolveError::ExactlyOneVariant { got: 2 }));
}

#[test]
fn inline_dispatches() {
    let spec = spec_inline("service: {}\n");
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn configmap_unreachable_via_pure_dispatch() {
    // configmap path is owned by resolve(), which has the kube client + ns.
    // pure dispatch falls through to the safety-belt error.
    let spec = spec_config_map("dagi-def", "definition.yaml");
    let err = err_of(resolve_from_resolved(&spec, None));
    assert!(matches!(err, ResolveError::ExactlyOneVariant { .. }));
}

// ---- git auth disambiguation -----------------------------------------------

#[test]
fn git_no_secret_is_public_no_tls() {
    let spec = spec_git_https(None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn git_ssh_bundle_selects_ssh() {
    let bundle = make_bundle(
        "git-ssh",
        &[
            ("identity", "PRIVATE"),
            ("identity.pub", "PUBLIC"),
            ("known_hosts", "example.com ssh-ed25519 AAAA"),
        ],
    );
    let (auth, tls) = git_auth_from_bundle(Some(&bundle), true).expect("ssh ok");
    assert!(matches!(auth, GitAuth::SshKey { .. }));
    assert!(tls.is_none());
}

#[test]
fn git_basic_bundle_selects_basic() {
    let bundle = make_bundle("git-basic", &[("username", "alice"), ("password", "hunter2")]);
    let (auth, _) = git_auth_from_bundle(Some(&bundle), true).expect("basic ok");
    assert!(matches!(auth, GitAuth::BasicAuth { .. }));
}

#[test]
fn git_bearer_bundle_selects_bearer() {
    let bundle = make_bundle("git-bearer", &[("bearerToken", "ghp_xxx")]);
    let (auth, _) = git_auth_from_bundle(Some(&bundle), true).expect("bearer ok");
    assert!(matches!(auth, GitAuth::BearerToken(_)));
}

#[test]
fn git_mixed_modes_rejected() {
    let bundle = make_bundle(
        "mixed",
        &[
            ("identity", "k"),
            ("identity.pub", "p"),
            ("known_hosts", "h"),
            ("username", "u"),
            ("password", "p"),
        ],
    );
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingGitAuthModes { .. }));
}

#[test]
fn git_ssh_plus_bearer_rejected() {
    let bundle = make_bundle(
        "ssh-bearer",
        &[
            ("identity", "k"),
            ("identity.pub", "p"),
            ("known_hosts", "h"),
            ("bearerToken", "t"),
        ],
    );
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingGitAuthModes { .. }));
}

#[test]
fn git_basic_plus_bearer_rejected() {
    let bundle = make_bundle(
        "basic-bearer",
        &[("username", "u"), ("password", "p"), ("bearerToken", "t")],
    );
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingGitAuthModes { .. }));
}

#[test]
fn git_all_three_modes_rejected() {
    let bundle = make_bundle(
        "all-three",
        &[
            ("identity", "k"),
            ("identity.pub", "p"),
            ("known_hosts", "h"),
            ("username", "u"),
            ("password", "p"),
            ("bearerToken", "t"),
        ],
    );
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingGitAuthModes { secret } if secret == "all-three"));
}

#[test]
fn git_partial_ssh_plus_basic_still_conflicts() {
    // a single ssh key being present (even without the full bundle) is
    // enough to register as "ssh mode set"; combined with basic auth keys
    // this must trip the conflict guard before missing-field validation runs.
    let bundle = make_bundle(
        "partial-ssh-basic",
        &[("identity", "k"), ("username", "u"), ("password", "p")],
    );
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingGitAuthModes { .. }));
}

#[test]
fn git_ca_only_yields_public_plus_tls_ca() {
    let bundle = make_bundle("ca-only", &[("ca.crt", "-----BEGIN CERTIFICATE-----")]);
    let (auth, tls) = git_auth_from_bundle(Some(&bundle), true).expect("ca-only ok");
    assert!(matches!(auth, GitAuth::None));
    let tls = tls.expect("tls bundle");
    assert!(tls.ca_cert.is_some());
    assert!(tls.client_cert.is_none());
    assert!(tls.client_key.is_none());
}

#[test]
fn git_mtls_with_basic_auth_layers_correctly() {
    let bundle = make_bundle(
        "mtls-basic",
        &[
            ("username", "alice"),
            ("password", "hunter2"),
            ("tls.crt", "CERT"),
            ("tls.key", "KEY"),
            ("ca.crt", "CA"),
        ],
    );
    let (auth, tls) = git_auth_from_bundle(Some(&bundle), true).expect("layered ok");
    assert!(matches!(auth, GitAuth::BasicAuth { .. }));
    let tls = tls.expect("tls bundle");
    assert!(tls.client_cert.is_some() && tls.client_key.is_some() && tls.ca_cert.is_some());
}

#[test]
fn git_ssh_missing_key_yields_field_missing() {
    let bundle = make_bundle("partial-ssh", &[("identity", "k"), ("identity.pub", "p")]);
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must require known_hosts");
    assert!(matches!(err, ResolveError::SecretFieldMissing { field, .. } if field == "known_hosts"));
}

#[test]
fn git_basic_missing_password_yields_field_missing() {
    let bundle = make_bundle("partial-basic", &[("username", "alice")]);
    let err = git_auth_from_bundle(Some(&bundle), true).expect_err("must require password");
    assert!(matches!(err, ResolveError::SecretFieldMissing { field, .. } if field == "password"));
}

// ---- git revision selection -------------------------------------------------

#[test]
fn git_revision_zero_set_rejected() {
    let rev = GitRevision::default();
    assert!(matches!(git_reference(&rev), Err(ResolveError::ExactlyOneGitRevision)));
}

#[test]
fn git_revision_two_set_rejected() {
    let rev = GitRevision {
        branch: Some("main".into()),
        tag: Some("v1".into()),
        commit: None,
    };
    assert!(matches!(git_reference(&rev), Err(ResolveError::ExactlyOneGitRevision)));
}

#[test]
fn git_revision_branch_resolves() {
    let rev = GitRevision {
        branch: Some("main".into()),
        ..Default::default()
    };
    assert_eq!(git_reference(&rev).unwrap(), GitReference::Branch("main".into()));
}

#[test]
fn git_revision_tag_resolves() {
    let rev = GitRevision {
        tag: Some("v1.2.3".into()),
        ..Default::default()
    };
    assert_eq!(git_reference(&rev).unwrap(), GitReference::Tag("v1.2.3".into()));
}

#[test]
fn git_revision_commit_resolves() {
    let rev = GitRevision {
        commit: Some("deadbeef".into()),
        ..Default::default()
    };
    assert_eq!(git_reference(&rev).unwrap(), GitReference::Commit("deadbeef".into()));
}

// ---- s3 credential handling -------------------------------------------------

#[test]
fn s3_no_secret_yields_none_credentials() {
    assert!(s3_credentials_from_bundle(None, false).expect("none ok").is_none());
}

#[test]
fn s3_full_credentials() {
    let bundle = make_bundle("s3-creds", &[("accessKey", "AKIA"), ("secretKey", "SECRET")]);
    let creds = s3_credentials_from_bundle(Some(&bundle), true)
        .expect("full ok")
        .expect("creds present");
    assert_eq!(creds.access_key, "AKIA");
    assert_eq!(creds.secret_key, "SECRET");
    assert!(creds.session_token.is_none());
}

#[test]
fn s3_credentials_with_session_token() {
    let bundle = make_bundle(
        "s3-sts",
        &[
            ("accessKey", "AKIA"),
            ("secretKey", "SECRET"),
            ("sessionToken", "TOKEN"),
        ],
    );
    let creds = s3_credentials_from_bundle(Some(&bundle), true)
        .expect("ok")
        .expect("creds");
    assert_eq!(creds.session_token.as_deref(), Some("TOKEN"));
}

#[test]
fn s3_partial_credentials_rejected() {
    let bundle = make_bundle("partial-s3", &[("accessKey", "AKIA")]);
    let err = s3_credentials_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::IncompleteS3Credentials { .. }));
}

#[test]
fn s3_empty_bundle_rejected() {
    let bundle = make_bundle("empty-s3", &[]);
    let err = s3_credentials_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::IncompleteS3Credentials { .. }));
}

// ---- pure-dispatch end-to-end for credentialed variants --------------------

#[test]
fn git_dispatch_public_https() {
    let spec = spec_git_https(None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn git_dispatch_ssh_bundle() {
    let spec = spec_git_ssh(Some("git-ssh"));
    let bundle = make_bundle(
        "git-ssh",
        &[
            ("identity", "PRIVATE"),
            ("identity.pub", "PUBLIC"),
            ("known_hosts", "example.com ssh-ed25519 AAAA"),
        ],
    );
    ok_of(resolve_from_resolved(&spec, Some(bundle)));
}

#[test]
fn s3_dispatch_with_credentials() {
    let spec = spec_s3(Some("s3-creds"));
    let bundle = make_bundle("s3-creds", &[("accessKey", "AKIA"), ("secretKey", "SECRET")]);
    ok_of(resolve_from_resolved(&spec, Some(bundle)));
}

#[test]
fn s3_dispatch_default_chain_when_no_secret() {
    let spec = spec_s3(None);
    ok_of(resolve_from_resolved(&spec, None));
}

// ---- interval parsing -------------------------------------------------------

#[test]
fn interval_none_passes_through() {
    assert!(parse_optional_interval(None).unwrap().is_none());
}

#[test]
fn interval_humantime_parses() {
    let d = parse_optional_interval(Some("30s")).unwrap().unwrap();
    assert_eq!(d, std::time::Duration::from_secs(30));
}

#[test]
fn interval_invalid_rejected() {
    let err = parse_optional_interval(Some("not-a-duration")).expect_err("must reject");
    assert!(matches!(err, ResolveError::InvalidInterval { .. }));
}

// ---- http / gcs / azure / oci dispatch -------------------------------------

fn spec_http(url: &str, secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        http_ref: Some(HttpRef {
            url: url.into(),
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

fn spec_gcs(secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        gcs_ref: Some(GcsRef {
            bucket: "mars-defs".into(),
            key: "def.tar.gz".into(),
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

fn spec_azure(secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        azure_ref: Some(AzureRef {
            account: "marsacct".into(),
            container: "defs".into(),
            key: "def.tar.gz".into(),
            endpoint: None,
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

fn spec_oci(plain_http: bool, secret_ref: Option<&str>) -> DefinitionSpec {
    DefinitionSpec {
        oci_ref: Some(OciRef {
            registry: "registry.example.com".into(),
            repository: "org/mars-defs".into(),
            reference: "v1".into(),
            plain_http,
            interval: None,
            secret_ref: secret_ref.map(|n| SecretRef { name: n.into() }),
        }),
        ..Default::default()
    }
}

#[test]
fn http_no_secret_is_public() {
    let spec = spec_http("https://defs.example.com/mod.tar.gz", None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn http_basic_bundle_selects_basic() {
    let bundle = make_bundle("http-basic", &[("username", "alice"), ("password", "hunter2")]);
    let (auth, _) = http_auth_from_bundle(Some(&bundle), true).expect("basic ok");
    assert!(matches!(auth, HttpAuth::Basic { .. }));
}

#[test]
fn http_bearer_bundle_selects_bearer() {
    let bundle = make_bundle("http-bearer", &[("bearerToken", "t")]);
    let (auth, _) = http_auth_from_bundle(Some(&bundle), true).expect("bearer ok");
    assert!(matches!(auth, HttpAuth::Bearer(_)));
}

#[test]
fn http_mixed_modes_rejected() {
    let bundle = make_bundle("mixed", &[("username", "u"), ("password", "p"), ("bearerToken", "t")]);
    let err = http_auth_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingHttpAuthModes { .. }));
}

#[test]
fn http_tls_only_bundle_yields_none_auth_with_tls() {
    let bundle = make_bundle(
        "tls-only",
        &[("tls.crt", "CERTPEM"), ("tls.key", "KEYPEM"), ("ca.crt", "CAPEM")],
    );
    let (auth, tls) = http_auth_from_bundle(Some(&bundle), true).expect("tls-only ok");
    assert!(matches!(auth, HttpAuth::None));
    let tls = tls.expect("tls bundle present");
    assert!(tls.client_cert.is_some() && tls.client_key.is_some() && tls.ca_cert.is_some());
}

#[test]
fn gcs_no_secret_is_default_chain() {
    let spec = spec_gcs(None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn gcs_service_account_bundle_selects_inline_json() {
    // a real RSA private key is required by object_store::gcp at build time,
    // so we exercise the credential-decoding helper directly rather than
    // routing through the dispatcher (which would try to construct the
    // adapter and fail on the dummy key).
    let bundle = make_bundle("gcs-sa", &[("serviceAccountKey", "{}")]);
    let creds = gcs_credentials_from_bundle(Some(&bundle), true).expect("sa ok");
    let creds = creds.expect("inline json");
    assert!(matches!(creds, GcsCredentials::ServiceAccountJson(_)));
}

#[test]
fn gcs_bundle_without_known_keys_falls_back_to_chain() {
    let bundle = make_bundle("gcs-empty", &[("unrelated", "x")]);
    let creds = gcs_credentials_from_bundle(Some(&bundle), true).expect("none ok");
    assert!(creds.is_none());
}

#[test]
fn azure_access_key_bundle_selects_access_key() {
    let bundle = make_bundle("az-ak", &[("accessKey", "abc")]);
    let creds = azure_credentials_from_bundle(Some(&bundle), true).expect("ak ok");
    assert!(matches!(creds, Some(AzureCredentials::AccessKey(_))));
}

#[test]
fn azure_sas_token_bundle_selects_sas() {
    let bundle = make_bundle("az-sas", &[("sasToken", "sv=2024")]);
    let creds = azure_credentials_from_bundle(Some(&bundle), true).expect("sas ok");
    assert!(matches!(creds, Some(AzureCredentials::SasToken(_))));
}

#[test]
fn azure_bearer_bundle_selects_bearer() {
    let bundle = make_bundle("az-bearer", &[("bearerToken", "t")]);
    let creds = azure_credentials_from_bundle(Some(&bundle), true).expect("bearer ok");
    assert!(matches!(creds, Some(AzureCredentials::Bearer(_))));
}

#[test]
fn azure_mixed_modes_rejected() {
    let bundle = make_bundle("az-mixed", &[("accessKey", "a"), ("sasToken", "s")]);
    let err = azure_credentials_from_bundle(Some(&bundle), true).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingAzureAuthModes { .. }));
}

#[test]
fn azure_dispatch_with_emulator_skipped_for_dispatcher_uses_account() {
    // dispatcher only verifies the wiring; the adapter accepts a real account
    // without touching the network until fetch.
    let spec = spec_azure(None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn oci_no_secret_is_anonymous() {
    let spec = spec_oci(false, None);
    ok_of(resolve_from_resolved(&spec, None));
}

#[test]
fn oci_plain_http_threaded_into_auth() {
    let (auth, _) = oci_auth_from_bundle(None, false, true).expect("anon ok");
    match auth {
        OciAuth::None { plain_http } => assert!(plain_http),
        other => panic!("expected None auth, got {other:?}"),
    }
}

#[test]
fn oci_basic_bundle_selects_basic_carries_plain_http() {
    let bundle = make_bundle("oci-basic", &[("username", "u"), ("password", "p")]);
    let (auth, _) = oci_auth_from_bundle(Some(&bundle), true, true).expect("basic ok");
    match auth {
        OciAuth::Basic { plain_http, .. } => assert!(plain_http),
        other => panic!("expected Basic auth, got {other:?}"),
    }
}

#[test]
fn oci_mixed_modes_rejected() {
    let bundle = make_bundle(
        "oci-mixed",
        &[("username", "u"), ("password", "p"), ("bearerToken", "t")],
    );
    let err = oci_auth_from_bundle(Some(&bundle), true, false).expect_err("must reject");
    assert!(matches!(err, ResolveError::ConflictingOciAuthModes { .. }));
}

#[test]
fn http_dispatch_with_basic_bundle() {
    let spec = spec_http("https://defs.example.com/mod.tar.gz", Some("creds"));
    let bundle = make_bundle("creds", &[("username", "u"), ("password", "p")]);
    ok_of(resolve_from_resolved(&spec, Some(bundle)));
}

#[test]
fn azure_dispatch_with_access_key_bundle() {
    let spec = spec_azure(Some("az-creds"));
    let bundle = make_bundle("az-creds", &[("accessKey", "dGVzdA==")]);
    ok_of(resolve_from_resolved(&spec, Some(bundle)));
}

#[test]
fn oci_dispatch_with_basic_bundle() {
    let spec = spec_oci(false, Some("oci-creds"));
    let bundle = make_bundle("oci-creds", &[("username", "u"), ("password", "p")]);
    ok_of(resolve_from_resolved(&spec, Some(bundle)));
}
