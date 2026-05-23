//! Google Cloud Storage adapter for `mars-store::ObjectStore` and
//! `mars-store::ManifestStore`, backed by `object_store::gcp`.
//!
//! GCS supports preconditioned puts (`if-match` / `if-none-match` via
//! `x-goog-if-generation-match: 0` semantics), so the manifest publisher
//! uses the same CAS pattern as the S3 adapter without the
//! `allow_non_atomic_publish` escape hatch — GCS always honours the
//! conditional headers.

#![forbid(unsafe_code)]

mod config;
mod manifest;
mod store;

pub use config::GcsConfig;
pub use manifest::GcsPublisher;
pub use store::GcsStore;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
