//! Shared building blocks for `object_store`-backed mars-store adapters.
//!
//! The S3, GCS and Azure store adapters share the same wire protocol over the
//! `object_store` crate; the only real divergence between them is the bucket
//! client they instantiate. Everything else - key validation, prefix joining,
//! transient-error classification, the manifest CAS publish flow, the
//! conditional-poll watch loop - is identical.
//!
//! This crate hosts that shared core. Adapters wrap [`CasManifestPublisher`]
//! and re-export their own `Store` / `Publisher` types so call sites still
//! see backend-specific names.

#![forbid(unsafe_code)]

mod cas_publisher;
mod key;
mod retry;

pub use cas_publisher::CasManifestPublisher;
pub use key::{join_prefix, normalise_prefix, strip_prefix, validate_key};
pub use retry::{is_transient, map_backend_error, retry_transient};
