//! Cross-cutting style validators that exceed serde's reach: numeric bounds
//! on hatch + marker fields. Caught at config-load so the renderer never
//! sees zero / negative / non-finite values.

use std::collections::BTreeMap;

use mars_style::{FillPaint, FillSpec, MarkerSymbol, ScaledSize, StrokeGap};

use crate::ConfigError;
use crate::model::StyleEntry;

pub(super) fn validate_styles(styles: &BTreeMap<String, StyleEntry>) -> Result<(), ConfigError> {
    for (name, entry) in styles {
        if let StyleEntry::Passes { passes } = entry
            && passes.is_empty()
        {
            return Err(ConfigError::Invalid(format!(
                "style {name:?} declares an empty passes list; at least one pass is required"
            )));
        }
        // tiny-skia's fill_path implicitly closes an open polyline and paints
        // the enclosed region, so a fill-bearing line style produces a huge
        // unintended fill. catch at load instead of at first render.
        if let StyleEntry::Line(s) = entry
            && s.fill.is_some()
        {
            return Err(ConfigError::Invalid(format!(
                "style {name:?} has type: line with a fill; line styles use stroke, not fill"
            )));
        }
        if let Some(passes) = entry.as_geometry_passes() {
            for s in passes {
                // numeric / shape validation only applies to literal paints;
                // computed specs are mars-expr-validated at parse time.
                if let Some(fp) = s.fill.as_ref().and_then(FillSpec::as_literal) {
                    validate_fill_paint(name, fp)?;
                }
                if let Some(m) = &s.marker {
                    validate_marker_symbol(name, m, s.fill.as_ref().and_then(FillSpec::as_literal))?;
                }
                if let Some(w) = &s.stroke_width {
                    validate_scaled_size(name, "stroke_width", w)?;
                }
                if let Some(g) = &s.stroke_gap {
                    validate_stroke_gap(name, g, s.marker.is_some())?;
                }
                if let Some(t) = s.min_feature_size_px
                    && !(t.is_finite() && t > 0.0)
                {
                    return Err(ConfigError::Invalid(format!(
                        "style {name:?} min_feature_size_px must be a finite positive number, got {t}"
                    )));
                }
            }
        }
        if let Some(label) = entry.as_label() {
            validate_scaled_size(name, "font_size", &label.font_size)?;
        }
    }
    Ok(())
}

// shared `ScaledSize` numeric-bound checks: positive finite base, finite-and-
// ordered optional min/max. mirrors the renderer's behaviour: a degenerate
// authored value never reaches the resolve path.
fn validate_scaled_size(style_name: &str, field: &str, s: &ScaledSize) -> Result<(), ConfigError> {
    if !(s.base_px.is_finite() && s.base_px > 0.0) {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {field}.base_px must be a finite positive number, got {}",
            s.base_px
        )));
    }
    if let Some(v) = s.min_px
        && !(v.is_finite() && v > 0.0)
    {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {field}.min_px must be a finite positive number, got {v}"
        )));
    }
    if let Some(v) = s.max_px
        && !(v.is_finite() && v > 0.0)
    {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {field}.max_px must be a finite positive number, got {v}"
        )));
    }
    if let (Some(lo), Some(hi)) = (s.min_px, s.max_px)
        && lo > hi
    {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {field}.min_px ({lo}) must not exceed max_px ({hi})"
        )));
    }
    Ok(())
}

fn validate_fill_paint(style_name: &str, fp: &FillPaint) -> Result<(), ConfigError> {
    match fp {
        FillPaint::Solid(_) => Ok(()),
        FillPaint::Hatch {
            spacing,
            angle_deg,
            line_width,
            colour: _,
        } => {
            if !(spacing.is_finite() && *spacing > 0.0) {
                return Err(ConfigError::Invalid(format!(
                    "style {style_name:?} hatch.spacing must be a finite positive number, got {spacing}"
                )));
            }
            if !(line_width.is_finite() && *line_width > 0.0) {
                return Err(ConfigError::Invalid(format!(
                    "style {style_name:?} hatch.line_width must be a finite positive number, got {line_width}"
                )));
            }
            if !angle_deg.is_finite() {
                return Err(ConfigError::Invalid(format!(
                    "style {style_name:?} hatch.angle_deg must be finite, got {angle_deg}"
                )));
            }
            Ok(())
        }
        // image `name` is an unconstrained string today; the renderer-side
        // registry is the lookup gate. no numeric bounds to enforce here.
        FillPaint::Image { .. } => Ok(()),
        FillPaint::LinearGradient { stops, start, end } => {
            validate_gradient_stops(style_name, "linear_gradient", stops)?;
            validate_gradient_point(style_name, "linear_gradient.start", start)?;
            validate_gradient_point(style_name, "linear_gradient.end", end)?;
            Ok(())
        }
        FillPaint::RadialGradient { stops, center, radius } => {
            validate_gradient_stops(style_name, "radial_gradient", stops)?;
            validate_gradient_point(style_name, "radial_gradient.center", center)?;
            if !(radius.is_finite() && *radius > 0.0) {
                return Err(ConfigError::Invalid(format!(
                    "style {style_name:?} radial_gradient.radius must be a finite positive number, got {radius}"
                )));
            }
            Ok(())
        }
    }
}

fn validate_gradient_stops(
    style_name: &str,
    kind: &str,
    stops: &[mars_style::GradientStop],
) -> Result<(), ConfigError> {
    if stops.len() < 2 {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {kind} requires at least two stops, got {}",
            stops.len()
        )));
    }
    for s in stops {
        if !(s.offset.is_finite() && (0.0..=1.0).contains(&s.offset)) {
            return Err(ConfigError::Invalid(format!(
                "style {style_name:?} {kind} stop offsets must be finite in [0.0, 1.0], got {}",
                s.offset
            )));
        }
    }
    Ok(())
}

fn validate_gradient_point(style_name: &str, field: &str, p: &[f32; 2]) -> Result<(), ConfigError> {
    if !(p[0].is_finite() && p[1].is_finite()) {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} {field} components must be finite, got [{}, {}]",
            p[0], p[1]
        )));
    }
    Ok(())
}

fn validate_marker_symbol(style_name: &str, m: &MarkerSymbol, fill: Option<&FillPaint>) -> Result<(), ConfigError> {
    validate_scaled_size(style_name, "marker.size", &m.size)?;
    // glyph markers shape a single character via the text path; an empty
    // string has no shape, and non-solid fills (hatch/image) have no
    // meaning for a single-glyph stamp.
    if let mars_style::MarkerShape::Glyph { ch, .. } = &m.shape {
        if ch.is_empty() {
            return Err(ConfigError::Invalid(format!(
                "style {style_name:?} marker.ch must not be empty"
            )));
        }
        if let Some(
            FillPaint::Hatch { .. }
            | FillPaint::Image { .. }
            | FillPaint::LinearGradient { .. }
            | FillPaint::RadialGradient { .. },
        ) = fill
        {
            return Err(ConfigError::Invalid(format!(
                "style {style_name:?} marker is Glyph but fill paint is non-solid; \
                 Glyph markers require a solid fill (or no fill)"
            )));
        }
    }
    // image markers resolve `name` against the renderer's image registry. an
    // empty key never matches an entry, so flag at load-time.
    if let mars_style::MarkerShape::Image { name } = &m.shape
        && name.is_empty()
    {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} marker.name must not be empty"
        )));
    }
    Ok(())
}

fn validate_stroke_gap(style_name: &str, sg: &StrokeGap, has_marker: bool) -> Result<(), ConfigError> {
    if !(sg.interval_px.is_finite() && sg.interval_px > 0.0) {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} stroke_gap.interval_px must be a finite positive number, got {}",
            sg.interval_px
        )));
    }
    if !(sg.initial_px.is_finite() && sg.initial_px >= 0.0) {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} stroke_gap.initial_px must be a finite non-negative number, got {}",
            sg.initial_px
        )));
    }
    if !has_marker {
        return Err(ConfigError::Invalid(format!(
            "style {style_name:?} sets stroke_gap but no marker; stroke_gap stamps the marker along the line, so a marker is required"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
