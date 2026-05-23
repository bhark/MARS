//! Azure-backed `ManifestStore`. Mirrors the S3 / GCS adapter's publish flow:
//!
//! 1. Write `manifests/v{N}.json` with `PutMode::Create` (refuse to clobber a
//!    prior body, belt-and-braces against a leader-lock race).
//! 2. CAS-update `manifests/current` from its prior etag.
//!
//! Azure Blob Storage supports `If-Match` / `If-None-Match` headers natively,
//! so there is no equivalent of the S3 adapter's `allow_non_atomic_publish`
//! escape hatch.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use futures_util::stream;
use mars_store::{ManifestStore, StoreError};
use mars_types::Manifest;
use object_store::path::Path as OsPath;
use object_store::{GetOptions, ObjectStore as OsStore, ObjectStoreExt, PutMode, PutOptions, UpdateVersion};

use crate::store::{AzureStore, join_prefix, map_backend_error, retry_transient};

/// Result of a conditional read of `manifests/current`.
enum ReadCurrent {
    Body {
        pointer: String,
        version: Option<UpdateVersion>,
    },
    NotModified,
    Missing,
}

const MANIFEST_DIR: &str = "manifests";
const CURRENT_FILE: &str = "manifests/current";

/// Steady-state poll cadence on `manifests/current`. Matches the s3 / gcs
/// adapters' 15 s default; the conditional GET keeps steady-state polls
/// body-less.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(15);

/// Azure-backed manifest publisher. Shares its backend (and prefix) with
/// [`AzureStore`].
#[derive(Clone)]
pub struct AzurePublisher {
    backend: Arc<dyn OsStore>,
    prefix: String,
    poll_interval: Duration,
}

impl std::fmt::Debug for AzurePublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzurePublisher")
            .field("prefix", &self.prefix)
            .field("poll_interval", &self.poll_interval)
            .finish()
    }
}

impl AzurePublisher {
    /// Build from an existing [`AzureStore`] so artifacts and manifests share
    /// a backend handle.
    #[must_use]
    pub fn from_store(store: &AzureStore) -> Self {
        Self {
            backend: store.backend(),
            prefix: store.prefix().to_owned(),
            poll_interval: DEFAULT_POLL_INTERVAL,
        }
    }

    /// Override the watch poll interval.
    #[must_use]
    pub fn with_poll_interval(mut self, d: Duration) -> Self {
        self.poll_interval = d;
        self
    }

    fn current_path(&self) -> OsPath {
        join_prefix(&self.prefix, CURRENT_FILE)
    }

    fn body_path(&self, n: u64) -> OsPath {
        join_prefix(&self.prefix, &format!("{MANIFEST_DIR}/v{n}.json"))
    }

    async fn read_current(&self) -> Result<Option<(String, Option<UpdateVersion>)>, StoreError> {
        self.read_current_if_changed(None).await.map(|res| match res {
            ReadCurrent::Body { pointer, version } => Some((pointer, version)),
            ReadCurrent::NotModified | ReadCurrent::Missing => None,
        })
    }

    async fn read_current_if_changed(&self, if_none_match: Option<String>) -> Result<ReadCurrent, StoreError> {
        let path = self.current_path();
        let result = retry_transient(|| async {
            let opts = GetOptions {
                if_none_match: if_none_match.clone(),
                ..GetOptions::default()
            };
            let r = self.backend.get_opts(&path, opts).await?;
            let etag = r.meta.e_tag.clone();
            let version = r.meta.version.clone();
            let bytes = r.bytes().await?;
            Ok((bytes, etag, version))
        })
        .await;
        match result {
            Ok((bytes, etag, version)) => {
                let pointer = String::from_utf8(bytes.to_vec())
                    .map_err(|e| StoreError::Backend(format!("manifest pointer not utf-8: {e}")))?
                    .trim()
                    .to_owned();
                mars_types::validate_manifest_pointer(&pointer)
                    .map_err(|e| StoreError::Backend(format!("malformed manifest pointer {pointer:?}: {e}")))?;
                Ok(ReadCurrent::Body {
                    pointer,
                    version: Some(UpdateVersion { e_tag: etag, version }),
                })
            }
            Err(object_store::Error::NotFound { .. }) => Ok(ReadCurrent::Missing),
            Err(object_store::Error::NotModified { .. }) => Ok(ReadCurrent::NotModified),
            Err(e) => Err(StoreError::Backend(format!("azure get current: {e}"))),
        }
    }

    async fn fetch_manifest_body(&self, pointer: &str) -> Result<Manifest, StoreError> {
        if let Err(e) = mars_types::validate_manifest_pointer(pointer) {
            return Err(StoreError::Backend(format!(
                "malformed manifest pointer {pointer:?}: {e}"
            )));
        }
        let path = join_prefix(&self.prefix, &format!("{MANIFEST_DIR}/{pointer}.json"));
        let bytes = retry_transient(|| async {
            let r = self.backend.get(&path).await?;
            r.bytes().await
        })
        .await
        .map_err(|e| StoreError::Backend(format!("azure get manifest {pointer}: {e}")))?;
        mars_store::decode_manifest(&bytes, pointer)
    }
}

#[async_trait]
impl ManifestStore for AzurePublisher {
    async fn publish(&self, manifest: &Manifest) -> Result<u64, StoreError> {
        let n = manifest.version;
        let body = Bytes::from(
            serde_json::to_vec_pretty(manifest).map_err(|e| StoreError::Backend(format!("serialise manifest: {e}")))?,
        );
        let body_path = self.body_path(n);
        match self
            .backend
            .put_opts(&body_path, body.clone().into(), PutOptions::from(PutMode::Create))
            .await
        {
            Ok(_) => {}
            Err(object_store::Error::AlreadyExists { .. }) => {
                return Err(StoreError::Backend(format!(
                    "manifest body v{n} already exists; refusing to overwrite (orphaned publish or concurrent writer)"
                )));
            }
            Err(e) => return Err(map_backend_error("azure put manifest body", e)),
        }

        let pointer_body = Bytes::from(format!("v{n}"));
        let current_path = self.current_path();

        let prior = self.read_current().await?;
        let opts = match prior {
            Some((_, Some(version))) => PutOptions::from(PutMode::Update(version)),
            _ => PutOptions::from(PutMode::Create),
        };

        match self.backend.put_opts(&current_path, pointer_body.into(), opts).await {
            Ok(_) => Ok(n),
            Err(object_store::Error::Precondition { .. } | object_store::Error::AlreadyExists { .. }) => Err(
                StoreError::Transient("manifest pointer changed concurrently; retry publish".into()),
            ),
            Err(e) => Err(map_backend_error("azure put current", e)),
        }
    }

    async fn current(&self) -> Result<Option<Manifest>, StoreError> {
        let Some((pointer, _)) = self.read_current().await? else {
            return Ok(None);
        };
        Ok(Some(self.fetch_manifest_body(&pointer).await?))
    }

    async fn watch(&self) -> Result<BoxStream<'static, Result<Manifest, StoreError>>, StoreError> {
        struct State {
            publisher: AzurePublisher,
            last_pointer: Option<String>,
            last_etag: Option<String>,
            sleep_first: bool,
        }
        let state = State {
            publisher: self.clone(),
            last_pointer: None,
            last_etag: None,
            sleep_first: false,
        };
        let stream = stream::unfold(state, |mut state| async move {
            loop {
                if state.sleep_first {
                    tokio::time::sleep(state.publisher.poll_interval).await;
                    state.sleep_first = false;
                }
                let res = state.publisher.read_current_if_changed(state.last_etag.clone()).await;
                match res {
                    Ok(ReadCurrent::Body { pointer, version }) => {
                        state.last_etag = version.as_ref().and_then(|v| v.e_tag.clone());
                        if state.last_pointer.as_deref() != Some(pointer.as_str()) {
                            match state.publisher.fetch_manifest_body(&pointer).await {
                                Ok(m) => {
                                    state.last_pointer = Some(pointer);
                                    return Some((Ok(m), state));
                                }
                                Err(e) => {
                                    state.sleep_first = true;
                                    return Some((Err(e), state));
                                }
                            }
                        }
                    }
                    Ok(ReadCurrent::NotModified | ReadCurrent::Missing) => {}
                    Err(e) => {
                        state.sleep_first = true;
                        return Some((Err(e), state));
                    }
                }
                tokio::time::sleep(state.publisher.poll_interval).await;
            }
        });
        Ok(Box::pin(stream))
    }
}
