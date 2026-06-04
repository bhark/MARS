//! Resolve parsed requests against `Config` + `Manifest`. The resolver is
//! pure: it produces a `FeatureQuery` (port type) without touching the
//! adapter.

mod item;
mod items;
mod write;

pub use item::{ResolvedItem, resolve_item};
pub use items::{ResolvedItems, resolve_items};
pub use write::{ResolvedWrite, WriteOp, any_collection_writable, decode_feature_write, resolve_write};

#[cfg(test)]
mod tests;
