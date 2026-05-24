//! Request-side prepare layer. Lowers `ParsedGetTile` from the parser into
//! a `ResolvedGetTile` carrying a [`mars_render_plan::RenderPlan`] - every
//! default applied, every semantic check made exactly once. Bbox math is
//! delegated to `mars_ows_common::tile_math` so this protocol and WMTS
//! cannot drift on geometry.

mod get_tile;

pub use get_tile::{ResolvedGetTile, resolve_get_tile};

use std::collections::BTreeMap;

use mars_types::{DimensionName, DimensionValue, ImageFormat};

#[cfg(test)]
mod tests;

/// Option-heavy GetTile shape produced by the parser. The resolver applies
/// allowlist / gating / TMS lookup / bbox math against an `OgcTilesConfig`
/// and emits the validated `ResolvedGetTile`.
#[derive(Debug, Clone)]
pub struct ParsedGetTile {
    pub collection: String,
    pub tilematrixset: String,
    pub tilematrix: String,
    pub tilecol: u32,
    pub tilerow: u32,
    /// `None` means the caller did not specify `f=`; the resolver applies
    /// the configured `default_format`.
    pub format: Option<ImageFormat>,
    /// Dimension axis values parsed off the query string (`datetime`,
    /// `elevation`, plus custom axes). Validation against the layer's
    /// manifest happens at the runtime layer; the prepare stage only
    /// forwards them into the `RenderPlan`.
    pub dimensions: BTreeMap<DimensionName, DimensionValue>,
}
