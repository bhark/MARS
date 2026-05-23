//! Lowers `sld:TextSymbolizer` into a [`mars_style::LabelStyle`] plus a
//! mars-text label template (the `[col]` interpolation string) and an
//! optional [`mars_style::Placement`] derived from
//! `<LabelPlacement>/<LinePlacement>`.
//!
//! `LabelStyle` carries no label-text field on its own (text lives on
//! `mars_config::LayerLabel.text`), so the returned tuple surfaces the
//! template separately. Lossy mappings (font-style/-weight, comma-separated
//! family lists, vendor options, PropertyName-typed priority,
//! `<se:FormatNumber>`/`<se:FormatDate>` segments) push [`SldWarning`] and
//! continue; only structurally malformed bodies surface as [`SldError`].
//!
//! `LabelPlacement/PointPlacement/AnchorPoint` reduces from a `(x, y)` in
//! `[0,1]` to one of nine [`mars_style::AnchorPosition`] keywords using
//! thirds buckets (`<0.33` / `[0.33, 0.67]` / `>0.67`) on each axis.

use mars_style::{AnchorPosition, Colour, Halo, LabelStyle, LineAngleMode, NumericField, Placement, ScaledSize};

use crate::GeomKindHint;
use crate::ast;
use crate::colour::{apply_opacity, parse_colour};
use crate::error::{SldError, SldWarning};
use crate::filter::normalize_property_name;
use crate::svg_param::parameter_value;

const DEFAULT_FONT_FAMILY: &str = "sans-serif";
const DEFAULT_FONT_SIZE_PX: f32 = 10.0;
const DEFAULT_FILL: Colour = Colour::rgb(0x00, 0x00, 0x00);
// mirrors mars_style::Placement::default_repeat_m() (pub(crate)); kept in
// lock-step so an import-side fixture diff catches drift if upstream changes.
const DEFAULT_REPEAT_M: f64 = 250.0;

/// Lower an `<sld:TextSymbolizer>` body. Returns:
/// - `Option<LabelStyle>`: the lowered label style (None when the symbolizer
///   has neither label text nor any style knobs we map).
/// - `Option<String>`: the assembled label template
///   (`"prefix [col] suffix"` form consumed by `mars_config::LayerLabel.text`).
/// - `Option<Placement>`: a `Placement::Line` derived from `<LinePlacement>`,
///   or `None` for the implicit point/polygon default.
/// - [`GeomKindHint`]: the dispatcher's geometry hint contribution. Text
///   symbolizers don't pin a geometry kind, so this is always `Unknown`; the
///   rule-level kind comes from the geometry symbolizers in the same rule.
pub(crate) type LoweredText = (Option<LabelStyle>, Option<String>, Option<Placement>, GeomKindHint);

#[allow(clippy::ptr_arg)]
pub(crate) fn lower_text(sym: &ast::TextSymbolizer, warnings: &mut Vec<SldWarning>) -> Result<LoweredText, SldError> {
    if sym.geometry.is_some() {
        warnings.push(SldWarning {
            kind: "geometry-dropped",
            message: "TextSymbolizer/Geometry dropped - layer geometry binding is authoritative".into(),
            element_path: "TextSymbolizer/Geometry".into(),
        });
    }
    if sym.graphic.is_some() {
        warnings.push(SldWarning {
            kind: "text-graphic-dropped",
            message: "TextSymbolizer/Graphic (label background) dropped - not modelled".into(),
            element_path: "TextSymbolizer/Graphic".into(),
        });
    }

    let label_text = sym.label.as_ref().and_then(|l| assemble_label(l, warnings));

    let mut style = LabelStyle {
        font_family: DEFAULT_FONT_FAMILY.into(),
        font_size: ScaledSize::from_px(DEFAULT_FONT_SIZE_PX),
        fill: DEFAULT_FILL,
        halo: None,
        priority: 0,
        min_distance: 0.0,
        position: AnchorPosition::default(),
        offset_px: (0.0, 0.0),
        angle: None,
        partials: false,
        force: false,
        wrap_width: None,
        align: mars_style::TextAlign::default(),
        line_spacing: 1.0,
    };

    if let Some(font) = sym.font.as_ref() {
        apply_font(font, &mut style, warnings)?;
    }
    if let Some(fill) = sym.fill.as_ref() {
        apply_fill(fill, &mut style, warnings)?;
    }
    if let Some(halo) = sym.halo.as_ref() {
        apply_halo(halo, &mut style, warnings)?;
    }
    if let Some(raw) = sym.priority.as_deref() {
        apply_priority(raw, &mut style, warnings);
    }
    for vo in &sym.vendor_options {
        warnings.push(SldWarning {
            kind: "vendor-option-dropped",
            message: format!("TextSymbolizer/VendorOption[@name=\"{}\"] dropped", vo.name),
            element_path: "TextSymbolizer/VendorOption".into(),
        });
    }

    let placement = match sym.label_placement.as_ref() {
        Some(lp) => apply_placement(lp, &mut style, warnings)?,
        None => None,
    };

    let style_out = if label_text.is_some() || labelstyle_has_authored_field(sym) {
        Some(style)
    } else {
        None
    };

    Ok((style_out, label_text, placement, GeomKindHint::Unknown))
}

// returns true if the symbolizer carried any authored knob that warrants a
// LabelStyle even when the label body is empty. keeps an entirely-empty
// TextSymbolizer from materialising a default-only label.
fn labelstyle_has_authored_field(sym: &ast::TextSymbolizer) -> bool {
    sym.font.is_some()
        || sym.fill.is_some()
        || sym.halo.is_some()
        || sym.priority.is_some()
        || sym.label_placement.is_some()
}

// assemble the mars-text `[col]` template by concatenating mixed-content
// segments. PropertyName children become `[col]`, literal/text runs come
// through as-is. SE 1.1 function children (FormatNumber, FormatDate, ...)
// warn and contribute nothing.
fn assemble_label(label: &ast::Label, warnings: &mut Vec<SldWarning>) -> Option<String> {
    let mut out = String::new();
    for seg in &label.segments {
        match seg {
            ast::LabelSegment::Text(t) => out.push_str(t),
            ast::LabelSegment::Literal(t) => out.push_str(t),
            ast::LabelSegment::PropertyName(name) => {
                let normalised = normalize_property_name(name);
                if normalised.is_empty() {
                    warnings.push(SldWarning {
                        kind: "label-property-empty",
                        message: "TextSymbolizer/Label/PropertyName with empty body dropped".into(),
                        element_path: "TextSymbolizer/Label/PropertyName".into(),
                    });
                    continue;
                }
                out.push('[');
                out.push_str(normalised);
                out.push(']');
            }
            ast::LabelSegment::Other => warnings.push(SldWarning {
                kind: "label-function-dropped",
                message:
                    "TextSymbolizer/Label contains an SE 1.1 function (FormatNumber/FormatDate/...); segment dropped"
                        .into(),
                element_path: "TextSymbolizer/Label".into(),
            }),
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn apply_font(font: &ast::Font, style: &mut LabelStyle, warnings: &mut Vec<SldWarning>) -> Result<(), SldError> {
    for p in &font.parameters {
        let lit = match parameter_value(p).as_literal_str() {
            Some(s) => s.trim().to_owned(),
            None => {
                warnings.push(SldWarning {
                    kind: "font-param-non-literal",
                    message: format!("Font/CssParameter[@name=\"{}\"] non-literal body dropped", p.name),
                    element_path: "Font/CssParameter".into(),
                });
                continue;
            }
        };
        match p.name.as_str() {
            "font-family" => {
                if lit.contains(',') {
                    warnings.push(SldWarning {
                        kind: "font-family-list-truncated",
                        message: format!(
                            "Font/CssParameter[@name=\"font-family\"] `{lit}` is a comma-separated list; first family used"
                        ),
                        element_path: "Font/CssParameter".into(),
                    });
                    let first = lit.split(',').next().unwrap_or("").trim().to_owned();
                    if !first.is_empty() {
                        style.font_family = first;
                    }
                } else if !lit.is_empty() {
                    style.font_family = lit;
                }
            }
            "font-size" => style.font_size = parse_size(&lit, "font-size")?,
            "font-style" => warnings.push(SldWarning {
                kind: "font-style-dropped",
                message: format!(
                    "Font/CssParameter[@name=\"font-style\"] `{lit}` dropped; mars-style has no italic knob"
                ),
                element_path: "Font/CssParameter".into(),
            }),
            "font-weight" => warnings.push(SldWarning {
                kind: "font-weight-dropped",
                message: format!(
                    "Font/CssParameter[@name=\"font-weight\"] `{lit}` dropped; mars-style has no bold knob"
                ),
                element_path: "Font/CssParameter".into(),
            }),
            other => warnings.push(SldWarning {
                kind: "font-param-unknown",
                message: format!("Font/CssParameter[@name=\"{other}\"] not recognised; dropped"),
                element_path: "Font/CssParameter".into(),
            }),
        }
    }
    Ok(())
}

fn apply_fill(fill: &ast::Fill, style: &mut LabelStyle, warnings: &mut Vec<SldWarning>) -> Result<(), SldError> {
    let mut colour: Option<Colour> = None;
    let mut opacity: Option<f32> = None;
    for p in &fill.parameters {
        let lit = match parameter_value(p).as_literal_str() {
            Some(s) => s.trim().to_owned(),
            None => {
                warnings.push(SldWarning {
                    kind: "fill-param-non-literal",
                    message: format!(
                        "TextSymbolizer/Fill/CssParameter[@name=\"{}\"] non-literal body dropped",
                        p.name
                    ),
                    element_path: "TextSymbolizer/Fill/CssParameter".into(),
                });
                continue;
            }
        };
        match p.name.as_str() {
            "fill" => colour = Some(parse_colour(&lit)?),
            "fill-opacity" => {
                opacity = Some(lit.parse::<f32>().map_err(|_| {
                    SldError::Malformed(format!(
                        "TextSymbolizer/Fill/CssParameter[@name=\"fill-opacity\"] `{lit}` not numeric"
                    ))
                })?);
            }
            other => warnings.push(SldWarning {
                kind: "fill-param-unknown",
                message: format!("TextSymbolizer/Fill/CssParameter[@name=\"{other}\"] not recognised; dropped"),
                element_path: "TextSymbolizer/Fill/CssParameter".into(),
            }),
        }
    }
    if fill.graphic_fill.is_some() {
        warnings.push(SldWarning {
            kind: "text-fill-graphic-dropped",
            message: "TextSymbolizer/Fill/GraphicFill dropped - text fill is a flat colour".into(),
            element_path: "TextSymbolizer/Fill/GraphicFill".into(),
        });
    }
    if let Some(c) = colour {
        style.fill = opacity.map(|o| apply_opacity(c, o)).unwrap_or(c);
    }
    Ok(())
}

fn apply_halo(halo: &ast::Halo, style: &mut LabelStyle, warnings: &mut Vec<SldWarning>) -> Result<(), SldError> {
    let width = match halo.radius.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => raw
            .parse::<f32>()
            .map_err(|_| SldError::Malformed(format!("TextSymbolizer/Halo/Radius `{raw}` not numeric")))?,
        None => 1.0,
    };
    let mut colour = Colour::rgb(0xff, 0xff, 0xff);
    let mut opacity: Option<f32> = None;
    if let Some(fill) = halo.fill.as_ref() {
        for p in &fill.parameters {
            let lit = match parameter_value(p).as_literal_str() {
                Some(s) => s.trim().to_owned(),
                None => {
                    warnings.push(SldWarning {
                        kind: "halo-fill-non-literal",
                        message: format!("Halo/Fill/CssParameter[@name=\"{}\"] non-literal body dropped", p.name),
                        element_path: "TextSymbolizer/Halo/Fill/CssParameter".into(),
                    });
                    continue;
                }
            };
            match p.name.as_str() {
                "fill" => colour = parse_colour(&lit)?,
                "fill-opacity" => {
                    opacity = Some(lit.parse::<f32>().map_err(|_| {
                        SldError::Malformed(format!(
                            "Halo/Fill/CssParameter[@name=\"fill-opacity\"] `{lit}` not numeric"
                        ))
                    })?);
                }
                other => warnings.push(SldWarning {
                    kind: "halo-fill-param-unknown",
                    message: format!("Halo/Fill/CssParameter[@name=\"{other}\"] not recognised; dropped"),
                    element_path: "TextSymbolizer/Halo/Fill/CssParameter".into(),
                }),
            }
        }
    }
    let folded = opacity.map(|o| apply_opacity(colour, o)).unwrap_or(colour);
    style.halo = Some(Halo { colour: folded, width });
    Ok(())
}

fn apply_priority(raw: &str, style: &mut LabelStyle, warnings: &mut Vec<SldWarning>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    // SLD Priority can be a literal or a PropertyName-typed expression. mars-style
    // priority is a static u16; non-literal forms warn and fall back to 0.
    if trimmed.starts_with('<') || trimmed.contains('[') {
        warnings.push(SldWarning {
            kind: "priority-attribute-dropped",
            message: format!("TextSymbolizer/Priority `{raw}` is non-literal; dropped, defaulting to 0"),
            element_path: "TextSymbolizer/Priority".into(),
        });
        return;
    }
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_finite() && (0.0..=f64::from(u16::MAX)).contains(&v) => style.priority = v as u16,
        _ => warnings.push(SldWarning {
            kind: "priority-out-of-range",
            message: format!("TextSymbolizer/Priority `{raw}` not a finite u16 literal; dropped, defaulting to 0"),
            element_path: "TextSymbolizer/Priority".into(),
        }),
    }
}

fn apply_placement(
    lp: &ast::LabelPlacement,
    style: &mut LabelStyle,
    warnings: &mut Vec<SldWarning>,
) -> Result<Option<Placement>, SldError> {
    if let Some(pp) = lp.point_placement.as_ref() {
        apply_point_placement(pp, style, warnings)?;
    }
    if let Some(lp_line) = lp.line_placement.as_ref() {
        return Ok(Some(lower_line_placement(lp_line, warnings)?));
    }
    Ok(None)
}

fn apply_point_placement(
    pp: &ast::PointPlacement,
    style: &mut LabelStyle,
    warnings: &mut Vec<SldWarning>,
) -> Result<(), SldError> {
    if let Some(anchor) = pp.anchor_point.as_ref() {
        let x = parse_optional_unit_float(anchor.x.as_deref(), "AnchorPointX")?;
        let y = parse_optional_unit_float(anchor.y.as_deref(), "AnchorPointY")?;
        style.position = anchor_to_position(x.unwrap_or(0.5), y.unwrap_or(0.5));
    }
    if let Some(disp) = pp.displacement.as_ref() {
        let dx = parse_optional_f32(disp.x.as_deref(), "DisplacementX")?.unwrap_or(0.0);
        let dy = parse_optional_f32(disp.y.as_deref(), "DisplacementY")?.unwrap_or(0.0);
        style.offset_px = (dx, dy);
    }
    if let Some(raw) = pp.rotation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match raw.parse::<f32>() {
            Ok(v) => style.angle = Some(NumericField::Static(v)),
            Err(_) => {
                if let Some(ident) = bracketed_ident(raw) {
                    style.angle = Some(NumericField::Attribute(ident.to_owned()));
                } else {
                    warnings.push(SldWarning {
                        kind: "rotation-dropped",
                        message: format!("PointPlacement/Rotation `{raw}` is not a literal or `[col]`; dropped"),
                        element_path: "TextSymbolizer/LabelPlacement/PointPlacement/Rotation".into(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn lower_line_placement(lp: &ast::LinePlacement, warnings: &mut Vec<SldWarning>) -> Result<Placement, SldError> {
    // SLD Gap is authored in pixels; mars-style Placement::Line.repeat_m is
    // metres in projected CRSs. surface the unit mismatch as a warning so a
    // careful operator can correct it post-import.
    let gap = parse_optional_f32(lp.gap.as_deref(), "LinePlacement/Gap")?;
    if gap.is_some() {
        warnings.push(SldWarning {
            kind: "line-gap-units-assumed-metres",
            message: "LinePlacement/Gap is authored in SLD pixels; carried through as Placement::Line.repeat_m metres"
                .into(),
            element_path: "TextSymbolizer/LabelPlacement/LinePlacement/Gap".into(),
        });
    }
    if lp.initial_gap.is_some() {
        warnings.push(SldWarning {
            kind: "line-initial-gap-dropped",
            message: "LinePlacement/InitialGap dropped - Placement::Line has no initial-offset knob".into(),
            element_path: "TextSymbolizer/LabelPlacement/LinePlacement/InitialGap".into(),
        });
    }
    if lp.generalize_line.is_some() {
        warnings.push(SldWarning {
            kind: "line-generalize-dropped",
            message: "LinePlacement/GeneralizeLine dropped".into(),
            element_path: "TextSymbolizer/LabelPlacement/LinePlacement/GeneralizeLine".into(),
        });
    }
    if lp.perpendicular_offset.is_some() {
        warnings.push(SldWarning {
            kind: "line-perpendicular-offset-dropped",
            message: "LinePlacement/PerpendicularOffset dropped - Placement::Line has no offset knob".into(),
            element_path: "TextSymbolizer/LabelPlacement/LinePlacement/PerpendicularOffset".into(),
        });
    }
    if let Some(repeated) = lp.is_repeated.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && matches!(repeated.to_ascii_lowercase().as_str(), "false" | "0")
    {
        return Ok(Placement::Point);
    }
    // mirrors mars_style::Placement::default_repeat_m() (pub(crate)).
    let repeat_m = gap.map(f64::from).unwrap_or(DEFAULT_REPEAT_M);
    Ok(Placement::Line {
        repeat_m,
        max_angle_delta_deg: 25.0,
        angle_mode: LineAngleMode::Follow,
    })
}

// thirds-bucket the SLD AnchorPoint pair onto the nine-keyword enum.
// AnchorPointY semantics in SLD follow PNG-style (0 = bottom, 1 = top), and
// mars-style AnchorPosition mirrors the bbox-corner naming so we map
// y >= 0.67 → upper, y <= 0.33 → lower, otherwise centre.
fn anchor_to_position(x: f32, y: f32) -> AnchorPosition {
    let h = if x < 0.33 {
        Horiz::L
    } else if x > 0.67 {
        Horiz::R
    } else {
        Horiz::C
    };
    let v = if y > 0.67 {
        Vert::U
    } else if y < 0.33 {
        Vert::L
    } else {
        Vert::C
    };
    match (v, h) {
        (Vert::U, Horiz::L) => AnchorPosition::Ul,
        (Vert::U, Horiz::C) => AnchorPosition::Uc,
        (Vert::U, Horiz::R) => AnchorPosition::Ur,
        (Vert::C, Horiz::L) => AnchorPosition::Cl,
        (Vert::C, Horiz::C) => AnchorPosition::Cc,
        (Vert::C, Horiz::R) => AnchorPosition::Cr,
        (Vert::L, Horiz::L) => AnchorPosition::Ll,
        (Vert::L, Horiz::C) => AnchorPosition::Lc,
        (Vert::L, Horiz::R) => AnchorPosition::Lr,
    }
}

#[derive(Clone, Copy)]
enum Horiz {
    L,
    C,
    R,
}

#[derive(Clone, Copy)]
enum Vert {
    U,
    C,
    L,
}

fn parse_size(raw: &str, ctx: &str) -> Result<ScaledSize, SldError> {
    if let Some(ident) = bracketed_ident(raw) {
        return Ok(ScaledSize {
            base_px: 0.0,
            min_px: None,
            max_px: None,
            ref_denom: None,
            attribute: Some(ident.to_owned()),
        });
    }
    raw.parse::<f32>()
        .map(ScaledSize::from_px)
        .map_err(|_| SldError::Malformed(format!("Font/CssParameter[@name=\"{ctx}\"] `{raw}` not numeric")))
}

fn parse_optional_f32(raw: Option<&str>, ctx: &str) -> Result<Option<f32>, SldError> {
    let Some(raw) = raw else { return Ok(None) };
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<f32>()
        .map(Some)
        .map_err(|_| SldError::Malformed(format!("{ctx} `{raw}` is not a numeric literal")))
}

fn parse_optional_unit_float(raw: Option<&str>, ctx: &str) -> Result<Option<f32>, SldError> {
    let Some(v) = parse_optional_f32(raw, ctx)? else {
        return Ok(None);
    };
    Ok(Some(v.clamp(0.0, 1.0)))
}

fn bracketed_ident(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    if !is_ident(inner) {
        return None;
    }
    Some(inner)
}

fn is_ident(s: &str) -> bool {
    let mut it = s.bytes();
    let Some(first) = it.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    it.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests;
