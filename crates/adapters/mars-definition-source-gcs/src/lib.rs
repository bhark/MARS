//! Google Cloud Storage adapter for [`mars_definition_source::DefinitionSource`].
//!
//! Resolves a `RenderDefinition` payload from a single object key in a GCS
//! bucket via the shared `object_store` crate (`gcp` feature). The object at
//! `key` is treated as a tarball (`.tar` or `.tar.gz`, auto-detected by
//! gzip magic) containing a CUE module; the adapter extracts every regular
//! file in-memory and returns them as a multi-file [`DefinitionModule`].
//! `watch` polls the object's ETag (`md5_hash` surfaced via object_store)
//! on the configured interval and emits a [`Change`] only when it differs
//! from the previously observed value.
//!
//! Credentials: when no explicit service-account JSON is supplied the adapter
//! falls back to `object_store`'s default credential chain (env vars,
//! application-default credentials, GCE metadata service). An explicit
//! [`GcsCredentials::ServiceAccountJson`] short-circuits the chain.

#![deny(unsafe_code)]
#![deny(missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_definition_source::{Change, DEFAULT_ENTRY, DefinitionModule, DefinitionSource, DefinitionSourceError};
use mars_definition_source_common as tarball;
use object_store::gcp::GoogleCloudStorageBuilder;
use object_store::path::Path as OsPath;
use object_store::{ObjectStore as OsStore, ObjectStoreExt};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tracing::warn;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

const DEFAULT_INTERVAL: Duration = Duration::from_secs(60);

// small channel: watch only emits on ETag delta, so consumer back-pressure at
// worst drops near-simultaneous duplicates.
const WATCH_CHANNEL_CAP: usize = 8;

/// GCS credential bundle. `None` -> default credential chain
/// (env vars, application-default credentials, GCE metadata).
#[derive(Clone)]
pub enum GcsCredentials {
    /// Inline service-account JSON (the raw key file content).
    ServiceAccountJson(String),
    /// Path to a service-account JSON file on the local filesystem.
    ServiceAccountPath(std::path::PathBuf),
}

impl std::fmt::Debug for GcsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServiceAccountJson(_) => f.debug_tuple("ServiceAccountJson").field(&"<redacted>").finish(),
            Self::ServiceAccountPath(p) => f.debug_tuple("ServiceAccountPath").field(p).finish(),
        }
    }
}

/// Adapter that resolves a `RenderDefinition` payload from a GCS bucket.
#[derive(Clone)]
pub struct GcsDefinitionSource {
    inner: Arc<Inner>,
}

struct Inner {
    bucket: String,
    key: String,
    interval: Duration,
    backend: Arc<dyn OsStore>,
}

impl GcsDefinitionSource {
    /// Build the adapter. `credentials = None` falls back to `object_store`'s
    /// default GCS credential chain. `interval = None` defaults to 60s.
    pub fn new(
        bucket: String,
        key: String,
        interval: Option<Duration>,
        credentials: Option<GcsCredentials>,
    ) -> Result<Self, GcsConfigError> {
        if bucket.trim().is_empty() {
            return Err(GcsConfigError::EmptyBucket);
        }
        if key.trim().is_empty() {
            return Err(GcsConfigError::EmptyKey);
        }

        let mut b = GoogleCloudStorageBuilder::new().with_bucket_name(&bucket);
        if let Some(c) = credentials {
            b = match c {
                GcsCredentials::ServiceAccountJson(json) => {
                    if json.trim().is_empty() {
                        return Err(GcsConfigError::EmptyServiceAccount);
                    }
                    b.with_service_account_key(json)
                }
                GcsCredentials::ServiceAccountPath(path) => {
                    let s = path.to_string_lossy().into_owned();
                    if s.trim().is_empty() {
                        return Err(GcsConfigError::EmptyServiceAccount);
                    }
                    b.with_service_account_path(s)
                }
            };
        }
        let backend = b.build().map_err(|e| GcsConfigError::Build(e.to_string()))?;

        Ok(Self {
            inner: Arc::new(Inner {
                bucket,
                key,
                interval: interval.unwrap_or(DEFAULT_INTERVAL),
                backend: Arc::new(backend),
            }),
        })
    }

    fn target_uri(&self) -> String {
        format!("gs://{}/{}", self.inner.bucket, self.inner.key)
    }
}

#[async_trait]
impl DefinitionSource for GcsDefinitionSource {
    async fn fetch(&self) -> Result<DefinitionModule, DefinitionSourceError> {
        let path = OsPath::from(self.inner.key.as_str());
        let target = self.target_uri();
        let result = self
            .inner
            .backend
            .get(&path)
            .await
            .map_err(|e| map_os_error("gcs get", &target, e))?;
        let etag = result.meta.e_tag.clone();
        let data = result
            .bytes()
            .await
            .map_err(|e| map_os_error("gcs get body", &target, e))?;
        let revision = etag.map(strip_etag_quotes).ok_or(DefinitionSourceError::Decode {
            what: "gcs object missing ETag",
            source: Box::new(MissingEtag),
        })?;

        let files = tarball::extract(data)?;
        if files.is_empty() {
            return Err(DefinitionSourceError::NotFound {
                what: format!("{target}: tarball contained no files"),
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
        let inner = Arc::clone(&self.inner);
        let target = self.target_uri();

        tokio::spawn(async move {
            let mut last_revision: Option<String> = None;
            let mut tick = tokio::time::interval(inner.interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tick.tick().await;
                let path = OsPath::from(inner.key.as_str());
                let meta = match inner.backend.head(&path).await {
                    Ok(m) => m,
                    Err(e) => {
                        warn!(target: "mars-definition-source-gcs", error = %e, uri = %target, "gcs poll: head failed");
                        continue;
                    }
                };
                let rev = match meta.e_tag.map(strip_etag_quotes) {
                    Some(r) => r,
                    None => {
                        warn!(target: "mars-definition-source-gcs", uri = %target, "gcs poll: head response missing ETag");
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

/// Configuration errors raised at construction.
#[derive(Debug, thiserror::Error)]
pub enum GcsConfigError {
    /// `bucket` was empty or whitespace.
    #[error("gcs bucket must not be empty")]
    EmptyBucket,
    /// `key` was empty or whitespace.
    #[error("gcs key must not be empty")]
    EmptyKey,
    /// Explicit service-account material was empty.
    #[error("gcs service account: json / path must not be empty when set")]
    EmptyServiceAccount,
    /// `object_store` rejected the builder configuration.
    #[error("gcs builder: {0}")]
    Build(String),
}

impl From<GcsConfigError> for DefinitionSourceError {
    fn from(e: GcsConfigError) -> Self {
        DefinitionSourceError::Other { message: e.to_string() }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("gcs object missing ETag")]
struct MissingEtag;

pub(crate) fn strip_etag_quotes(mut s: String) -> String {
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        s.pop();
        s.remove(0);
    }
    s
}

fn map_os_error(what: &'static str, target: &str, e: object_store::Error) -> DefinitionSourceError {
    match &e {
        object_store::Error::NotFound { .. } => DefinitionSourceError::NotFound {
            what: target.to_string(),
        },
        object_store::Error::PermissionDenied { .. } | object_store::Error::Unauthenticated { .. } => {
            DefinitionSourceError::Auth {
                what: format!("{target}: {e}"),
            }
        }
        object_store::Error::Generic { source, .. } => {
            let msg = source.to_string().to_ascii_lowercase();
            if msg.contains("403") || msg.contains("401") || msg.contains("forbidden") || msg.contains("unauthorized") {
                DefinitionSourceError::Auth {
                    what: format!("{target}: {e}"),
                }
            } else {
                DefinitionSourceError::network(what, e)
            }
        }
        _ => DefinitionSourceError::network(what, e),
    }
}
