//! object-store-backed [`ManifestStore`]. Thin wrapper around the shared
//! [`CasManifestPublisher`] from `mars-store-objectstore-common`.
//!
//! S3-class backends (Garage, SeaweedFS, etc) sometimes lack conditional-put
//! support; this wrapper exposes `with_allow_non_atomic_publish` so operators
//! can opt in to a non-atomic fallback when they know their backend doesn't
//! honour `If-Match` / `PutMode::Update`.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use mars_store::{ManifestStore, StoreError};
use mars_store_objectstore_common::CasManifestPublisher;
use mars_types::Manifest;
use object_store::ObjectStore as OsStore;

use crate::store::S3Store;

/// object-store-backed manifest publisher. shares its backend (and prefix)
/// with [`S3Store`] so a single bucket holds artifacts and manifests.
#[derive(Clone, Debug)]
pub struct S3Publisher {
    inner: CasManifestPublisher,
}

impl S3Publisher {
    /// Build from an existing `S3Store` so artifacts and manifests share a
    /// backend handle.
    #[must_use]
    pub fn from_store(store: &S3Store) -> Self {
        Self {
            inner: CasManifestPublisher::new(store.backend(), store.prefix().to_owned(), "s3"),
        }
    }

    /// Wrap an arbitrary `object_store` backend directly (primarily for tests
    /// that supply a `NoCasBackend` shim).
    #[must_use]
    pub fn from_backend(backend: Arc<dyn OsStore>, prefix: String) -> Self {
        Self {
            inner: CasManifestPublisher::new(backend, prefix, "s3"),
        }
    }

    /// Override the watch poll interval.
    #[must_use]
    pub fn with_poll_interval(self, d: Duration) -> Self {
        Self {
            inner: self.inner.with_poll_interval(d),
        }
    }

    /// Allow non-atomic manifest publish when the backend lacks CAS support
    /// (Garage, SeaweedFS, operators who disabled conditional put on MinIO).
    #[must_use]
    pub fn with_allow_non_atomic_publish(self, allow: bool) -> Self {
        Self {
            inner: self.inner.with_allow_non_atomic_publish(allow),
        }
    }
}

#[async_trait]
impl ManifestStore for S3Publisher {
    async fn publish(&self, manifest: &Manifest) -> Result<u64, StoreError> {
        self.inner.publish(manifest).await
    }

    async fn current(&self) -> Result<Option<Manifest>, StoreError> {
        self.inner.current().await
    }

    async fn watch(&self) -> Result<BoxStream<'static, Result<Manifest, StoreError>>, StoreError> {
        self.inner.watch().await
    }
}
