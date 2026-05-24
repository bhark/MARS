//! raster symbol model. mirrors the meaningful subset of OGC SE 1.1
//! `RasterSymbolizer`: per-pixel opacity, channel selection, contrast
//! enhancement, and a colour ramp (`ColorMap`). the renderer applies the
//! transform to a decoded source raster before compositing.

use serde::{Deserialize, Serialize};

use crate::colour::Colour;

/// Authored raster styling. `None` fields mean "leave the source pixels as
/// they came". the renderer applies fields in a fixed order:
/// channel selection -> contrast enhancement -> colour map -> opacity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RasterSymbol {
    /// Per-symbol alpha multiplier in `[0.0, 1.0]`. composed with the source
    /// raster's own alpha and any per-stop opacity in `color_map`.
    #[serde(default)]
    pub opacity: Option<f32>,
    /// How to fold multi-band source pixels into the rasteriser's RGBA
    /// working space.
    #[serde(default)]
    pub channel_selection: Option<ChannelSelection>,
    /// Pre-colour-map contrast stretch.
    #[serde(default)]
    pub contrast_enhancement: Option<ContrastEnhancement>,
    /// Colour ramp / classification table.
    #[serde(default)]
    pub color_map: Option<ColorMap>,
}

/// Channel selection: source-raster band -> rasteriser channel.
///
/// SLD names bands by string; we keep the authored name and let the source
/// adapter resolve it. For RGB sources `Rgb` selects three bands; for
/// single-band sources `Gray` picks one (typically interpreted via a
/// `ColorMap`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChannelSelection {
    Gray { source: String },
    Rgb { red: String, green: String, blue: String },
}

/// SLD `ContrastEnhancement`. `Normalize` stretches the dynamic range to
/// `[0, 1]`; `Histogram` is a histogram-equalisation hint; `Gamma` applies
/// `out = in^(1/gamma)`. Authored `Normalize`/`Histogram` carry no extra
/// parameters at the SLD layer; `Gamma` carries one positive scalar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContrastEnhancement {
    Normalize,
    Histogram,
    Gamma { value: f32 },
}

/// Colour ramp: ordered stops over a scalar pixel value. The renderer reads
/// the source pixel value (after `ChannelSelection` + `ContrastEnhancement`),
/// finds the bracketing stops, and produces the output colour according to
/// `mode`.
///
/// `stops` is kept in author-supplied order; the renderer expects ascending
/// `value` and treats out-of-order or duplicate stops as authoring errors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ColorMap {
    pub mode: ColorMapMode,
    pub stops: Vec<ColorMapStop>,
}

/// How values between two stops are coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ColorMapMode {
    /// Linear interpolation between bracketing stops in straight RGBA.
    /// SLD `type="ramp"` (the OGC default).
    Ramp,
    /// Nearest-stop (no interpolation). SLD `type="intervals"`.
    Intervals,
    /// Exact match: a source value only colours pixels equal to a stop's
    /// `value`; everything else stays transparent. SLD `type="values"`.
    Values,
}

/// One stop on a [`ColorMap`]. `opacity` defaults to `1.0`; when authored
/// it overrides the stop colour's own alpha so SLD's per-entry opacity
/// composes with the symbol-wide `opacity` predictably.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ColorMapStop {
    pub value: f32,
    pub colour: Colour,
    #[serde(default)]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[cfg(test)]
mod tests;
