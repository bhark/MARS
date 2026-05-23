//! OGC API - Tiles 1.0 (Map Tiles) protocol crate. Pure: DTOs, JSON builders,
//! request parsing, render-plan resolution. HTTP wiring lives in `mars-http`.

#![forbid(unsafe_code)]

pub mod dto;
mod error;

pub use error::OgcTilesError;
