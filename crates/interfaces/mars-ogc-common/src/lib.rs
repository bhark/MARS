//! OGC API - Common 1.0 / 2.0 shared substrate. Pure DTOs + link-relation
//! constants + media-type constants reused by every OGC API family crate
//! (Tiles, Maps, Styles, ...). No HTTP, no parsing, no JSON building - those
//! live in the per-protocol interface crates.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
pub mod media;
pub mod problem;
pub mod protocol_base;
pub mod public_root;
pub mod rels;

pub use protocol_base::ProtocolBase;
pub use public_root::PublicRoot;
