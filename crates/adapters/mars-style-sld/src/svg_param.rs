//! Normalises `CssParameter` (SLD 1.0) and `SvgParameter` (SE 1.1) bodies
//! into a single internal `ParamValue` enum.
//!
//! This is the **sole** layer that smooths over FE 1.x vs FE 2.0 parameter
//! value variations: bare text bodies, single `Literal` / `PropertyName`
//! children, and mixed text+element bodies all collapse here. Downstream
//! lowering modules consume [`ParamValue`] only, never raw
//! [`ast::ParameterValueType`] segments.
//!
//! The AST already collapses the `SvgParameter` element name onto
//! `CssParameter` during prefix stripping in [`crate::ast`], so we only see
//! one shape at this layer.

// consumed by sibling lowering modules landing in later packages.
#![allow(dead_code)]

use crate::ast;

/// Normalised parameter-value body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParamValue {
    /// Constant string. Includes empty bodies and single `Literal` children
    /// (with any surrounding pure-whitespace text stripped).
    Literal(String),
    /// Single `PropertyName` reference. Surrounding pure-whitespace text is
    /// ignored; the attribute name is preserved verbatim.
    Property(String),
    /// Text interleaved with element children. Order is preserved.
    Mixed(Vec<Segment>),
}

/// Ordered element of a [`ParamValue::Mixed`] body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    /// Raw text run between elements. Preserved as authored.
    Text(String),
    /// `PropertyName` reference.
    Property(String),
    /// Unrecognised child element (typically an FE 1.1 function). Captured
    /// structurally; lowering passes warn and drop.
    Other,
}

impl ParamValue {
    /// Returns the literal string body if this value is a [`ParamValue::Literal`].
    /// Convenience for the common "extract a colour hex or numeric f32 string" case.
    pub(crate) fn as_literal_str(&self) -> Option<&str> {
        match self {
            ParamValue::Literal(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Normalise a raw [`ast::ParameterValueType`] body into a [`ParamValue`].
///
/// Classification rules:
/// - empty body or a body containing only whitespace text -> `Literal("")`
///   with whitespace preserved when non-empty
/// - bare text only (no element children) -> `Literal(text)` verbatim
/// - single `Literal` element, surrounded only by whitespace text ->
///   `Literal(inner)` with surrounding whitespace dropped
/// - single `PropertyName` element, surrounded only by whitespace text ->
///   `Property(name)` with surrounding whitespace dropped
/// - anything else (multiple elements, mixed text+elements, unknown child)
///   -> `Mixed(...)` preserving order and authored whitespace
pub(crate) fn parameter_value(p: &ast::ParameterValueType) -> ParamValue {
    let mut text_runs: Vec<&str> = Vec::new();
    let mut elements: Vec<&ast::ParameterValueSegment> = Vec::new();

    for seg in &p.value {
        match seg {
            ast::ParameterValueSegment::Text(t) => text_runs.push(t.as_str()),
            other => elements.push(other),
        }
    }

    if elements.is_empty() {
        // pure-text body. preserve as authored (concatenate text runs).
        let joined: String = text_runs.concat();
        return ParamValue::Literal(joined);
    }

    if elements.len() == 1 && text_runs.iter().all(|t| t.trim().is_empty()) {
        // single element with only surrounding whitespace -> classify as
        // that element directly. authored whitespace is dropped because
        // SE-style `<CssParameter><PropertyName>x</PropertyName></CssParameter>`
        // is semantically equivalent to the same with indentation.
        return match elements[0] {
            ast::ParameterValueSegment::Literal(s) => ParamValue::Literal(s.clone()),
            ast::ParameterValueSegment::PropertyName(s) => ParamValue::Property(s.clone()),
            // unknown single child (FE function etc.) -> mixed with one Other segment
            ast::ParameterValueSegment::Other => ParamValue::Mixed(vec![Segment::Other]),
            // unreachable: Text was filtered out above
            ast::ParameterValueSegment::Text(_) => ParamValue::Literal(String::new()),
        };
    }

    ParamValue::Mixed(collect_mixed(&p.value))
}

fn collect_mixed(segs: &[ast::ParameterValueSegment]) -> Vec<Segment> {
    segs.iter()
        .map(|s| match s {
            ast::ParameterValueSegment::Text(t) => Segment::Text(t.clone()),
            ast::ParameterValueSegment::PropertyName(n) => Segment::Property(n.clone()),
            // literal children in a mixed body collapse into text; this
            // matches author intent for `<Literal>foo </Literal><PropertyName.../>`
            ast::ParameterValueSegment::Literal(t) => Segment::Text(t.clone()),
            ast::ParameterValueSegment::Other => Segment::Other,
        })
        .collect()
}

#[cfg(test)]
mod tests;
