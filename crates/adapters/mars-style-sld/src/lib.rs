//! SLD 1.0.0 / 1.1.0 and SE 1.1.0 import adapter.
//!
//! Transpiles OGC Styled Layer Descriptor XML into the [`mars_style`] model.
//! The public entry point is [`parse_sld`], which returns a typed
//! [`SldImport`] carrying one [`UserStyle`] per `sld:UserStyle` in the
//! document, each broken down into [`FeatureTypeStyle`] and [`RuleImport`]
//! values ready to flatten into `mars_config::Class` instances.

#![forbid(unsafe_code)]

mod ast;
mod colour;
mod error;
mod filter;
mod lower;
mod svg_param;

pub use error::{SldError, SldWarning};

use serde::Serialize;

/// Result of parsing an SLD document. One [`UserStyle`] per `sld:UserStyle`
/// in the source, in document order. `warnings` carries every lossy-mapping
/// or unsupported-feature note encountered during the import; callers may
/// surface them, escalate them, or drop them.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SldImport {
    pub user_styles: Vec<UserStyle>,
    pub warnings: Vec<SldWarning>,
}

/// A single `sld:UserStyle`, contextualised with its enclosing layer name
/// (from `sld:NamedLayer/Name` or `sld:UserLayer/Name` when present).
#[derive(Debug, Clone, Default, Serialize)]
pub struct UserStyle {
    pub layer_name: Option<String>,
    pub style_name: Option<String>,
    pub title: Option<String>,
    pub abstract_: Option<String>,
    pub feature_type_styles: Vec<FeatureTypeStyle>,
}

/// A single `sld:FeatureTypeStyle` (or SE 1.1 `se:CoverageStyle`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct FeatureTypeStyle {
    pub name: Option<String>,
    pub rules: Vec<RuleImport>,
}

/// A single `sld:Rule`, lowered to MARS-native types. `passes` is the
/// ordered list of geometry styles emitted per symbolizer in the rule;
/// `label` is at most one `LabelStyle` (one `TextSymbolizer` per rule by
/// SLD convention) and `label_text` carries the assembled mars-text
/// template (`"prefix [col] suffix"`) since `LabelStyle` itself has no
/// text field. `label_placement` carries the `Placement::Line` derived from
/// `<LinePlacement>`, or `None` when the SLD did not pin a line placement.
/// `when` is the `Display`-formatted [`mars_expr::Expr`] ready for
/// `mars_config::Class.when`. `min_scale_denom` / `max_scale_denom` carry
/// the rule's optional scale window.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RuleImport {
    pub name: Option<String>,
    pub title: Option<String>,
    pub when: Option<String>,
    pub min_scale_denom: Option<u64>,
    pub max_scale_denom: Option<u64>,
    pub passes: Vec<mars_style::Style>,
    pub label: Option<mars_style::LabelStyle>,
    pub label_text: Option<String>,
    pub label_placement: Option<mars_style::Placement>,
    /// Lowered `RasterSymbolizer` body, when the rule had one. At most one
    /// raster symbol per rule by SLD convention; a second is dropped with a
    /// warning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster: Option<mars_style::RasterSymbol>,
    pub geom_kind_hint: GeomKindHint,
}

/// Geometry-kind hint derived from the symbolizers in a rule. Used by
/// downstream flatteners to pick a layer geometry type when authoring SLD
/// did not declare one explicitly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub enum GeomKindHint {
    Point,
    Line,
    Polygon,
    Mixed,
    #[default]
    Unknown,
}

/// Parse an SLD document. Returns a typed [`SldImport`] or a fatal
/// [`SldError`] (malformed XML, unrecoverable expression failure). Lossy
/// mappings and known-but-unsupported features surface as
/// [`SldWarning`] entries on the returned [`SldImport`] - not as errors.
pub fn parse_sld(xml: &str) -> Result<SldImport, SldError> {
    let ast = ast::parse_ast(xml)?;
    let mut warnings = Vec::new();
    let mut user_styles = Vec::new();

    for layer in &ast.layers {
        let (layer_name, styles) = match layer {
            ast::Layer::NamedLayer(nl) => (nl.name.clone(), &nl.styles),
            ast::Layer::UserLayer(ul) => (ul.name.clone(), &ul.styles),
        };
        for ls in styles {
            match ls {
                ast::LayerStyle::UserStyle(us) => {
                    user_styles.push(lower::lower_user_style(us, layer_name.clone(), &mut warnings)?);
                }
                ast::LayerStyle::NamedStyle(ns) => warnings.push(SldWarning {
                    kind: "named-style-reference-dropped",
                    message: format!(
                        "NamedStyle reference `{}` dropped - import resolves UserStyle bodies only",
                        ns.name.as_deref().unwrap_or("")
                    ),
                    element_path: "NamedLayer/NamedStyle".into(),
                }),
            }
        }
    }

    Ok(SldImport { user_styles, warnings })
}

#[cfg(test)]
mod tests;
