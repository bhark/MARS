//! Wire-shape DTOs for OGC API - Styles documents. Every type derives
//! `Serialize` + `utoipa::ToSchema` with `camelCase` field naming; none
//! derive `Deserialize` (these are write-only).

pub mod style_metadata;
pub mod styles_list;

pub use mars_ogc_common::dto::conformance::ConformanceDeclaration;
pub use mars_ogc_common::dto::landing::LandingPage;
pub use mars_ogc_common::dto::links::Link;

#[cfg(test)]
mod tests;
