//! OGC API - Features 1.0 protocol crate. Pure: DTOs, JSON builders, request
//! parsing, FeatureQuery resolution. HTTP wiring lives in `mars-http`.
//!
//! The encoders themselves (WKB -> GeoJSON, WKB -> GML 3.2) are re-exported
//! verbatim from `mars-wfs::encode` so the two feature protocols share a
//! single serialisation surface.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
pub mod encode;
mod error;
pub mod html;
pub mod parse;
pub mod prepare;

pub use build::{
    build_collection_json, build_collections_json, build_conformance_json, build_landing_json, build_queryables_json,
    build_schema_json,
};
pub use error::OgcFeaturesError;
pub use mars_config::OgcFeaturesConfig;
pub use parse::{
    ParsedItemPath, ParsedItemsPath, ParsedItemsQuery, parse_feature_id, parse_item_path, parse_items_path,
    parse_items_query,
};
pub use prepare::{
    ResolvedItem, ResolvedItems, ResolvedWrite, WriteOp, any_collection_writable, decode_feature_write, resolve_item,
    resolve_items, resolve_write,
};
