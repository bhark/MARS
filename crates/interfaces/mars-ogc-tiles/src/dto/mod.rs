//! Wire-shape DTOs for OGC API - Tiles documents. Every type derives
//! `Serialize` + `utoipa::ToSchema` with `camelCase` field naming; none
//! derive `Deserialize` (these are write-only).

pub mod collections;
pub mod conformance;
pub mod landing;
pub mod links;
pub mod queryables;
pub mod tilematrixsets;
pub mod tilesets;

#[cfg(test)]
mod tests;
