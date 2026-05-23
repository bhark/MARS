//! Wire-shape DTOs for OGC API - Maps documents. Every type derives
//! `Serialize` + `utoipa::ToSchema` with `camelCase` field naming; none
//! derive `Deserialize` (these are write-only).

pub mod collections;
pub mod conformance;
pub mod landing;
pub mod links;
pub mod map_query;

#[cfg(test)]
mod tests;
