//! GCS-backed [`ManifestStore`]. Thin wrapper around the shared
//! [`CasManifestPublisher`] from `mars-store-objectstore-common`.
//!
//! GCS supports preconditioned puts (`x-goog-if-generation-match`) so there
//! is no equivalent of the S3 adapter's `allow_non_atomic_publish` escape
//! hatch - every supported GCS deployment honours CAS.

use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use mars_store::{ManifestStore, StoreError};
use mars_store_objectstore_common::CasManifestPublisher;
use mars_types::Manifest;

use crate::store::GcsStore;

/// GCS-backed manifest publisher. Shares its backend (and prefix) with
/// [`GcsStore`] so a single bucket holds artifacts and manifests.
#[derive(Clone, Debug)]
pub struct GcsPublisher {
    inner: CasManifestPublisher,
}

impl GcsPublisher {
    /// Build from an existing [`GcsStore`] so artifacts and manifests share a
    /// backend handle.
    #[must_use]
    pub fn from_store(store: &GcsStore) -> Self {
        Self {
            inner: CasManifestPublisher::new(store.backend(), store.prefix().to_owned(), "gcs"),
        }
    }

    /// Override the watch poll interval.
    #[must_use]
    pub fn with_poll_interval(self, d: Duration) -> Self {
        Self {
            inner: self.inner.with_poll_interval(d),
        }
    }
}

#[async_trait]
impl ManifestStore for GcsPublisher {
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
