//! `ObjectStore` implementation backed by `object_store::azure`.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use mars_artifact::compute_content_hash;
use mars_observability::{Metrics, adapter, store_op};
use mars_store::{ObjectStore, StoreError};
use mars_types::{ArtifactKey, ContentHash};
use object_store::path::Path as OsPath;
use object_store::{ObjectStore as OsStore, ObjectStoreExt};

use crate::config::AzureConfig;

const RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::from_millis(800),
];

/// Conservative classification: only network-class faults retry.
pub(crate) fn is_transient(e: &object_store::Error) -> bool {
    matches!(
        e,
        object_store::Error::Generic { .. } | object_store::Error::JoinError { .. }
    )
}

/// Map an `object_store::Error` into a [`StoreError`], routing transient
/// failures to the dedicated `Transient` variant.
pub(crate) fn map_backend_error(prefix: &str, e: object_store::Error) -> StoreError {
    if is_transient(&e) {
        StoreError::Transient(format!("{prefix}: {e}"))
    } else {
        StoreError::Backend(format!("{prefix}: {e}"))
    }
}

/// Capped exponential backoff over [`is_transient`] failures.
pub(crate) async fn retry_transient<T, F, Fut>(mut f: F) -> object_store::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = object_store::Result<T>>,
{
    let mut delays = RETRY_DELAYS.iter();
    loop {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if is_transient(&e) => match delays.next() {
                Some(d) => {
                    tracing::warn!(error = %e, delay_ms = d.as_millis() as u64, "azure transient; retrying");
                    tokio::time::sleep(*d).await;
                }
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
}

/// Azure-backed `ObjectStore`. Holds an `Arc<dyn object_store::ObjectStore>`
/// so tests can swap in `object_store::memory::InMemory`.
#[derive(Clone)]
pub struct AzureStore {
    backend: Arc<dyn OsStore>,
    prefix: String,
    metrics: Option<Metrics>,
}

impl std::fmt::Debug for AzureStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureStore").field("prefix", &self.prefix).finish()
    }
}

impl AzureStore {
    /// Build from an [`AzureConfig`], instantiating the Azure client.
    pub fn from_config(cfg: &AzureConfig) -> Result<Self, StoreError> {
        cfg.validate()?;
        let azure = cfg
            .builder()
            .build()
            .map_err(|e| StoreError::Backend(format!("azure build: {e}")))?;
        Ok(Self::from_backend(Arc::new(azure), cfg.prefix.clone()))
    }

    /// Wrap an arbitrary `object_store` backend; primarily for tests.
    #[must_use]
    pub fn from_backend(backend: Arc<dyn OsStore>, prefix: String) -> Self {
        Self {
            backend,
            prefix: normalise_prefix(&prefix),
            metrics: None,
        }
    }

    /// Attach a metrics handle so origin requests are observed against the
    /// `store_azure` adapter label.
    #[must_use]
    pub fn with_metrics(mut self, metrics: Metrics) -> Self {
        self.metrics = Some(metrics);
        self
    }

    fn observe_op(&self, op: &str, started: std::time::Instant) {
        if let Some(m) = &self.metrics {
            m.observe_store_origin_request(adapter::STORE_AZURE, op, started.elapsed());
        }
    }

    /// Shared backend handle, for [`crate::AzurePublisher`].
    #[must_use]
    pub fn backend(&self) -> Arc<dyn OsStore> {
        self.backend.clone()
    }

    /// Configured prefix (normalised: no leading/trailing slash).
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub(crate) fn os_path(&self, key: &str) -> OsPath {
        join_prefix(&self.prefix, key)
    }
}

#[async_trait]
impl ObjectStore for AzureStore {
    async fn get(&self, key: &ArtifactKey, expected: ContentHash) -> Result<Bytes, StoreError> {
        validate_key(key.as_str())?;
        let path = self.os_path(key.as_str());
        let started = std::time::Instant::now();
        let res = retry_transient(|| async {
            let result = self.backend.get(&path).await?;
            result.bytes().await
        })
        .await;
        self.observe_op(store_op::GET, started);
        let bytes = res.map_err(|e| map_get_error(e, key))?;
        let actual = compute_content_hash(&bytes);
        if actual != expected {
            return Err(StoreError::HashMismatch { key: key.clone() });
        }
        Ok(bytes)
    }

    async fn put(&self, key: &ArtifactKey, body: Bytes) -> Result<ContentHash, StoreError> {
        validate_key(key.as_str())?;
        let path = self.os_path(key.as_str());
        let hash = compute_content_hash(&body);
        let started = std::time::Instant::now();
        let res = self.backend.put(&path, body.into()).await;
        self.observe_op(store_op::PUT, started);
        res.map_err(|e| map_backend_error("azure put", e))?;
        Ok(hash)
    }

    async fn delete(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        validate_key(key.as_str())?;
        let path = self.os_path(key.as_str());
        let started = std::time::Instant::now();
        let res = self.backend.delete(&path).await;
        self.observe_op(store_op::DELETE, started);
        match res {
            // Azure Delete Blob is idempotent for already-deleted blobs.
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(StoreError::Backend(format!("azure delete: {e}"))),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<ArtifactKey>, StoreError> {
        if !prefix.is_empty() {
            validate_key(prefix)?;
        }
        let full = if prefix.is_empty() {
            if self.prefix.is_empty() {
                None
            } else {
                Some(OsPath::from(self.prefix.as_str()))
            }
        } else {
            Some(self.os_path(prefix))
        };

        let started = std::time::Instant::now();
        let mut stream = self.backend.list(full.as_ref());
        let mut out: Vec<String> = Vec::new();
        let res: Result<(), StoreError> = async {
            while let Some(item) = stream.next().await {
                let meta = item.map_err(|e| StoreError::Backend(format!("azure list: {e}")))?;
                let key = strip_prefix(&self.prefix, meta.location.as_ref());
                if !key.is_empty() {
                    out.push(key);
                }
            }
            Ok(())
        }
        .await;
        self.observe_op(store_op::LIST, started);
        res?;
        out.sort();
        Ok(out.into_iter().map(ArtifactKey::new).collect())
    }
}

fn map_get_error(e: object_store::Error, key: &ArtifactKey) -> StoreError {
    match e {
        object_store::Error::NotFound { .. } => StoreError::NotFound(key.clone()),
        other => map_backend_error("azure get", other),
    }
}

/// Key sanity: empty, leading slash, parent-dir, NUL, backslash all rejected.
pub(crate) fn validate_key(key: &str) -> Result<(), StoreError> {
    if key.is_empty() {
        return Err(StoreError::Backend("empty key".into()));
    }
    if key.starts_with('/') {
        return Err(StoreError::Backend("leading slash in key".into()));
    }
    if key.contains('\\') {
        return Err(StoreError::Backend("backslash in key".into()));
    }
    if key.contains('\0') {
        return Err(StoreError::Backend("NUL byte in key".into()));
    }
    for seg in key.split('/') {
        match seg {
            "" => return Err(StoreError::Backend("empty path segment".into())),
            "." | ".." => return Err(StoreError::Backend("relative segment in key".into())),
            _ => {}
        }
    }
    Ok(())
}

fn normalise_prefix(p: &str) -> String {
    p.trim_matches('/').to_owned()
}

pub(crate) fn join_prefix(prefix: &str, key: &str) -> OsPath {
    if prefix.is_empty() {
        OsPath::from(key)
    } else {
        OsPath::from(format!("{prefix}/{key}"))
    }
}

fn strip_prefix(prefix: &str, full: &str) -> String {
    if prefix.is_empty() {
        return full.to_owned();
    }
    let p = format!("{prefix}/");
    full.strip_prefix(&p).unwrap_or(full).to_owned()
}
