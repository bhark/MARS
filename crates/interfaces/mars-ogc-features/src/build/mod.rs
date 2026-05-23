//! JSON builders for every OGC API - Features document. Pure functions over
//! `&Config` + `&Manifest` + `&base_url`; the HTTP edge wraps the result
//! without the protocol crate depending on any web framework.

mod collections;
mod conformance;
mod landing;
mod queryables;
mod schema;
mod schema_type;

pub use collections::{build_collection_json, build_collections_json};
pub use conformance::build_conformance_json;
pub use landing::build_landing_json;
pub use queryables::build_queryables_json;
pub use schema::build_schema_json;

#[cfg(test)]
mod tests;
