//! OCI registry adapter for [`mars_definition_source::DefinitionSource`].
//!
//! Pulls a `RenderDefinition` payload from an OCI registry following the
//! distribution-spec v2 HTTP API:
//!
//!   1. `GET /v2/<repo>/manifests/<reference>` with an OCI/Docker manifest
//!      `Accept`. Resolves the reference (tag or digest) into a manifest.
//!   2. Pick a layer whose `mediaType` looks like a tarball (`*tar*`); fall
//!      back to the first layer when only one is present.
//!   3. `GET /v2/<repo>/blobs/<digest>` to fetch the layer bytes.
//!   4. Treat the layer as a tarball (auto-detect gzip), extract files.
//!
//! Revision identity is the manifest digest (server-returned
//! `Docker-Content-Digest`, or the SHA-256 of the manifest body when the
//! header is absent). `watch` polls the manifest digest on the configured
//! interval and emits a [`Change`] only when it differs from the previously
//! observed value.
//!
//! Auth modes:
//!   * none (anonymous public registry)
//!   * HTTP basic (`username` + `password`) - works for Docker Hub, GHCR,
//!     ECR via static creds; for GHCR the password is a fine-grained PAT.
//!   * Bearer - registry-token flow: on first 401 with `WWW-Authenticate:
//!     Bearer realm=...`, the adapter exchanges credentials at the realm for
//!     a short-lived bearer and replays the request.
//!
//! TLS uses rustls via reqwest's `rustls` feature; mTLS / custom CA bundles
//! are layered via [`TlsBundle`].

#![deny(unsafe_code)]
#![deny(missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_definition_source::{Change, DEFAULT_ENTRY, DefinitionModule, DefinitionSource, DefinitionSourceError};
use mars_definition_source_common as tarball;
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderValue, WWW_AUTHENTICATE};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use sha2::Digest;
use tokio::sync::{Mutex, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tracing::warn;

mod auth;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

pub use auth::{OciAuth, TlsBundle};

const DEFAULT_INTERVAL: Duration = Duration::from_secs(60);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

// preferred manifest media types, in priority order. registries respond with
// the first acceptable; image-index (manifest list) is included so multi-arch
// references resolve to a usable manifest digest.
const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, \
     application/vnd.oci.image.index.v1+json, \
     application/vnd.docker.distribution.manifest.v2+json, \
     application/vnd.docker.distribution.manifest.list.v2+json";

const DOCKER_CONTENT_DIGEST: &str = "docker-content-digest";

// small channel: watch only emits on digest delta, so consumer back-pressure
// at worst drops near-simultaneous duplicates.
const WATCH_CHANNEL_CAP: usize = 8;

/// Adapter that resolves a `RenderDefinition` payload from an OCI registry artifact.
#[derive(Clone)]
pub struct OciDefinitionSource {
    inner: Arc<Inner>,
    state: Arc<Mutex<State>>,
}

struct Inner {
    registry: String,
    repository: String,
    reference: String,
    interval: Duration,
    client: Client,
    auth: OciAuth,
}

#[derive(Default)]
struct State {
    bearer: Option<String>,
}

impl OciDefinitionSource {
    /// Build the adapter. `registry` is the `host[:port]` (no scheme; https is
    /// always used unless `plain_http` is set via [`OciAuth`]). `repository`
    /// is the path component (e.g. `dagi/config`). `reference` is a tag
    /// (`v1.2.3`, `latest`) or a digest (`sha256:...`). `interval = None`
    /// defaults to 60s.
    pub fn new(
        registry: String,
        repository: String,
        reference: String,
        interval: Option<Duration>,
        auth: OciAuth,
        tls: Option<TlsBundle>,
    ) -> Result<Self, OciConfigError> {
        if registry.trim().is_empty() {
            return Err(OciConfigError::EmptyRegistry);
        }
        if registry.contains("://") {
            return Err(OciConfigError::RegistryHasScheme);
        }
        if repository.trim().is_empty() {
            return Err(OciConfigError::EmptyRepository);
        }
        if reference.trim().is_empty() {
            return Err(OciConfigError::EmptyReference);
        }
        auth.validate()?;
        if let Some(t) = &tls {
            t.validate()?;
        }

        let client = build_client(tls.as_ref(), auth.plain_http())?;

        Ok(Self {
            inner: Arc::new(Inner {
                registry,
                repository,
                reference,
                interval: interval.unwrap_or(DEFAULT_INTERVAL),
                client,
                auth,
            }),
            state: Arc::new(Mutex::new(State::default())),
        })
    }

    fn base_url(&self) -> String {
        let scheme = if self.inner.auth.plain_http() { "http" } else { "https" };
        format!("{scheme}://{}/v2/{}", self.inner.registry, self.inner.repository)
    }

    fn manifest_url(&self, reference: &str) -> String {
        format!("{}/manifests/{reference}", self.base_url())
    }

    fn blob_url(&self, digest: &str) -> String {
        format!("{}/blobs/{digest}", self.base_url())
    }

    async fn fetch_manifest(&self) -> Result<(Manifest, String, Bytes), DefinitionSourceError> {
        let url = self.manifest_url(&self.inner.reference);
        let resp = self.send(reqwest::Method::GET, &url, Some(MANIFEST_ACCEPT)).await?;
        let digest_header = resp
            .headers()
            .get(DOCKER_CONTENT_DIGEST)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body = resp
            .bytes()
            .await
            .map_err(|e| DefinitionSourceError::network("oci manifest body", e))?;

        let digest = digest_header.unwrap_or_else(|| format!("sha256:{}", sha256_hex(&body)));
        let manifest: Manifest = serde_json::from_slice(&body).map_err(|e| DefinitionSourceError::Decode {
            what: "oci manifest json",
            source: Box::new(e),
        })?;
        Ok((manifest, digest, body))
    }

    async fn fetch_blob(&self, digest: &str) -> Result<Bytes, DefinitionSourceError> {
        let url = self.blob_url(digest);
        let resp = self.send(reqwest::Method::GET, &url, None).await?;
        let body = resp
            .bytes()
            .await
            .map_err(|e| DefinitionSourceError::network("oci blob body", e))?;
        // verify the blob matches its requested digest. registries are normally
        // honest, but the wire is hostile.
        if let Some(rest) = digest.strip_prefix("sha256:") {
            let actual = sha256_hex(&body);
            if !actual.eq_ignore_ascii_case(rest) {
                return Err(DefinitionSourceError::Decode {
                    what: "oci blob digest mismatch",
                    source: Box::new(DigestMismatch {
                        expected: digest.to_string(),
                        actual: format!("sha256:{actual}"),
                    }),
                });
            }
        }
        Ok(body)
    }

    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        accept: Option<&str>,
    ) -> Result<reqwest::Response, DefinitionSourceError> {
        let first = self.build_request(method.clone(), url, accept).await?;
        let resp = first
            .send()
            .await
            .map_err(|e| DefinitionSourceError::network("oci request", e))?;

        if resp.status() != StatusCode::UNAUTHORIZED {
            return validate_status(resp, url);
        }
        // attempt bearer exchange if the server pointed at a realm
        let challenge = resp
            .headers()
            .get(WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let Some(challenge) = challenge else {
            return Err(DefinitionSourceError::Auth {
                what: format!("{url}: 401 without WWW-Authenticate"),
            });
        };
        let bearer = self.exchange_bearer(&challenge).await?;
        {
            let mut state = self.state.lock().await;
            state.bearer = Some(bearer);
        }
        let retry = self.build_request(method, url, accept).await?;
        let resp = retry
            .send()
            .await
            .map_err(|e| DefinitionSourceError::network("oci retry", e))?;
        validate_status(resp, url)
    }

    async fn build_request(
        &self,
        method: reqwest::Method,
        url: &str,
        accept: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, DefinitionSourceError> {
        let mut req = self.inner.client.request(method, url).timeout(DEFAULT_REQUEST_TIMEOUT);
        if let Some(a) = accept
            && let Ok(v) = HeaderValue::from_str(a)
        {
            req = req.header(ACCEPT, v);
        }
        let bearer = { self.state.lock().await.bearer.clone() };
        if let Some(b) = bearer {
            if let Ok(v) = HeaderValue::from_str(&format!("Bearer {b}")) {
                req = req.header(AUTHORIZATION, v);
            }
        } else {
            match &self.inner.auth {
                OciAuth::None { .. } => {}
                OciAuth::Basic { username, password, .. } => {
                    req = req.basic_auth(username, Some(password));
                }
                OciAuth::Bearer { token, .. } => {
                    if let Ok(v) = HeaderValue::from_str(&format!("Bearer {token}")) {
                        req = req.header(AUTHORIZATION, v);
                    }
                }
            }
        }
        Ok(req)
    }

    async fn exchange_bearer(&self, challenge: &str) -> Result<String, DefinitionSourceError> {
        let parsed = auth::parse_bearer_challenge(challenge).ok_or_else(|| DefinitionSourceError::Auth {
            what: format!("could not parse WWW-Authenticate: {challenge}"),
        })?;
        let mut req = self.inner.client.get(&parsed.realm).timeout(DEFAULT_REQUEST_TIMEOUT);
        if let Some(service) = &parsed.service {
            req = req.query(&[("service", service.as_str())]);
        }
        if let Some(scope) = &parsed.scope {
            req = req.query(&[("scope", scope.as_str())]);
        }
        match &self.inner.auth {
            OciAuth::Basic { username, password, .. } => {
                req = req.basic_auth(username, Some(password));
            }
            OciAuth::Bearer { token, .. } => {
                if let Ok(v) = HeaderValue::from_str(&format!("Bearer {token}")) {
                    req = req.header(AUTHORIZATION, v);
                }
            }
            OciAuth::None { .. } => {}
        }
        let resp = req
            .send()
            .await
            .map_err(|e| DefinitionSourceError::network("oci token exchange", e))?;
        if !resp.status().is_success() {
            return Err(DefinitionSourceError::Auth {
                what: format!("oci token endpoint returned {}", resp.status()),
            });
        }
        let token: TokenResponse = resp.json().await.map_err(|e| DefinitionSourceError::Decode {
            what: "oci token json",
            source: Box::new(e),
        })?;
        token
            .access_token
            .or(token.token)
            .ok_or_else(|| DefinitionSourceError::Auth {
                what: "oci token response missing token / access_token".into(),
            })
    }
}

fn validate_status(resp: reqwest::Response, url: &str) -> Result<reqwest::Response, DefinitionSourceError> {
    let s = resp.status();
    if s.is_success() {
        return Ok(resp);
    }
    Err(match s {
        StatusCode::NOT_FOUND => DefinitionSourceError::NotFound { what: url.to_string() },
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DefinitionSourceError::Auth {
            what: format!("{url}: {s}"),
        },
        _ => DefinitionSourceError::Other {
            message: format!("oci {s} for {url}"),
        },
    })
}

#[async_trait]
impl DefinitionSource for OciDefinitionSource {
    async fn fetch(&self) -> Result<DefinitionModule, DefinitionSourceError> {
        let (mut manifest, digest, body) = self.fetch_manifest().await?;
        // manifest list: pick the first inner manifest and recurse one level.
        if let Some(manifests) = manifest.manifests.take() {
            let first = manifests
                .into_iter()
                .next()
                .ok_or_else(|| DefinitionSourceError::NotFound {
                    what: format!("oci index {digest} has no inner manifests"),
                })?;
            let inner_url = self.manifest_url(&first.digest);
            let resp = self
                .send(reqwest::Method::GET, &inner_url, Some(MANIFEST_ACCEPT))
                .await?;
            let body = resp
                .bytes()
                .await
                .map_err(|e| DefinitionSourceError::network("oci inner manifest", e))?;
            manifest = serde_json::from_slice::<Manifest>(&body).map_err(|e| DefinitionSourceError::Decode {
                what: "oci inner manifest json",
                source: Box::new(e),
            })?;
        }
        let _ = body;

        let layer = pick_tar_layer(&manifest.layers).ok_or_else(|| DefinitionSourceError::NotFound {
            what: format!("oci manifest {digest} has no tarball layer"),
        })?;
        let blob = self.fetch_blob(&layer.digest).await?;
        let files = tarball::extract(blob)?;
        if files.is_empty() {
            return Err(DefinitionSourceError::NotFound {
                what: format!("oci layer {} contained no files", layer.digest),
            });
        }
        Ok(DefinitionModule {
            files,
            entry: DEFAULT_ENTRY.to_string(),
            revision: digest,
        })
    }

    fn watch(&self) -> BoxStream<'static, Change> {
        let (tx, rx) = mpsc::channel::<Change>(WATCH_CHANNEL_CAP);
        let me = self.clone();
        let interval = self.inner.interval;

        tokio::spawn(async move {
            let mut last_revision: Option<String> = None;
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tick.tick().await;
                let rev = match me.fetch_manifest().await {
                    Ok((_, d, _)) => d,
                    Err(e) => {
                        warn!(target: "mars-definition-source-oci", error = %e, "oci poll failed");
                        continue;
                    }
                };
                if last_revision.as_deref() == Some(rev.as_str()) {
                    continue;
                }
                last_revision = Some(rev.clone());
                if tx.send(Change { revision: rev }).await.is_err() {
                    break;
                }
            }
        });

        ReceiverStream::new(rx).boxed()
    }
}

fn build_client(tls: Option<&TlsBundle>, plain_http: bool) -> Result<Client, OciConfigError> {
    let mut b = Client::builder().use_rustls_tls();
    if let Some(t) = tls {
        if let Some(ca) = &t.ca_cert {
            let cert = reqwest::Certificate::from_pem(ca).map_err(|e| OciConfigError::TlsBuild(e.to_string()))?;
            b = b.add_root_certificate(cert);
        }
        if let (Some(cert), Some(key)) = (&t.client_cert, &t.client_key) {
            let mut bundle = Vec::with_capacity(cert.len() + key.len() + 1);
            bundle.extend_from_slice(cert);
            if !cert.ends_with(b"\n") {
                bundle.push(b'\n');
            }
            bundle.extend_from_slice(key);
            let id = reqwest::Identity::from_pem(&bundle).map_err(|e| OciConfigError::TlsBuild(e.to_string()))?;
            b = b.identity(id);
        }
    }
    let _ = plain_http; // surfaced via base_url(); reqwest itself is scheme-agnostic.
    b.build().map_err(|e| OciConfigError::TlsBuild(e.to_string()))
}

fn pick_tar_layer(layers: &[Descriptor]) -> Option<&Descriptor> {
    layers
        .iter()
        .find(|d| d.media_type.contains("tar"))
        .or_else(|| layers.first())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let h = sha2::Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in h.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[derive(Debug, Deserialize)]
struct Manifest {
    #[serde(default)]
    layers: Vec<Descriptor>,
    // present on manifest-list / image-index responses
    manifests: Option<Vec<Descriptor>>,
}

#[derive(Debug, Deserialize)]
struct Descriptor {
    #[serde(rename = "mediaType", default)]
    media_type: String,
    digest: String,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    token: Option<String>,
}

/// Configuration errors raised at construction.
#[derive(Debug, thiserror::Error)]
pub enum OciConfigError {
    /// `registry` was empty or whitespace.
    #[error("oci registry must not be empty")]
    EmptyRegistry,
    /// `registry` included a scheme (we add https:// / http:// ourselves).
    #[error("oci registry must be host[:port], not a full URL")]
    RegistryHasScheme,
    /// `repository` was empty or whitespace.
    #[error("oci repository must not be empty")]
    EmptyRepository,
    /// `reference` was empty or whitespace.
    #[error("oci reference (tag or digest) must not be empty")]
    EmptyReference,
    /// Auth credentials present but empty.
    #[error("oci credential empty: {what}")]
    EmptyCredential {
        /// Which credential field was empty.
        what: &'static str,
    },
    /// mTLS bundle empty or asymmetric.
    #[error("tls bundle: {what}")]
    TlsBundle {
        /// What was missing or malformed.
        what: &'static str,
    },
    /// reqwest rejected the client builder configuration.
    #[error("tls build: {0}")]
    TlsBuild(String),
}

impl From<OciConfigError> for DefinitionSourceError {
    fn from(e: OciConfigError) -> Self {
        DefinitionSourceError::Other { message: e.to_string() }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("oci blob digest mismatch: expected {expected}, got {actual}")]
struct DigestMismatch {
    expected: String,
    actual: String,
}
