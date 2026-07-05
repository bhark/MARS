//! ResolvedClass + the EXPRESSION-to-`when:` lowering. LayerComposite is
//! the layer-wide opacity/blend-mode that the layer threads in so the
//! class can fold it into each pass.

use std::collections::HashMap;

use tracing::warn;

use crate::emitter::{SymbolDef, slugify};

use super::super::class::{ParsedClass, ParsedExpression};
use super::super::style_block::{SinglePass, normalise_line_pass, style_block_to_pass};
use super::label::{ResolvedLabel, class_label_style_name, resolve_label};

/// Layer-wide composite fields lifted from `COMPOSITE { ... }` and applied
/// to every pass at class-resolve time.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LayerComposite {
    pub opacity: Option<f32>,
    pub blend_mode: Option<mars_style::BlendMode>,
}

/// per-layer context shared by every class resolution in the layer.
pub(super) struct ClassContext<'a> {
    pub layer_name: &'a str,
    pub geom_kind: &'a str,
    pub class_item: Option<&'a str>,
    pub label_item: Option<&'a str>,
    pub symbols: &'a HashMap<String, SymbolDef>,
    pub composite: LayerComposite,
    /// this is the layer's only class - a no-EXPRESSION lone class is match-all.
    pub sole_class: bool,
}

#[derive(Debug)]
pub(crate) struct ResolvedClass {
    pub class_name: String,
    pub title: Option<String>,
    pub when: Option<String>,
    pub min_scale_denom: Option<u64>,
    pub max_scale_denom: Option<u64>,
    pub style_type: String,
    pub style_name: String,
    /// One [`SinglePass`] per parsed STYLE block, in declared order. Length
    /// 1 emits a single named `StyleDef` entry; length 2+ emits a
    /// `ClassStyleAttach::Passes` inline on the class.
    pub passes: Vec<SinglePass>,
    pub label: Option<ResolvedLabel>,
    pub unimplemented: Vec<&'static str>,
}

pub(super) fn resolve_class(p: ParsedClass, ctx: &ClassContext<'_>) -> ResolvedClass {
    let geom_kind = ctx.geom_kind;
    let title = p.name.clone();
    let class_name = slugify(&p.name.unwrap_or_else(|| format!("class_l{}", p.class_line)));
    let style_prefix = if geom_kind == "polygon" { "poly" } else { geom_kind };
    let style_name = format!("{}_{}_{}", style_prefix, slugify(ctx.layer_name), class_name);

    // layer-wide COMPOSITE OPACITY composes multiplicatively with any
    // per-pass STYLE.OPACITY; absent pass opacity defaults to 1.0. COMPOSITE
    // COMPOP sets the per-pass blend_mode (no per-STYLE COMPOP in mapfile, so
    // no composition rule is needed).
    let passes: Vec<SinglePass> = p
        .styles
        .iter()
        .map(|sb| {
            let mut pass = style_block_to_pass(sb, ctx.symbols);
            if geom_kind == "line" {
                normalise_line_pass(&mut pass);
            }
            if let Some(layer_op) = ctx.composite.opacity {
                let pass_op = pass.opacity.unwrap_or(1.0);
                pass.opacity = Some((layer_op * pass_op).clamp(0.0, 1.0));
            }
            if let Some(bm) = ctx.composite.blend_mode {
                pass.blend_mode = Some(bm);
            }
            pass
        })
        .collect();

    let when = resolve_when(
        p.expression,
        ctx.class_item,
        title.as_deref(),
        ctx.layer_name,
        p.class_line,
        ctx.sole_class,
    );

    let label = p
        .label
        .map(|pl| resolve_label(pl, &class_label_style_name(ctx.layer_name, &class_name), ctx.label_item));

    let mut unimplemented: Vec<&'static str> = Vec::new();
    for sb in &p.styles {
        for u in &sb.unimplemented {
            if !unimplemented.contains(u) {
                unimplemented.push(*u);
            }
        }
    }
    for pass in &passes {
        for u in &pass.unimplemented {
            if !unimplemented.contains(u) {
                unimplemented.push(*u);
            }
        }
    }

    ResolvedClass {
        class_name,
        title,
        when,
        min_scale_denom: p.min_scale_denom,
        max_scale_denom: p.max_scale_denom,
        style_type: geom_kind.to_string(),
        style_name,
        passes,
        label,
        unimplemented,
    }
}

/// reconcile a class's EXPRESSION shape with the layer's CLASSITEM.
///
/// `BareLiteral`, `Set`, and `Range` are CLASSITEM-relative by construction -
/// they pick up the column at this point. `Regex` is also CLASSITEM-relative
/// but yields `false` (mars_expr has no regex AST); the raw pattern is
/// surfaced via stderr. `Predicate` is self-contained and passes through.
/// `None` falls back to the CLASS NAME / CLASSITEM expansion for un-EXPRESSION'd
/// classes - but only when several classes partition the layer by classitem; a
/// `sole_class` with no EXPRESSION is a plain match-all (no `when:`, no classitem
/// projected), matching MapServer semantics.
///
/// untranslatable expressions emit `when: "false"` so the generated YAML
/// always parses cleanly; the human-readable signal is the stderr `warn!`
/// (counted by the CLI's `--strict` gate).
fn resolve_when(
    expression: Option<ParsedExpression>,
    class_item: Option<&str>,
    title: Option<&str>,
    layer_name: &str,
    class_line: usize,
    sole_class: bool,
) -> Option<String> {
    match expression {
        Some(ParsedExpression::Predicate(s)) => Some(s),
        Some(ParsedExpression::BareLiteral(lit)) => match class_item {
            Some(ci) => Some(format!("{ci} = {lit}")),
            None => {
                warn!(
                    layer = %layer_name,
                    line = class_line,
                    literal = %lit,
                    "CLASS EXPRESSION literal without CLASSITEM; emitting when:false",
                );
                Some("false".to_string())
            }
        },
        Some(ParsedExpression::Set(lits)) => match (class_item, lits.is_empty()) {
            (Some(ci), false) => Some(format_in(ci, &lits)),
            (Some(_), true) => {
                warn!(layer = %layer_name, line = class_line, "CLASS EXPRESSION empty set; emitting when:false");
                Some("false".to_string())
            }
            (None, _) => {
                warn!(
                    layer = %layer_name,
                    line = class_line,
                    "CLASS EXPRESSION set without CLASSITEM; emitting when:false",
                );
                Some("false".to_string())
            }
        },
        Some(ParsedExpression::Regex {
            pattern,
            case_insensitive,
        }) => match class_item {
            Some(ci) => {
                let op = if case_insensitive { "~*" } else { "~" };
                Some(format!("{ci} {op} '{}'", pattern.replace('\'', "''")))
            }
            None => {
                warn!(
                    layer = %layer_name,
                    line = class_line,
                    pattern = %pattern,
                    "CLASS EXPRESSION regex without CLASSITEM; emitting when:false",
                );
                Some("false".to_string())
            }
        },
        Some(ParsedExpression::Range { lo, hi }) => match class_item {
            Some(ci) => Some(format_range(ci, &lo, hi.as_ref())),
            None => {
                let suffix = hi.as_ref().map(|h| format!("{h}")).unwrap_or_default();
                warn!(
                    layer = %layer_name,
                    line = class_line,
                    range = format!("{lo}-{suffix}"),
                    "CLASS EXPRESSION range without CLASSITEM; emitting when:false",
                );
                Some("false".to_string())
            }
        },
        Some(ParsedExpression::Todo(raw)) => {
            warn!(layer = %layer_name, line = class_line, raw = %raw, "CLASS EXPRESSION not translatable; emitting when:false");
            Some("false".to_string())
        }
        None => match (class_item, title) {
            // several no-EXPRESSION classes partition the layer by classitem value;
            // a lone one is a match-all and must not project the classitem column.
            (Some(item), Some(value)) if !sole_class => Some(format!("{item} = '{}'", value.replace('\'', "''"))),
            _ => None,
        },
    }
}

fn format_in(column: &str, lits: &[mars_expr::Literal]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(column.len() + 8 + lits.len() * 6);
    let _ = write!(s, "{column} IN (");
    for (i, lit) in lits.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        let _ = write!(s, "{lit}");
    }
    s.push(')');
    s
}

fn format_range(column: &str, lo: &mars_expr::Literal, hi: Option<&mars_expr::Literal>) -> String {
    match hi {
        Some(hi) => format!("({column} >= {lo} AND {column} <= {hi})"),
        None => format!("{column} >= {lo}"),
    }
}

#[cfg(test)]
mod tests;
