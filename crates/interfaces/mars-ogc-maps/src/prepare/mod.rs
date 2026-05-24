//! Request-side prepare layer. Lowers a [`crate::parse::ParsedGetMap`] from
//! the parser into a [`ResolvedGetMap`] carrying a [`mars_render_plan::RenderPlan`]
//! - every default applied, every semantic check made exactly once.
//!
//! Bbox axis-order normalisation goes through [`mars_proj::axis_order`] so the
//! OGC API and WMS surfaces cannot drift on convention. WMS 1.3.0 GetMap and
//! OGC API GetMap funnel into the same `Runtime::render` call after this
//! resolver.

mod get_map;

pub use get_map::{CRS84_URI, ResolvedGetMap, resolve_get_map};

#[cfg(test)]
mod tests;
