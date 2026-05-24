//! Azure-backed [`ManifestStore`]. Thin wrapper around the shared
//! [`CasManifestPublisher`] from `mars-store-objectstore-common`.
//!
//! Azure Blob Storage supports `If-Match` / `If-None-Match` natively, so
//! there is no equivalent of the S3 adapter's `allow_non_atomic_publish`
//! escape hatch.

use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use mars_store::{ManifestStore, StoreError};
use mars_store_objectstore_common::CasManifestPublisher;
use mars_types::Manifest;

use crate::store::AzureStore;

/// Azure-backed manifest publisher. Shares its backend (and prefix) with
/// [`AzureStore`].
#[derive(Clone, Debug)]
pub struct AzurePublisher {
    inner: CasManifestPublisher,
}

impl AzurePublisher {
    /// Build from an existing [`AzureStore`] so artifacts and manifests share
    /// a backend handle.
    #[must_use]
    pub fn from_store(store: &AzureStore) -> Self {
        Self {
            inner: CasManifestPublisher::new(store.backend(), store.prefix().to_owned(), "azure"),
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
impl ManifestStore for AzurePublisher {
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
