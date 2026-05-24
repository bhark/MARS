//! per-feature class assignment + label-candidate emission.
//!
//! both bootstrap (snapshot.rs) and incremental rebuild paths invoke these
//! after each page is built: walk the page's features through the layer's
//! pre-parsed `when:` expressions and label spec, produce
//!   - `Vec<(feature_id, class_index)>` for the class-assignment sidecar, and
//!   - `Vec<LabelCandidate>` for the label sidecar.
//!
//! evaluation runs in-process via `mars_expr::eval`. SQL-side lowering is
//! preserved in `mars-source-postgres::lower` for runtime read paths but not
//! used at compile time so the snapshot and rebuild paths share one code
//! path against fetched rows.

use mars_artifact::{FeatureGeom, GeomKind, LabelCandidate, LabelShape};
use mars_expr::{AttributeAccess, Expr, Literal, Template, eval, eval_template};
use mars_source::AttrValue;
use mars_style::{LabelSurvival, Placement, PolygonStrategy};

use crate::polylabel;

/// adapter over a row's attribute slice. `mars-source::AttrValue` maps 1:1 to
/// `mars-expr::Literal`; missing names return `None` (becomes
/// `ExprError::UnknownIdent` only if the expression actually reads the name).
pub(crate) struct RowAttrs<'a> {
    pub fields: &'a [(String, AttrValue)],
}

impl<'a> RowAttrs<'a> {
    #[must_use]
    pub(crate) fn new(fields: &'a [(String, AttrValue)]) -> Self {
        Self { fields }
    }
}

impl<'a> AttributeAccess for RowAttrs<'a> {
    fn get(&self, name: &str) -> Option<Literal> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| attr_to_literal(v.clone()))
    }
}

fn attr_to_literal(v: AttrValue) -> Literal {
    match v {
        AttrValue::Null => Literal::Null,
        AttrValue::Bool(b) => Literal::Bool(b),
        AttrValue::Int(i) => Literal::Int(i),
        AttrValue::Float(f) => Literal::Float(f),
        AttrValue::String(s) => Literal::String(s),
    }
}

/// one class's match predicate, evaluated top-down by [`assign_class`].
/// kept as a flat enum so the eval loop branches once per class with no
/// hidden allocations.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClassPredicate {
    /// typed `when:` expression; matches when eval returns `Bool(true)`.
    When(Expr),
    /// catch-all (no `when:`, not flagged else): always matches.
    Always,
    /// explicit "else" branch: matches only if no prior class matched. when
    /// multiple else classes appear, only the first in source order fires
    /// (it consumes the no-prior-match condition).
    Else,
}

/// build a `ClassPredicate` from a `ClassPlan`'s pre-parsed `when` + the
/// authored `is_else` flag. when both `when` and `is_else` are set the
/// config validator already rejected the class, so this prefers `Else`
/// defensively so the eval path stays deterministic if validation is ever
/// bypassed.
#[must_use]
pub(crate) fn class_predicate_from_plan(when: &Option<Expr>, is_else: bool) -> ClassPredicate {
    if is_else {
        ClassPredicate::Else
    } else {
        match when {
            Some(expr) => ClassPredicate::When(expr.clone()),
            None => ClassPredicate::Always,
        }
    }
}

/// walk classes top-down, first match wins. `Always` always matches;
/// `When(expr)` matches when the expression evaluates `true`; `Else` fires
/// iff no prior class matched (a "fall-through" branch). returns the class
/// index, or `None` when no class matches (the renderer skips the feature).
/// class index is bounded by `u16` so it fits the wire format of the
/// class-assignment sidecar; we surface `None` for layers with `> u16::MAX`
/// classes rather than truncate.
#[must_use]
pub(crate) fn assign_class<A: AttributeAccess>(predicates: &[ClassPredicate], attrs: &A) -> Option<u16> {
    for (idx, pred) in predicates.iter().enumerate() {
        let class_index: u16 = match u16::try_from(idx) {
            Ok(v) => v,
            Err(_) => return None,
        };
        let matches = match pred {
            ClassPredicate::Always => true,
            ClassPredicate::When(expr) => matches!(eval(expr, attrs), Ok(Literal::Bool(true))),
            // else takes the no-prior-match slot. since the loop returns on
            // any prior match, reaching this arm implies all prior classes
            // missed - so else fires unconditionally here.
            ClassPredicate::Else => true,
        };
        if matches {
            return Some(class_index);
        }
    }
    None
}

/// resolved label spec carried from the layer plan into the per-feature
/// emit path. `text` is pre-parsed; `placement` is fully resolved to one
/// of the three placement variants.
#[derive(Debug, Clone)]
pub(crate) struct LabelSpec<'a> {
    pub priority: u16,
    pub text: &'a Template,
    pub placement: &'a Placement,
    pub style_ref_idx: u16,
}

/// decide whether this feature emits a label candidate at this level, and
/// build it. `feature_idx` is the per-page slot when the feature was paged
/// at this level, or `None` when its geometry was pruned by the level's
/// `passes_min_size` filter.
///
/// Decimation: with `Independent` the label survives even when
/// the geometry is pruned (prevents floating-anchor-with-no-feature at
/// low zoom); with `FollowGeometry` the label is dropped alongside.
#[must_use]
pub(crate) fn emit_label_candidate<A: AttributeAccess>(
    feature: &FeatureGeom,
    feature_idx: Option<u32>,
    attrs: &A,
    spec: &LabelSpec<'_>,
    survival: LabelSurvival,
    min_priority: u32,
) -> Option<LabelCandidate> {
    if feature_idx.is_none() && matches!(survival, LabelSurvival::FollowGeometry) {
        return None;
    }
    if u32::from(spec.priority) < min_priority {
        return None;
    }
    let text = expand_template(spec.text, attrs)?;
    let shape = label_shape_from_geom(feature, spec.placement)?;
    Some(LabelCandidate {
        feature_idx,
        foreign_origin: false,
        priority: spec.priority,
        style_ref_idx: spec.style_ref_idx,
        shape,
        text,
    })
}

// forgiving: missing/null idents render as empty (matches `eval_template`
// semantics, allowing multi-component templates like `{name} ({pop})` to
// survive sparse rows). drop only when the entire expansion is whitespace
// since a blank label is never worth emitting.
fn expand_template<A: AttributeAccess>(t: &Template, attrs: &A) -> Option<String> {
    let out = eval_template(t, attrs).ok()?;
    if out.chars().all(char::is_whitespace) {
        return None;
    }
    Some(out)
}

fn label_shape_from_geom(feature: &FeatureGeom, placement: &Placement) -> Option<LabelShape> {
    match (&feature.geom, placement) {
        (GeomKind::Point([x, y]), _) => Some(LabelShape::Point {
            x: *x as f32,
            y: *y as f32,
        }),
        (GeomKind::MultiPoint(pts), _) => pts.first().map(|&[x, y]| LabelShape::Point {
            x: x as f32,
            y: y as f32,
        }),
        (GeomKind::LineString(line), Placement::Line { .. }) if !line.is_empty() => Some(LabelShape::Polyline(
            line.iter().map(|&[x, y]| (x as f32, y as f32)).collect(),
        )),
        (GeomKind::MultiLineString(parts), Placement::Line { .. }) => parts
            .iter()
            .find(|p| !p.is_empty())
            .map(|p| LabelShape::Polyline(p.iter().map(|&[x, y]| (x as f32, y as f32)).collect())),
        (GeomKind::LineString(line), _) if !line.is_empty() => {
            let mid = line[line.len() / 2];
            Some(LabelShape::Point {
                x: mid[0] as f32,
                y: mid[1] as f32,
            })
        }
        (g @ (GeomKind::Polygon(_) | GeomKind::MultiPolygon(_)), Placement::Polygon { strategy }) => {
            let poly = polylabel::pick_largest_polygon(g)?;
            let [x, y] = match strategy {
                PolygonStrategy::Polylabel => {
                    let prec = polylabel::default_precision(poly);
                    polylabel::pole_of_inaccessibility(poly, prec)
                }
                PolygonStrategy::Centroid => polylabel::centroid(poly),
            };
            Some(LabelShape::PolygonAnchor {
                x: x as f32,
                y: y as f32,
            })
        }
        // placement / geometry mismatch: drop. catches e.g. polygon placement
        // applied to a line-typed layer; config validation rejects most cases
        // already.
        _ => None,
    }
}

#[cfg(test)]
mod tests;
