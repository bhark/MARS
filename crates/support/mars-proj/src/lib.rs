//! Safe wrapper around the `proj` C library (or the `proj` Rust crate that
//! itself wraps libproj). The boundary lives here so:
//!
//! - the FFI surface is centralised and reviewed in one place;
//! - the safe surface above it can be tested with mocks;
//! - swapping the underlying impl (e.g. to `proj4rs` pure-Rust) is a one-crate
//!   change.
//!
//! Per-thread `PJ_CONTEXT` plus a per-thread `(from,to) -> Transformer` cache
//! to amortise PROJ context+normalize cost across requests on the same worker.

// no `forbid(unsafe_code)`: this crate exists to encapsulate FFI. It must
// remain the *only* place in the workspace that does so.
#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

mod context;
mod introspect;
mod transformer;
mod wkb;

pub use context::cached_transformer;
pub use introspect::{AxisOrder, axis_order, is_projected};
pub use transformer::{Transformer, TransformerOptions};
pub use wkb::transform_wkb;

/// default number of segments per bbox edge used by densified bbox transforms.
/// 10 segments => 11 sample points per edge; matches GDAL's typical default.
pub const DEFAULT_DENSIFY_SEGMENTS: usize = 10;

#[derive(Debug, thiserror::Error)]
pub enum ProjError {
    #[error("unknown CRS: {0}")]
    UnknownCrs(String),
    #[error("transformation failed: {0}")]
    Transform(String),
    #[error("not implemented: {what}")]
    NotImplemented { what: &'static str },
}

#[cfg(test)]
mod tests;
