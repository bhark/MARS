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

/// Result of parsing an SLD document. One [`UserStyle`] per `sld:UserStyle`
/// in the source, in document order. `warnings` carries every lossy-mapping
/// or unsupported-feature note encountered during the import; callers may
/// surface them, escalate them, or drop them.
#[derive(Debug, Clone, Default)]
pub struct SldImport {
    pub user_styles: Vec<UserStyle>,
    pub warnings:    Vec<SldWarning>,
}

/// A single `sld:UserStyle`, contextualised with its enclosing layer name
/// (from `sld:NamedLayer/Name` or `sld:UserLayer/Name` when present).
#[derive(Debug, Clone, Default)]
pub struct UserStyle {
    pub layer_name:          Option<String>,
    pub style_name:          Option<String>,
    pub title:               Option<String>,
    pub abstract_:           Option<String>,
    pub feature_type_styles: Vec<FeatureTypeStyle>,
}

/// A single `sld:FeatureTypeStyle` (or SE 1.1 `se:CoverageStyle`).
#[derive(Debug, Clone, Default)]
pub struct FeatureTypeStyle {
    pub name:  Option<String>,
    pub rules: Vec<RuleImport>,
}

/// A single `sld:Rule`, lowered to MARS-native types. `passes` is the
/// ordered list of geometry styles emitted per symbolizer in the rule;
/// `label` is at most one `LabelStyle` (one `TextSymbolizer` per rule by
/// SLD convention). `when` is the `Display`-formatted [`mars_expr::Expr`]
/// ready for `mars_config::Class.when`. `min_scale_denom` / `max_scale_denom`
/// carry the rule's optional scale window.
#[derive(Debug, Clone, Default)]
pub struct RuleImport {
    pub name:            Option<String>,
    pub title:           Option<String>,
    pub when:            Option<String>,
    pub min_scale_denom: Option<u64>,
    pub max_scale_denom: Option<u64>,
    pub passes:          Vec<mars_style::Style>,
    pub label:           Option<mars_style::LabelStyle>,
    pub geom_kind_hint:  GeomKindHint,
}

/// Geometry-kind hint derived from the symbolizers in a rule. Used by
/// downstream flatteners to pick a layer geometry type when authoring SLD
/// did not declare one explicitly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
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
///
/// Real implementation lands in package [A9]; this stub keeps the public
/// surface stable so parallel agents can land their own modules without
/// touching the crate root.
pub fn parse_sld(xml: &str) -> Result<SldImport, SldError> {
    let _ = xml;
    Ok(SldImport::default())
}
