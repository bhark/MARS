use std::io::Write;
use std::path::Path;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::auth::{BearerChallenge, parse_bearer_challenge};
use crate::tarball::{extract, normalise_tar_path};
use crate::{OciAuth, OciConfigError, OciDefinitionSource, TlsBundle, pick_tar_layer, sha256_hex};

const REGISTRY: &str = "ghcr.io";
const REPOSITORY: &str = "example/defs";
const REFERENCE: &str = "v1.0.0";

#[test]
fn rejects_empty_registry() {
    let r = OciDefinitionSource::new(
        "  ".into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::EmptyRegistry)));
}

#[test]
fn rejects_registry_with_scheme() {
    let r = OciDefinitionSource::new(
        "https://ghcr.io".into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::RegistryHasScheme)));
}

#[test]
fn rejects_empty_repository() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        String::new(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::EmptyRepository)));
}

#[test]
fn rejects_empty_reference() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        String::new(),
        None,
        OciAuth::None { plain_http: false },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::EmptyReference)));
}

#[test]
fn rejects_empty_basic_creds() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::Basic {
            username: "u".into(),
            password: String::new(),
            plain_http: false,
        },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::EmptyCredential { .. })));
}

#[test]
fn rejects_empty_bearer() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::Bearer {
            token: String::new(),
            plain_http: false,
        },
        None,
    );
    assert!(matches!(r, Err(OciConfigError::EmptyCredential { .. })));
}

#[test]
fn rejects_empty_tls_bundle() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        Some(TlsBundle::default()),
    );
    assert!(matches!(r, Err(OciConfigError::TlsBundle { .. })));
}

#[test]
fn rejects_asymmetric_tls_bundle() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        Some(TlsBundle {
            client_cert: Some(b"cert".to_vec()),
            client_key: None,
            ca_cert: None,
        }),
    );
    assert!(matches!(r, Err(OciConfigError::TlsBundle { .. })));
}

#[test]
fn anonymous_constructs() {
    let r = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        None,
    );
    assert!(r.is_ok());
}

#[test]
fn plain_http_constructs() {
    let r = OciDefinitionSource::new(
        "localhost:5000".into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: true },
        None,
    );
    assert!(r.is_ok());
    let s = r.unwrap();
    assert!(s.base_url().starts_with("http://"));
}

#[test]
fn https_default_for_constructed_url() {
    let s = OciDefinitionSource::new(
        REGISTRY.into(),
        REPOSITORY.into(),
        REFERENCE.into(),
        None,
        OciAuth::None { plain_http: false },
        None,
    )
    .unwrap();
    assert_eq!(
        s.manifest_url("sha256:abc"),
        "https://ghcr.io/v2/example/defs/manifests/sha256:abc",
    );
    assert_eq!(
        s.blob_url("sha256:abc"),
        "https://ghcr.io/v2/example/defs/blobs/sha256:abc"
    );
}

#[test]
fn parse_bearer_challenge_with_all_fields() {
    let h = r#"Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:library/alpine:pull""#;
    let got = parse_bearer_challenge(h).unwrap();
    assert_eq!(
        got,
        BearerChallenge {
            realm: "https://auth.docker.io/token".into(),
            service: Some("registry.docker.io".into()),
            scope: Some("repository:library/alpine:pull".into()),
        }
    );
}

#[test]
fn parse_bearer_challenge_realm_only() {
    let h = r#"Bearer realm="https://r/token""#;
    let got = parse_bearer_challenge(h).unwrap();
    assert_eq!(got.realm, "https://r/token");
    assert!(got.service.is_none());
    assert!(got.scope.is_none());
}

#[test]
fn parse_bearer_challenge_non_bearer_returns_none() {
    assert!(parse_bearer_challenge("Basic realm=\"x\"").is_none());
}

#[test]
fn parse_bearer_challenge_missing_realm_returns_none() {
    let h = r#"Bearer service="x""#;
    assert!(parse_bearer_challenge(h).is_none());
}

#[test]
fn pick_layer_prefers_tar_media_type() {
    use crate::Descriptor;
    let layers = vec![
        Descriptor {
            media_type: "application/vnd.oci.image.config.v1+json".into(),
            digest: "sha256:cfg".into(),
        },
        Descriptor {
            media_type: "application/vnd.oci.image.layer.v1.tar+gzip".into(),
            digest: "sha256:tar".into(),
        },
    ];
    let picked = pick_tar_layer(&layers).unwrap();
    assert_eq!(picked.digest, "sha256:tar");
}

#[test]
fn pick_layer_falls_back_to_first() {
    use crate::Descriptor;
    let layers = vec![Descriptor {
        media_type: "application/whatever".into(),
        digest: "sha256:only".into(),
    }];
    let picked = pick_tar_layer(&layers).unwrap();
    assert_eq!(picked.digest, "sha256:only");
}

#[test]
fn pick_layer_empty_returns_none() {
    let layers: Vec<crate::Descriptor> = vec![];
    assert!(pick_tar_layer(&layers).is_none());
}

#[test]
fn sha256_hex_is_lowercase_64_chars() {
    let h = sha256_hex(b"hello world");
    assert_eq!(h.len(), 64);
    assert!(h.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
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
