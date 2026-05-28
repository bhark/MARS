//! Wire-shape DTOs shared across OGC API protocols. Every type derives
//! `Serialize` + `utoipa::ToSchema` with `camelCase` field naming; none
//! derive `Deserialize` (these are write-only).

pub mod collections;
pub mod conformance;
pub mod landing;
pub mod links;
pub mod queryables;

#[cfg(test)]
mod tests;
