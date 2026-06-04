use mars_style::LabelSurvival;
use mars_types::{Bbox, LayerId};
use serde::{Deserialize, Serialize};

mod binding;
mod class;
mod dimension;
mod label;
mod raster;

pub use binding::*;
pub use class::*;
pub use dimension::*;
pub use label::*;
pub use raster::*;

use super::ows::{LayerOws, ServiceOp};
use super::wms::LayerWms;

/// Layer definition. Carries identity, geometry binding and rendering data;
/// WMS-protocol metadata and per-operation gating live on [`Self::wms`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Layer {
    /// Stable layer identifier.
    pub name: LayerId,
    /// Human-readable layer title.
    #[serde(default)]
    pub title: String,
    /// Long-form abstract.
    #[serde(default, rename = "abstract")]
    pub abstract_: String,
    /// Geometry kind (`polygon`, `line`, `point`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Layer-wide scale window.
    #[serde(default)]
    pub scale: Option<ScaleWindow>,
    /// Optional flat group string.
    #[serde(default)]
    pub group: Option<String>,
    /// Optional layer-wide bounding-box constraint.
    #[serde(default)]
    pub bbox: Option<Bbox>,
    /// One or more source bindings. Required for vector layers; raster layers
    /// must leave this empty (their tile source lives under `raster:`).
    #[serde(default)]
    pub sources: Vec<SourceBinding>,
    /// Class list, top-down first-match-wins.
    #[serde(default)]
    pub classes: Vec<Class>,
    /// Optional label declaration.
    #[serde(default)]
    pub label: Option<LayerLabel>,
    /// Label-survival policy across decimation levels. Default `Independent`
    /// (label retained even when geometry is pruned at the level).
    #[serde(default)]
    pub label_survival: LabelSurvival,
    /// Raster layer spec. Required when `kind == "raster"`; rejected
    /// otherwise. Mutually exclusive with `sources`, `classes`, and `label`.
    #[serde(default)]
    pub raster: Option<RasterLayerSpec>,
    /// Per-layer WMS metadata and request gating. Defaults to an empty,
    /// permissive block when omitted.
    #[serde(default)]
    pub wms: LayerWms,
    /// Per-layer OWS metadata + cross-protocol request gating. Defaults to
    /// an empty, permissive block when omitted.
    #[serde(default)]
    pub ows: LayerOws,
    /// Optional per-feature template body for GetFeatureInfo responses.
    /// When set, every hit in this layer is rendered with the template and
    /// the rendered string replaces the default key/value table in
    /// `text/plain` and `text/html` (and surfaces as a `"rendered"` field
    /// alongside `attrs` in `application/json`). Mirrors MapServer
    /// `TEMPLATE "path.html"`. Identifier syntax is `{attr}`, matching the
    /// label-text template parser ([`mars_expr::parse_template`]).
    #[serde(default)]
    pub template: Option<String>,
    /// Optional dimension declarations (TIME / ELEVATION / DIM_*). Each
    /// entry partitions the layer's pages along one axis and surfaces a
    /// matching `<Dimension>` element in WMS capabilities plus a KVP
    /// parameter on requests. Dimension-free layers leave this empty and
    /// behave exactly as before; emission is suppressed so existing
    /// (dimension-free) layer JSON stays byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dimensions: LayerDimensions,
}

impl Layer {
    /// Resolved gating decision for any OWS-family operation. The explicit
    /// `ows.request_gating` map wins. When it is silent, every op default-
    /// allows except `WmsGetFeatureInfo` (falls back to the legacy
    /// [`LayerWms::enable_get_feature_info`] opt-in) and the Features Part 4
    /// write ops, which default to *deny* - a collection is read-only until
    /// the operator explicitly opts a write op in.
    #[must_use]
    pub fn permits_op(&self, op: ServiceOp) -> bool {
        if let Some(b) = self.ows.request_gating.get(&op).copied() {
            return b;
        }
        match op {
            ServiceOp::WmsGetFeatureInfo => self.wms.enable_get_feature_info,
            op if op.is_features_write() => false,
            _ => true,
        }
    }

    /// `true` when this layer permits at least one Features Part 4 write op.
    /// Drives conditional advertisement of the transactions conformance
    /// classes so a read-only deployment never claims Part 4.
    #[must_use]
    pub fn permits_any_features_write(&self) -> bool {
        [
            ServiceOp::OgcFeaturesCreateItem,
            ServiceOp::OgcFeaturesReplaceItem,
            ServiceOp::OgcFeaturesUpdateItem,
            ServiceOp::OgcFeaturesDeleteItem,
        ]
        .into_iter()
        .any(|op| self.permits_op(op))
    }
}

/// Half-open scale window with denominator bounds. Shared by [`Layer`],
/// [`Class`] and [`SourceBinding`].
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScaleWindow {
    /// Inclusive lower bound on scale denominator.
    #[serde(default)]
    pub min: Option<u64>,
    /// Exclusive upper bound on scale denominator.
    #[serde(default)]
    pub max: Option<u64>,
}

#[cfg(test)]
mod tests;
