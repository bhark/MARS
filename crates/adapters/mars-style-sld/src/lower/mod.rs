//! rule dispatcher and tree walk. owns the per-rule fan-out across
//! `lower::{point, line, polygon, text, raster}` and the lenient-mode
//! demotion of `Unsupported` symbolizers to warnings.

mod line;
mod marker_shape;
mod point;
mod polygon;
mod raster;
mod scale;
mod text;

use crate::error::{SldError, SldWarning};
use crate::{FeatureTypeStyle, GeomKindHint, RuleImport, UserStyle, ast};

pub(crate) fn lower_user_style(
    us: &ast::UserStyle,
    layer_name: Option<String>,
    warnings: &mut Vec<SldWarning>,
) -> Result<UserStyle, SldError> {
    let mut feature_type_styles = Vec::with_capacity(us.feature_type_styles.len());
    for kind in &us.feature_type_styles {
        let fts = match kind {
            ast::FeatureTypeStyleKind::FeatureTypeStyle(f) => f,
            ast::FeatureTypeStyleKind::CoverageStyle(f) => f,
        };
        feature_type_styles.push(lower_feature_type_style(fts, warnings)?);
    }
    Ok(UserStyle {
        layer_name,
        style_name: us.name.clone(),
        title: us.title.clone(),
        abstract_: us.abstract_.clone(),
        feature_type_styles,
    })
}

pub(crate) fn lower_feature_type_style(
    fts: &ast::FeatureTypeStyle,
    warnings: &mut Vec<SldWarning>,
) -> Result<FeatureTypeStyle, SldError> {
    let mut rules = Vec::with_capacity(fts.rules.len());
    for r in &fts.rules {
        rules.push(lower_rule(r, warnings)?);
    }
    Ok(FeatureTypeStyle {
        name: fts.name.clone(),
        rules,
    })
}

pub(crate) fn lower_rule(r: &ast::Rule, warnings: &mut Vec<SldWarning>) -> Result<RuleImport, SldError> {
    let mut out = RuleImport {
        name: r.name.clone(),
        title: r.title.clone(),
        ..RuleImport::default()
    };

    // ElseFilter has no expression to lower; the rule is treated as the
    // FeatureTypeStyle's catch-all. The Option<Filter>::None case is also
    // "match everything" - both map to RuleImport.when = None.
    if let Some(filter) = r.filter.as_ref() {
        out.when = Some(crate::filter::lower_filter(filter, "Rule/Filter", warnings)?);
    }

    if let Some(raw) = r.min_scale_denominator.as_deref() {
        out.min_scale_denom = Some(scale::parse_scale_denom(raw, "Rule/MinScaleDenominator")?);
    }
    if let Some(raw) = r.max_scale_denominator.as_deref() {
        out.max_scale_denom = Some(scale::parse_scale_denom(raw, "Rule/MaxScaleDenominator")?);
    }

    let mut hint = GeomKindHint::Unknown;
    let mut text_seen = false;
    let mut raster_seen = false;
    for sym in &r.symbolizers {
        match sym {
            ast::Symbolizer::Point(p) => {
                let (style, h) = point::lower_point(p, warnings)?;
                out.passes.push(style);
                hint = merge_hint(hint, h);
            }
            ast::Symbolizer::Line(l) => {
                let (style, h) = line::lower_line(l, warnings)?;
                out.passes.push(style);
                hint = merge_hint(hint, h);
            }
            ast::Symbolizer::Polygon(p) => {
                let (style, h) = polygon::lower_polygon(p, warnings)?;
                out.passes.push(style);
                hint = merge_hint(hint, h);
            }
            ast::Symbolizer::Text(t) => {
                if text_seen {
                    warnings.push(SldWarning {
                        kind: "multiple-text-symbolizers",
                        message: "Rule has more than one TextSymbolizer; only the first is kept".into(),
                        element_path: "Rule/TextSymbolizer".into(),
                    });
                    continue;
                }
                text_seen = true;
                let (style, label_text, placement, _h) = text::lower_text(t, warnings)?;
                out.label = style;
                out.label_text = label_text;
                out.label_placement = placement;
            }
            ast::Symbolizer::Raster(rs) => {
                if raster_seen {
                    warnings.push(SldWarning {
                        kind: "multiple-raster-symbolizers",
                        message: "Rule has more than one RasterSymbolizer; only the first is kept".into(),
                        element_path: "Rule/RasterSymbolizer".into(),
                    });
                    continue;
                }
                raster_seen = true;
                out.raster = Some(raster::lower_raster(rs, warnings)?);
            }
        }
    }

    out.geom_kind_hint = hint;
    Ok(out)
}

fn merge_hint(a: GeomKindHint, b: GeomKindHint) -> GeomKindHint {
    match (a, b) {
        (GeomKindHint::Unknown, x) | (x, GeomKindHint::Unknown) => x,
        (x, y) if x == y => x,
        _ => GeomKindHint::Mixed,
    }
}
