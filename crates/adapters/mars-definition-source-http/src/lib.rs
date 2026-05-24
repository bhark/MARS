//! HTTP(S) adapter for [`mars_definition_source::DefinitionSource`].
//!
//! Resolves a `RenderDefinition` payload by fetching a tarball (`.tar` or
//! `.tar.gz`, auto-detected by gzip magic) from an HTTP(S) URL. The adapter
//! issues conditional GETs using whichever validator the server emits:
//!
//!   * `ETag` -> sent back as `If-None-Match` on the next request.
//!   * `Last-Modified` -> sent back as `If-Modified-Since`.
//!
//! A 304 keeps the previous payload and is a no-op for `watch`. A 200 with a
//! new validator emits a [`Change`]; the revision identity is the (stripped)
//! ETag when present, else the server-supplied `Last-Modified`, else a
//! sha256 of the body.
//!
//! Optional on-disk cache: when a directory is configured the adapter stores
//! `<sha256(url)>.body` + `<sha256(url)>.meta.json` so a restart resumes from
//! the last 304-validated payload instead of re-downloading.
//!
//! Auth modes (mutually exclusive):
//!   * none (public URL)
//!   * HTTP basic (`username` + `password`) - requires https://
//!   * HTTP bearer (`Authorization: Bearer <token>`) - requires https://
//!
//! TLS uses rustls via reqwest's `rustls-tls` feature; a custom CA bundle
//! and / or client cert + key are layered via [`TlsBundle`].

#![deny(unsafe_code)]
#![deny(missing_docs)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_definition_source::{Change, DEFAULT_ENTRY, DefinitionModule, DefinitionSource, DefinitionSourceError};
use mars_definition_source_common as tarball;
use reqwest::header::{
    AUTHORIZATION, CACHE_CONTROL, ETAG, HeaderMap, HeaderName, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    LAST_MODIFIED,
};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tokio::sync::{Mutex, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tracing::warn;

mod auth;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

pub use auth::{HttpAuth, TlsBundle};

const DEFAULT_INTERVAL: Duration = Duration::from_secs(60);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

// small channel: watch only emits on validator delta, so consumer back-pressure
// at worst drops near-simultaneous duplicates.
const WATCH_CHANNEL_CAP: usize = 8;

/// Adapter that resolves a `RenderDefinition` payload by HTTP(S) GET.
#[derive(Clone)]
pub struct HttpDefinitionSource {
    inner: Arc<Inner>,
    state: Arc<Mutex<CacheState>>,
}

struct Inner {
    url: String,
    interval: Duration,
    client: Client,
    auth: HttpAuth,
    extra_headers: HeaderMap,
    cache_dir: Option<PathBuf>,
}

/// In-memory copy of the last successful response. Mirrored to disk when
/// `cache_dir` is set so a restart can resume conditional GETs.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct CacheEntry {
    etag: Option<String>,
    last_modified: Option<String>,
    body_sha: String,
}

#[derive(Default)]
struct CacheState {
    entry: Option<CacheEntry>,
    body: Option<Bytes>,
}

impl HttpDefinitionSource {
    /// Build the adapter. `interval = None` defaults to 60s. `cache_dir = None`
    /// disables the on-disk validator cache (memory-only for the process
    /// lifetime). When supplied, the directory must already exist; the
    /// adapter writes two files keyed by `sha256(url)`.
    pub fn new(
        url: String,
        interval: Option<Duration>,
        auth: HttpAuth,
        tls: Option<TlsBundle>,
        cache_dir: Option<PathBuf>,
        extra_headers: Vec<(String, String)>,
    ) -> Result<Self, HttpConfigError> {
        if url.trim().is_empty() {
            return Err(HttpConfigError::EmptyUrl);
        }
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(HttpConfigError::UnsupportedScheme);
        }
        auth.validate(&url)?;
        if let Some(t) = &tls {
            t.validate()?;
        }

        let mut headers = HeaderMap::new();
        for (k, v) in extra_headers {
            let name =
                HeaderName::try_from(k.as_str()).map_err(|_| HttpConfigError::InvalidHeaderName { name: k.clone() })?;
            let value = HeaderValue::try_from(v.as_str())
                .map_err(|_| HttpConfigError::InvalidHeaderValue { name: k.clone() })?;
            headers.insert(name, value);
        }

        let client = build_client(tls.as_ref())?;

        let state = match &cache_dir {
            Some(dir) => CacheState::load_from_disk(dir, &url),
            None => CacheState::default(),
        };

        Ok(Self {
            inner: Arc::new(Inner {
                url,
                interval: interval.unwrap_or(DEFAULT_INTERVAL),
                client,
                auth,
                extra_headers: headers,
                cache_dir,
            }),
            state: Arc::new(Mutex::new(state)),
        })
    }

    async fn fetch_once(&self) -> Result<(Bytes, String), DefinitionSourceError> {
        let prior = { self.state.lock().await.entry.clone() };
        let resp = self
            .build_request(Method::GET, prior.as_ref())
            .send()
            .await
            .map_err(|e| DefinitionSourceError::network("http get", e))?;
        let status = resp.status();

        if status == StatusCode::NOT_MODIFIED {
            let state = self.state.lock().await;
            return match (&state.body, &state.entry) {
                (Some(body), Some(entry)) => Ok((body.clone(), entry.revision())),
                _ => Err(DefinitionSourceError::Other {
                    message: "http server returned 304 but no cached body is available".into(),
                }),
            };
        }
        map_status(status, &self.inner.url)?;

        let (etag, last_modified) = entry_from_headers(resp.headers());
        let body = resp
            .bytes()
            .await
            .map_err(|e| DefinitionSourceError::network("http body", e))?;
        let entry = CacheEntry {
            etag,
            last_modified,
            body_sha: sha256_hex(&body),
        };
        let revision = entry.revision();

        let mut state = self.state.lock().await;
        state.entry = Some(entry.clone());
        state.body = Some(body.clone());
        drop(state);

        if let Some(dir) = &self.inner.cache_dir {
            entry.persist(dir, &self.inner.url, &body);
        }

        Ok((body, revision))
    }

    async fn poll_revision(&self) -> Result<String, DefinitionSourceError> {
        let prior = { self.state.lock().await.entry.clone() };
        let resp = self
            .build_request(Method::HEAD, prior.as_ref())
            .send()
            .await
            .map_err(|e| DefinitionSourceError::network("http head", e))?;
        let status = resp.status();

        if status == StatusCode::METHOD_NOT_ALLOWED {
            let (_, revision) = self.fetch_once().await?;
            return Ok(revision);
        }
        if status == StatusCode::NOT_MODIFIED
            && let Some(entry) = &prior
        {
            return Ok(entry.revision());
        }
        map_status(status, &self.inner.url)?;

        let (etag, last_modified) = entry_from_headers(resp.headers());
        let changed = match &prior {
            Some(p) => p.etag != etag || p.last_modified != last_modified,
            None => true,
        };
        if changed {
            let (_, revision) = self.fetch_once().await?;
            return Ok(revision);
        }
        Ok(prior.map(|p| p.revision()).unwrap_or_default())
    }

    fn build_request(&self, method: Method, prior: Option<&CacheEntry>) -> reqwest::RequestBuilder {
        let mut req = self
            .inner
            .client
            .request(method, &self.inner.url)
            .header(CACHE_CONTROL, "no-cache")
            .timeout(DEFAULT_REQUEST_TIMEOUT);

        for (k, v) in &self.inner.extra_headers {
            req = req.header(k, v);
        }
        match &self.inner.auth {
            HttpAuth::None => {}
            HttpAuth::Basic { username, password } => {
                req = req.basic_auth(username, Some(password));
            }
            HttpAuth::Bearer(token) => {
                if let Ok(v) = HeaderValue::from_str(&format!("Bearer {token}")) {
                    req = req.header(AUTHORIZATION, v);
                }
            }
        }
        if let Some(p) = prior {
            if let Some(et) = &p.etag
                && let Ok(v) = HeaderValue::from_str(et)
            {
                req = req.header(IF_NONE_MATCH, v);
            }
            if let Some(lm) = &p.last_modified
                && let Ok(v) = HeaderValue::from_str(lm)
            {
                req = req.header(IF_MODIFIED_SINCE, v);
            }
        }
        req
    }
}

#[async_trait]
impl DefinitionSource for HttpDefinitionSource {
    async fn fetch(&self) -> Result<DefinitionModule, DefinitionSourceError> {
        let (body, revision) = self.fetch_once().await?;
        let files = tarball::extract(body)?;
        if files.is_empty() {
            return Err(DefinitionSourceError::NotFound {
                what: format!("{}: tarball contained no files", self.inner.url),
            });
        }
        Ok(DefinitionModule {
            files,
            entry: DEFAULT_ENTRY.to_string(),
            revision,
        })
    }

    fn watch(&self) -> BoxStream<'static, Change> {
        let (tx, rx) = mpsc::channel::<Change>(WATCH_CHANNEL_CAP);
        let me = self.clone();
        let url = self.inner.url.clone();
        let interval = self.inner.interval;

        tokio::spawn(async move {
            let mut last_revision: Option<String> = None;
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tick.tick().await;
                let rev = match me.poll_revision().await {
                    Ok(r) => r,
                    Err(e) => {
                        warn!(target: "mars-definition-source-http", error = %e, %url, "http poll failed");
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

impl CacheEntry {
    fn revision(&self) -> String {
        if let Some(et) = &self.etag {
            return strip_etag_quotes(et.clone());
        }
        if let Some(lm) = &self.last_modified {
            return lm.clone();
        }
        self.body_sha.clone()
    }

    fn persist(&self, dir: &std::path::Path, url: &str, body: &[u8]) {
        let stem = cache_key(url);
        let meta_path = dir.join(format!("{stem}.meta.json"));
        let body_path = dir.join(format!("{stem}.body"));
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = atomic_write(&meta_path, &json);
        }
        let _ = atomic_write(&body_path, body);
    }
}

impl CacheState {
    fn load_from_disk(dir: &std::path::Path, url: &str) -> Self {
        let stem = cache_key(url);
        let meta_path = dir.join(format!("{stem}.meta.json"));
        let body_path = dir.join(format!("{stem}.body"));
        let Ok(meta_bytes) = std::fs::read(&meta_path) else {
            return Self::default();
        };
        let Ok(entry) = serde_json::from_slice::<CacheEntry>(&meta_bytes) else {
            return Self::default();
        };
        let Ok(body) = std::fs::read(&body_path) else {
            return Self::default();
        };
        if sha256_hex(&body) != entry.body_sha {
            return Self::default();
        }
        Self {
            entry: Some(entry),
            body: Some(Bytes::from(body)),
        }
    }
}

fn cache_key(url: &str) -> String {
    let h = sha2::Sha256::digest(url.as_bytes());
    let mut out = String::with_capacity(64);
    for b in h.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

fn build_client(tls: Option<&TlsBundle>) -> Result<Client, HttpConfigError> {
    let mut b = Client::builder().use_rustls_tls();
    if let Some(t) = tls {
        if let Some(ca) = &t.ca_cert {
            let cert = reqwest::Certificate::from_pem(ca).map_err(|e| HttpConfigError::TlsBuild(e.to_string()))?;
            b = b.add_root_certificate(cert);
        }
        if let (Some(cert), Some(key)) = (&t.client_cert, &t.client_key) {
            let mut bundle = Vec::with_capacity(cert.len() + key.len() + 1);
            bundle.extend_from_slice(cert);
            if !cert.ends_with(b"\n") {
                bundle.push(b'\n');
            }
            bundle.extend_from_slice(key);
            let id = reqwest::Identity::from_pem(&bundle).map_err(|e| HttpConfigError::TlsBuild(e.to_string()))?;
            b = b.identity(id);
        }
    }
    b.build().map_err(|e| HttpConfigError::TlsBuild(e.to_string()))
}

fn entry_from_headers(h: &HeaderMap) -> (Option<String>, Option<String>) {
    let etag = h.get(ETAG).and_then(|v| v.to_str().ok()).map(str::to_string);
    let last_modified = h.get(LAST_MODIFIED).and_then(|v| v.to_str().ok()).map(str::to_string);
    (etag, last_modified)
}

fn map_status(status: StatusCode, url: &str) -> Result<(), DefinitionSourceError> {
    if status.is_success() {
        return Ok(());
    }
    match status {
        StatusCode::NOT_FOUND => Err(DefinitionSourceError::NotFound { what: url.to_string() }),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(DefinitionSourceError::Auth {
            what: format!("{url}: {status}"),
        }),
        _ => Err(DefinitionSourceError::Other {
            message: format!("http {status} for {url}"),
        }),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let h = sha2::Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in h.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Strip surrounding quotes from an ETag (strong validators). Leaves
/// W/-prefixed weak validators alone.
fn strip_etag_quotes(mut s: String) -> String {
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        s.pop();
        s.remove(0);
    }
    s
}

/// Configuration errors raised at construction.
#[derive(Debug, thiserror::Error)]
pub enum HttpConfigError {
    /// `url` was empty or whitespace.
    #[error("http url must not be empty")]
    EmptyUrl,
    /// Scheme other than http:// or https://.
    #[error("http url must use http:// or https://")]
    UnsupportedScheme,
    /// Auth mode incompatible with the url scheme (e.g. basic over http://).
    #[error("auth mode incompatible with url scheme: {what}")]
    SchemeMismatch {
        /// Stable label of the mismatch.
        what: &'static str,
    },
    /// Auth credentials present but empty.
    #[error("auth credentials missing or empty: {what}")]
    EmptyCredentials {
        /// Which credential field was missing.
        what: &'static str,
    },
    /// Custom header name invalid.
    #[error("invalid header name: {name}")]
    InvalidHeaderName {
        /// The name that failed to parse.
        name: String,
    },
    /// Custom header value invalid.
    #[error("invalid header value for: {name}")]
    InvalidHeaderValue {
        /// The header name whose value failed to parse.
        name: String,
    },
    /// mTLS bundle empty or asymmetric.
    #[error("tls bundle: {what}")]
    TlsBundle {
        /// What was missing or malformed.
        what: &'static str,
    },
    /// reqwest rejected the client builder configuration (bad PEM, etc).
    #[error("tls build: {0}")]
    TlsBuild(String),
}

impl From<HttpConfigError> for DefinitionSourceError {
    fn from(e: HttpConfigError) -> Self {
        DefinitionSourceError::Other { message: e.to_string() }
    }
}
