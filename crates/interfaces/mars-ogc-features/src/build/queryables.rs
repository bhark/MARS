//! Build `/collections/{id}/queryables` JSON Schema descriptors. The builder
//! and per-attribute typing helpers live in `mars_ogc_common` so the Features
//! and Tiles queryables endpoints emit an identical document.

pub use mars_ogc_common::build::queryables::build_queryables_json;
