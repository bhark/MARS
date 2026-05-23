//! OGC API - Tiles 1.0 (Map Tiles) protocol crate. Pure: DTOs, JSON builders,
//! request parsing, render-plan resolution. HTTP wiring lives in `mars-http`.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
mod error;

pub use build::{
    build_collection_json, build_collections_json, build_conformance_json, build_landing_json,
    build_tilematrixset_json, build_tilematrixsets_json, build_tileset_json, build_tilesets_json,
};
pub use error::OgcTilesError;
