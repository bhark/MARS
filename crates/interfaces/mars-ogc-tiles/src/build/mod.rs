//! JSON builders for every OGC API - Tiles document. Each `build_*_json`
//! returns `serde_json::Value` so the HTTP edge can wrap the result without
//! the protocol crate depending on any web framework.

mod collections;
mod conformance;
mod landing;

pub use collections::{build_collection_json, build_collections_json};
pub use conformance::build_conformance_json;
pub use landing::build_landing_json;

#[cfg(test)]
mod tests;
