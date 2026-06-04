//! JSON builders for every OGC API - Tiles document. Each `build_*_json`
//! returns `serde_json::Value` so the HTTP edge can wrap the result without
//! the protocol crate depending on any web framework.

mod collections;
mod conformance;
mod landing;
mod queryables;
mod tilematrixsets;
mod tilesets;

pub use collections::{build_collection_json, build_collections_json, build_collections_json_paged};
pub use conformance::build_conformance_json;
pub use landing::build_landing_json;
pub use queryables::build_queryables_json;
pub use tilematrixsets::{build_tilematrixset_json, build_tilematrixsets_json};
pub use tilesets::{build_styled_tileset_json, build_styled_tilesets_json, build_tileset_json, build_tilesets_json};

#[cfg(test)]
mod tests;
