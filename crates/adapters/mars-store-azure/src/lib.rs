//! Azure Blob Storage adapter for `mars-store::ObjectStore` and
//! `mars-store::ManifestStore`, backed by `object_store::azure`.
//!
//! Azure supports conditional puts via `If-Match` / `If-None-Match`, so the
//! manifest publisher uses the same CAS pattern as the S3 adapter without
//! the `allow_non_atomic_publish` escape hatch.

#![forbid(unsafe_code)]

mod config;
mod manifest;
mod store;

pub use config::AzureConfig;
pub use manifest::AzurePublisher;
pub use store::AzureStore;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
