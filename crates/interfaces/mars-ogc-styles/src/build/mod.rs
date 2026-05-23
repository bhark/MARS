//! JSON builders for every OGC API - Styles document. Each `build_*_json`
//! returns `serde_json::Value` so the HTTP edge can wrap the result without
//! the protocol crate depending on any web framework.

mod conformance;
mod landing;
mod style_doc;
mod style_metadata;
mod styles_list;

pub use conformance::{CONFORMANCE_URIS, build_conformance_json};
pub use landing::build_landing_json;
pub use style_doc::build_style_doc_json;
pub use style_metadata::build_style_metadata_json;
pub use styles_list::build_styles_list_json;

#[cfg(test)]
mod tests;
