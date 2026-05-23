//! Resolve parsed requests against `Config` + `Manifest`. The resolver is
//! pure: it produces a `FeatureQuery` (port type) without touching the
//! adapter.

mod item;
mod items;

pub use item::{ResolvedItem, resolve_item};
pub use items::{ResolvedItems, resolve_items};

#[cfg(test)]
mod tests;
