//! Object-store-backed manifest publisher with conditional-put semantics.
//!
//! Publish flow:
//!   1. write `manifests/v{N}.json` with `PutMode::Create` so a duplicate
//!      version errors instead of being silently overwritten.
//!   2. CAS-update `manifests/current` from its prior etag.
//!
//! On backends that lack conditional-put support (some self-hosted S3
//! clones - Garage, SeaweedFS - or operators who explicitly disabled it),
//! `allow_non_atomic_publish` falls back to plain overwrite. GCS and Azure
//! always honour the conditional headers; only the S3 wrapper exposes the
//! flag.
//!
//! Singleton-compiler invariant: only one compiler process publishes at a
//! time (enforced by the leader-lock in `mars-source`). The create-only
//! body write is a belt-and-braces guard against a leader-lock race.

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

use crate::key::join_prefix;
use crate::retry::{map_backend_error, retry_transient};

const MANIFEST_DIR: &str = "manifests";
const CURRENT_FILE: &str = "manifests/current";

/// Steady-state poll cadence on `manifests/current`. Compiler windows are on
/// the order of minutes; a per-second poll on every replica is wasted GETs.
/// 15s keeps freshness within one or two compile windows; the conditional
/// GET below makes the happy path a body-less 304 when the pointer hasn't
/// moved.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(15);

/// Result of a conditional read of `manifests/current`.
enum ReadCurrent {
    Body {
        pointer: String,
        version: Option<UpdateVersion>,
    },
    NotModified,
    Missing,
}

/// Shared manifest publisher. Adapters wrap this and expose backend-specific
/// names; the wire protocol is identical across S3 / GCS / Azure.
#[derive(Clone)]
pub struct CasManifestPublisher {
    backend: Arc<dyn OsStore>,
    prefix: String,
    // `"s3"` / `"gcs"` / `"azure"`. used as the prefix for backend error
    // messages and the tracing warn label inside retry. static so we don't
    // allocate per call.
    adapter: &'static str,
    poll_interval: Duration,
    allow_non_atomic_publish: bool,
}

impl std::fmt::Debug for CasManifestPublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CasManifestPublisher")
            .field("adapter", &self.adapter)
            .field("prefix", &self.prefix)
            .field("poll_interval", &self.poll_interval)
            .finish()
    }
}

impl CasManifestPublisher {
    /// Build from a shared backend handle. `adapter` labels backend errors
    /// and tracing logs (`"s3"`, `"gcs"`, `"azure"`).
    #[must_use]
    pub fn new(backend: Arc<dyn OsStore>, prefix: String, adapter: &'static str) -> Self {
        Self {
            backend,
            prefix,
            adapter,
            poll_interval: DEFAULT_POLL_INTERVAL,
            allow_non_atomic_publish: false,
        }
    }

    /// Override the watch poll interval.
    #[must_use]
    pub fn with_poll_interval(mut self, d: Duration) -> Self {
        self.poll_interval = d;
        self
    }

    /// Allow non-atomic manifest publish when the backend lacks CAS support.
    /// Only relevant for S3-class backends (Garage, SeaweedFS); GCS / Azure
    /// always support conditional put.
    #[must_use]
    pub fn with_allow_non_atomic_publish(mut self, allow: bool) -> Self {
        self.allow_non_atomic_publish = allow;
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
            // explicit `None` etag never produces NotModified; map it away.
            ReadCurrent::NotModified | ReadCurrent::Missing => None,
        })
    }

    /// Conditional read. When `if_none_match` is `Some`, a backend hit returns
    /// `NotModified` (no body), keeping steady-state polls metadata-only.
    async fn read_current_if_changed(&self, if_none_match: Option<String>) -> Result<ReadCurrent, StoreError> {
        let path = self.current_path();
        let adapter = self.adapter;
        let result = retry_transient(adapter, || async {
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
            // 304 Not Modified surfaces as Precondition once the conditional
            // matches; same etag means the pointer is unchanged.
            Err(object_store::Error::NotModified { .. }) => Ok(ReadCurrent::NotModified),
            Err(e) => Err(StoreError::Backend(format!("{adapter} get current: {e}"))),
        }
    }

    async fn fetch_manifest_body(&self, pointer: &str) -> Result<Manifest, StoreError> {
        if let Err(e) = mars_types::validate_manifest_pointer(pointer) {
            return Err(StoreError::Backend(format!(
                "malformed manifest pointer {pointer:?}: {e}"
            )));
        }
        let path = join_prefix(&self.prefix, &format!("{MANIFEST_DIR}/{pointer}.json"));
        let adapter = self.adapter;
        let bytes = retry_transient(adapter, || async {
            let r = self.backend.get(&path).await?;
            r.bytes().await
        })
        .await
        .map_err(|e| StoreError::Backend(format!("{adapter} get manifest {pointer}: {e}")))?;
        mars_store::decode_manifest(&bytes, pointer)
    }
}

#[async_trait]
impl ManifestStore for CasManifestPublisher {
    async fn publish(&self, manifest: &Manifest) -> Result<u64, StoreError> {
        let adapter = self.adapter;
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
            // body at v{N} already exists. under the singleton-compiler invariant
            // this means a prior publish left orphaned bytes (crashed between
            // body write and current-pointer CAS); under a leader-lock failure
            // a concurrent writer beat us. either way we refuse to overwrite.
            Err(object_store::Error::AlreadyExists { .. }) => {
                return Err(StoreError::Backend(format!(
                    "manifest body v{n} already exists; refusing to overwrite (orphaned publish or concurrent writer)"
                )));
            }
            // backends that disable conditional put (Garage, SeaweedFS, etc) return
            // `NotImplemented`; explicit non-CAS backends surface as `NotSupported`.
            // both mean "cannot CAS"; fall back to plain overwrite only when the
            // operator opted in.
            Err(object_store::Error::NotSupported { .. } | object_store::Error::NotImplemented { .. })
                if self.allow_non_atomic_publish =>
            {
                self.backend
                    .put(&body_path, body.into())
                    .await
                    .map_err(|e| StoreError::Backend(format!("{adapter} put manifest body: {e}")))?;
            }
            Err(object_store::Error::NotSupported { .. } | object_store::Error::NotImplemented { .. }) => {
                return Err(StoreError::Backend(format!(
                    "{adapter} backend does not support conditional create; set allow_non_atomic_publish to override"
                )));
            }
            Err(e) => return Err(map_backend_error(&format!("{adapter} put manifest body"), e)),
        }

        let pointer_body = Bytes::from(format!("v{n}"));
        let current_path = self.current_path();

        let prior = self.read_current().await?;
        let opts = match prior {
            Some((_, Some(version))) => PutOptions::from(PutMode::Update(version)),
            _ => PutOptions::from(PutMode::Create),
        };

        match self
            .backend
            .put_opts(&current_path, pointer_body.clone().into(), opts)
            .await
        {
            Ok(_) => Ok(n),
            // bucket lacks CAS support -> fall back to overwrite only when allowed.
            Err(object_store::Error::NotSupported { .. } | object_store::Error::NotImplemented { .. }) => {
                if self.allow_non_atomic_publish {
                    tracing::debug!(
                        adapter,
                        "backend does not support conditional put; non-atomic manifest swap"
                    );
                    self.backend
                        .put(&current_path, pointer_body.into())
                        .await
                        .map_err(|e| StoreError::Backend(format!("{adapter} put current: {e}")))?;
                    Ok(n)
                } else {
                    Err(StoreError::Backend(format!(
                        "{adapter} backend does not support conditional put; set allow_non_atomic_publish to override"
                    )))
                }
            }
            Err(object_store::Error::Precondition { .. } | object_store::Error::AlreadyExists { .. }) => Err(
                StoreError::Transient("manifest pointer changed concurrently; retry publish".into()),
            ),
            Err(e) => Err(map_backend_error(&format!("{adapter} put current"), e)),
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
            publisher: CasManifestPublisher,
            last_pointer: Option<String>,
            // last seen etag of `manifests/current`; powers If-None-Match so
            // steady-state polls are 304s without bodies.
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
                        // refresh etag whether or not pointer text changed; a
                        // republish under the same vN keeps the etag stable so
                        // future polls stay cheap.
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
