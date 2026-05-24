//! `ObjectStore` implementation backed by the `object_store` crate.

use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use mars_artifact::compute_content_hash;
use mars_observability::{Metrics, adapter, store_op};
use mars_store::{ObjectStore, StoreError};
use mars_store_objectstore_common::{
    join_prefix, map_backend_error, normalise_prefix, retry_transient, strip_prefix, validate_key,
};
use mars_types::{ArtifactKey, ContentHash};
use object_store::path::Path as OsPath;
use object_store::{ObjectStore as OsStore, ObjectStoreExt};

use crate::config::S3Config;

const ADAPTER: &str = "s3";

/// Object-store-backed adapter. Implements `mars_store::ObjectStore`. Holds an
/// `Arc<dyn object_store::ObjectStore>` so test harnesses can substitute
/// `object_store::memory::InMemory` in place of the real S3 client.
#[derive(Clone)]
pub struct S3Store {
    backend: Arc<dyn OsStore>,
    prefix: String,
    /// optional metrics handle. None in tests / harnesses that don't care
    /// about observability; bin wires one in via `with_metrics`.
    metrics: Option<Metrics>,
}

impl std::fmt::Debug for S3Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Store").field("prefix", &self.prefix).finish()
    }
}

impl S3Store {
    /// Build from an `S3Config`, instantiating an `AmazonS3` client.
    pub fn from_config(cfg: &S3Config) -> Result<Self, StoreError> {
        cfg.validate()?;
        let s3 = cfg
            .builder()
            .build()
            .map_err(|e| StoreError::Backend(format!("s3 build: {e}")))?;
        Ok(Self::from_backend(Arc::new(s3), cfg.prefix.clone()))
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

    /// Attach a metrics handle. Subsequent origin requests emit
    /// `mars_store_origin_request_seconds{adapter="store_s3",op}` against
    /// this registry. Bin wiring calls this once after construction; tests
    /// skip it.
    #[must_use]
    pub fn with_metrics(mut self, metrics: Metrics) -> Self {
        self.metrics = Some(metrics);
        self
    }

    fn observe_op(&self, op: &str, started: std::time::Instant) {
        if let Some(m) = &self.metrics {
            m.observe_store_origin_request(adapter::STORE_S3, op, started.elapsed());
        }
    }

    /// Shared backend handle, for sharing with sibling adapters
    /// (e.g. `S3Publisher`).
    #[must_use]
    pub fn backend(&self) -> Arc<dyn OsStore> {
        self.backend.clone()
    }

    /// Configured prefix (no leading or trailing slash, may be empty).
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub(crate) fn os_path(&self, key: &str) -> OsPath {
        join_prefix(&self.prefix, key)
    }
}

#[async_trait]
impl ObjectStore for S3Store {
    async fn get(&self, key: &ArtifactKey, expected: ContentHash) -> Result<Bytes, StoreError> {
        validate_key(key.as_str())?;
        let path = self.os_path(key.as_str());
        // observe duration across the retry loop so the histogram reflects
        // client-observed latency, not just the last attempt.
        let started = std::time::Instant::now();
        let res = retry_transient(ADAPTER, || async {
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
        res.map_err(|e| map_backend_error("s3 put", e))?;
        Ok(hash)
    }

    async fn delete(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        validate_key(key.as_str())?;
        let path = self.os_path(key.as_str());
        let started = std::time::Instant::now();
        let res = self.backend.delete(&path).await;
        self.observe_op(store_op::DELETE, started);
        match res {
            // AWS S3 DeleteObject is idempotent; mirror that here.
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            // garage routes a missing key through the Multi-Object Delete
            // endpoint and surfaces it as Generic("...NoSuchKey..."). normalise
            // so the idempotent contract holds across self-hosted backends.
            Err(object_store::Error::Generic { source, .. }) if source.to_string().contains("NoSuchKey") => Ok(()),
            Err(e) => Err(StoreError::Backend(format!("s3 delete: {e}"))),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<ArtifactKey>, StoreError> {
        if !prefix.is_empty() {
            validate_key(prefix)?;
        }
        let full = if prefix.is_empty() {
            // empty prefix => list everything under the configured prefix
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
                let meta = item.map_err(|e| StoreError::Backend(format!("s3 list: {e}")))?;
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
        other => map_backend_error("s3 get", other),
    }
}
