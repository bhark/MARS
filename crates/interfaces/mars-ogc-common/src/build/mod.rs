//! Protocol-agnostic builder primitives shared by every OGC API family crate.
//! Pagination clamping, plain text helpers, layer-style extraction and the
//! manifest-derived extent shapes live here so the per-protocol crates
//! (Tiles, Maps, ...) stay focused on cross-protocol link assembly and
//! resource-specific composition.

pub mod extents;
pub mod links;
pub mod pagination;
pub mod queryables;
pub mod styles;

pub use extents::{
    TRS_ISO8601_GREGORIAN_UTC, derive_custom_extents, derive_temporal_extent, dynamic_extent, numeric_interval_extent,
};
pub use links::opt_nonempty;
pub use pagination::{DEFAULT_LIMIT, MAX_LIMIT, clamp_limit, collections_self_href};
pub use styles::styles_for_layer;

#[cfg(test)]
mod tests;
