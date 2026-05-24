//! Azure Blob Storage adapter for [`mars_definition_source::DefinitionSource`].
//!
//! Resolves a `RenderDefinition` payload from a single blob in an Azure
//! Storage container via the shared `object_store` crate (`azure` feature).
//! The blob at `key` is treated as a tarball (`.tar` or `.tar.gz`,
//! auto-detected by gzip magic) containing a CUE module; the adapter extracts
//! every regular file in-memory and returns them as a multi-file
//! [`DefinitionModule`]. `watch` polls the blob's ETag on the configured
//! interval and emits a [`Change`] only when it differs from the previously
//! observed value.
//!
//! Credentials (mutually exclusive; `None` => default credential chain):
//!   * [`AzureCredentials::AccessKey`] - storage-account shared key
//!   * [`AzureCredentials::SasToken`] - shared-access-signature token
//!   * [`AzureCredentials::Bearer`] - pre-fetched Entra (Azure AD) bearer
//!
//! With no explicit credential the default chain is used (env vars, managed
//! identity, workload identity, az-cli token cache), matching `object_store`'s
//! production posture.

#![deny(unsafe_code)]
#![deny(missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_definition_source::{Change, DEFAULT_ENTRY, DefinitionModule, DefinitionSource, DefinitionSourceError};
use mars_definition_source_common as tarball;
use object_store::azure::MicrosoftAzureBuilder;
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

/// Azure credential bundle. `None` -> default credential chain (env vars,
/// managed identity, workload identity, az-cli cache).
#[derive(Clone)]
pub enum AzureCredentials {
    /// Storage-account shared key.
    AccessKey(String),
    /// Shared Access Signature token (the query string after `?`).
    SasToken(String),
    /// Pre-fetched Entra (Azure AD) bearer token.
    Bearer(String),
}

impl std::fmt::Debug for AzureCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tag = match self {
            Self::AccessKey(_) => "AccessKey",
            Self::SasToken(_) => "SasToken",
            Self::Bearer(_) => "Bearer",
        };
        f.debug_tuple(tag).field(&"<redacted>").finish()
    }
}

/// Adapter that resolves a `RenderDefinition` payload from an Azure Blob container.
#[derive(Clone)]
pub struct AzureDefinitionSource {
    inner: Arc<Inner>,
}

struct Inner {
    account: String,
    container: String,
    key: String,
    interval: Duration,
    backend: Arc<dyn OsStore>,
}

impl AzureDefinitionSource {
    /// Build the adapter. `endpoint = None` selects the default
    /// `https://{account}.blob.core.windows.net` endpoint. `credentials =
    /// None` falls back to `object_store`'s default credential chain.
    /// `interval = None` defaults to 60s.
    pub fn new(
        account: String,
        container: String,
        key: String,
        endpoint: Option<String>,
        interval: Option<Duration>,
        credentials: Option<AzureCredentials>,
    ) -> Result<Self, AzureConfigError> {
        if account.trim().is_empty() {
            return Err(AzureConfigError::EmptyAccount);
        }
        if container.trim().is_empty() {
            return Err(AzureConfigError::EmptyContainer);
        }
        if key.trim().is_empty() {
            return Err(AzureConfigError::EmptyKey);
        }

        let mut b = MicrosoftAzureBuilder::new()
            .with_account(&account)
            .with_container_name(&container);
        if let Some(ep) = endpoint {
            let lower = ep.to_ascii_lowercase();
            if lower.starts_with("http://") {
                b = b.with_allow_http(true);
            }
            b = b.with_endpoint(ep);
        }
        if let Some(c) = credentials {
            b = match c {
                AzureCredentials::AccessKey(k) => {
                    if k.is_empty() {
                        return Err(AzureConfigError::EmptyCredential { what: "access key" });
                    }
                    b.with_access_key(k)
                }
                AzureCredentials::SasToken(s) => {
                    if s.is_empty() {
                        return Err(AzureConfigError::EmptyCredential { what: "sas token" });
                    }
                    b.with_config(object_store::azure::AzureConfigKey::SasKey, s)
                }
                AzureCredentials::Bearer(t) => {
                    if t.is_empty() {
                        return Err(AzureConfigError::EmptyCredential { what: "bearer token" });
                    }
                    b.with_bearer_token_authorization(t)
                }
            };
        }
        let backend = b.build().map_err(|e| AzureConfigError::Build(e.to_string()))?;

        Ok(Self {
            inner: Arc::new(Inner {
                account,
                container,
                key,
                interval: interval.unwrap_or(DEFAULT_INTERVAL),
                backend: Arc::new(backend),
            }),
        })
    }

    fn target_uri(&self) -> String {
        format!(
            "az://{}/{}/{}",
            self.inner.account, self.inner.container, self.inner.key
        )
    }
}

#[async_trait]
impl DefinitionSource for AzureDefinitionSource {
    async fn fetch(&self) -> Result<DefinitionModule, DefinitionSourceError> {
        let path = OsPath::from(self.inner.key.as_str());
        let target = self.target_uri();
        let result = self
            .inner
            .backend
            .get(&path)
            .await
            .map_err(|e| map_os_error("azure get", &target, e))?;
        let etag = result.meta.e_tag.clone();
        let data = result
            .bytes()
            .await
            .map_err(|e| map_os_error("azure get body", &target, e))?;
        let revision = etag.map(strip_etag_quotes).ok_or(DefinitionSourceError::Decode {
            what: "azure blob missing ETag",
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
                        warn!(target: "mars-definition-source-azure", error = %e, uri = %target, "azure poll: head failed");
                        continue;
                    }
                };
                let rev = match meta.e_tag.map(strip_etag_quotes) {
                    Some(r) => r,
                    None => {
                        warn!(target: "mars-definition-source-azure", uri = %target, "azure poll: head response missing ETag");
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
pub enum AzureConfigError {
    /// `account` was empty or whitespace.
    #[error("azure storage account must not be empty")]
    EmptyAccount,
    /// `container` was empty or whitespace.
    #[error("azure container must not be empty")]
    EmptyContainer,
    /// `key` was empty or whitespace.
    #[error("azure blob key must not be empty")]
    EmptyKey,
    /// Explicit credential was empty.
    #[error("azure credential empty: {what}")]
    EmptyCredential {
        /// Which credential field was empty.
        what: &'static str,
    },
    /// `object_store` rejected the builder configuration.
    #[error("azure builder: {0}")]
    Build(String),
}

impl From<AzureConfigError> for DefinitionSourceError {
    fn from(e: AzureConfigError) -> Self {
        DefinitionSourceError::Other { message: e.to_string() }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("azure blob missing ETag")]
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
