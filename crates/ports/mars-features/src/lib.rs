//! Port traits for live feature delivery (WFS / OGC API Features).
//!
//! `FeatureSource` is the read interface used by HTTP-side feature protocols
//! to materialise bounded result sets per request, with optional
//! `COUNT(*)`. It is a sibling of `Source` (compile-time bag streaming) in
//! `mars-source`: the two are intentionally separated so compile semantics
//! never bleed into request semantics. Concrete adapters live in
//! `crates/adapters/mars-source-*`.
//!
//! `FeatureWriteSource` is the OGC API - Features Part 4 write interface
//! (create / replace / update / delete). It is a separate trait because write
//! capability is not universal - read-only collections never implement it.
//! Writes target the source system of record and are not visible in rendered
//! output until the next compile; see [`FeatureWriteSource`] for the full
//! freshness contract.
//!
//! Reuses `SourceBinding`, `RowBytes`, and `AttrValue` from `mars-source`
//! so adapter row carriers are shared between the compile and request
//! paths.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod error;
mod filter;
mod page;
mod query;
mod source;
mod write;

pub use error::FeatureError;
pub use filter::{AttrProjection, BboxFilter, FeatureFilter, TemporalFilter};
pub use page::FeaturePage;
pub use query::{FeatureQuery, SortKey};
pub use source::FeatureSource;
pub use write::{FeatureWrite, FeatureWriteSource};

// shared row + attribute carriers (re-exported so callers can stay on
// `mars-features` without reaching into `mars-source` directly).
pub use mars_source::{AttrValue, FeatureId, FeatureIdKind, RowBytes, SourceBinding};

#[cfg(test)]
mod tests;
