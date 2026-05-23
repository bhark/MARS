//! lower `sld:LineSymbolizer` into a [`mars_style::Style`].
//!
//! Also exposes [`lower_stroke`], the CssParameter-walking helper that A8
//! polygon-lowering reuses for its stroke leg. The split keeps the
//! SVG-style parameter table (`stroke`, `stroke-width`, `stroke-dasharray`,
//! ...) in one place; line- and polygon-symbolizer surfaces only add the
//! container-specific knobs (`PerpendicularOffset`, `GraphicStroke`,
//! `Geometry`).

// consumed by lower::polygon (A8) and bin/mars-import-sld (A10).
#![allow(dead_code)]

use mars_style::{Colour, LineCap, LineJoin, ScaledSize, StrokeGap, Style};

use crate::ast;
use crate::colour::{apply_opacity, parse_colour};
use crate::error::{SldError, SldWarning};
use crate::lower::marker_shape::{MarkerSpec, lower_graphic};
use crate::svg_param::parameter_value;

use crate::GeomKindHint;

/// Stroke fields lifted off `<sld:Stroke>`'s CssParameter list. Returned by
/// [`lower_stroke`] so line- and polygon-symbolizer lowering can plumb the
/// same shape onto their respective `Style` fields without duplicating the
/// SVG-style parameter table.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StrokeBits {
    pub colour: Option<Colour>,
    pub width: Option<ScaledSize>,
    pub linecap: Option<LineCap>,
    pub linejoin: Option<LineJoin>,
    pub dasharray: Option<Vec<f32>>,
}

/// Lower an `<sld:Stroke>` body. Walks `CssParameter` children and folds
/// `stroke-opacity` into the colour alpha so downstream consumers see one
/// `Colour` per stroke leg. Lossy mappings (`stroke-dashoffset`,
/// non-literal parameter bodies) push [`SldWarning`] and continue.
pub(crate) fn lower_stroke(s: &ast::Stroke, warnings: &mut Vec<SldWarning>) -> Result<StrokeBits, SldError> {
    let mut colour: Option<Colour> = None;
    let mut opacity: Option<f32> = None;
    let mut out = StrokeBits::default();

    for p in &s.parameters {
        let lit = match parameter_value(p).as_literal_str() {
            Some(s) => s.trim().to_owned(),
            None => {
                warnings.push(SldWarning {
                    kind: "stroke-param-non-literal",
                    message: format!("Stroke/CssParameter[@name=\"{}\"] non-literal body dropped", p.name),
                    element_path: "Stroke/CssParameter".into(),
                });
                continue;
            }
        };
        match p.name.as_str() {
            "stroke" => colour = Some(parse_colour(&lit)?),
            "stroke-opacity" => opacity = Some(parse_float(&lit, "stroke-opacity")?),
            "stroke-width" => out.width = Some(parse_width(&lit)?),
            "stroke-linecap" => out.linecap = parse_linecap(&lit, warnings),
            "stroke-linejoin" => out.linejoin = parse_linejoin(&lit, warnings),
            "stroke-dasharray" => out.dasharray = parse_dasharray(&lit, warnings),
            "stroke-dashoffset" => {
                warnings.push(SldWarning {
                    kind: "stroke-dashoffset-dropped",
                    message: format!("Stroke/CssParameter[@name=\"stroke-dashoffset\"] value `{lit}` dropped"),
                    element_path: "Stroke/CssParameter".into(),
                });
            }
            other => {
                warnings.push(SldWarning {
                    kind: "stroke-param-unknown",
                    message: format!("Stroke/CssParameter[@name=\"{other}\"] not recognised, dropped"),
                    element_path: "Stroke/CssParameter".into(),
                });
            }
        }
    }

    if let (Some(c), Some(a)) = (colour, opacity) {
        colour = Some(apply_opacity(c, a));
    }
    out.colour = colour;
    Ok(out)
}

/// Lower an `<sld:LineSymbolizer>`. Stroke parameters route through
/// [`lower_stroke`]; `GraphicStroke` (stamp-along-line) lifts onto
/// `Style.marker` + `Style.stroke_gap`; `PerpendicularOffset` lifts onto
/// `Style.stroke_offset_px`. `Geometry` is preserved as a hint only - the
/// rule-level dispatcher (A9) wires geometry-property overrides if needed.
pub(crate) fn lower_line(
    sym: &ast::LineSymbolizer,
    warnings: &mut Vec<SldWarning>,
) -> Result<(Style, GeomKindHint), SldError> {
    let mut style = Style::default();

    if let Some(stroke) = sym.stroke.as_ref() {
        let bits = lower_stroke(stroke, warnings)?;
        style.stroke = bits.colour;
        style.stroke_width = bits.width;
        style.stroke_linecap = bits.linecap;
        style.stroke_linejoin = bits.linejoin;
        style.stroke_dasharray = bits.dasharray;

        if let Some(gs) = stroke.graphic_stroke.as_ref() {
            apply_graphic_stroke(gs, &mut style, warnings)?;
        }
        if stroke.graphic_fill.is_some() {
            warnings.push(SldWarning {
                kind: "graphic-fill-on-line-dropped",
                message: "LineSymbolizer/Stroke/GraphicFill is ignored; lines use GraphicStroke for marker stamping"
                    .into(),
                element_path: "LineSymbolizer/Stroke/GraphicFill".into(),
            });
        }
    }

    if let Some(raw) = sym.perpendicular_offset.as_deref() {
        let t = raw.trim();
        if !t.is_empty() {
            match t.parse::<f32>() {
                Ok(v) => style.stroke_offset_px = Some(v),
                Err(_) => warnings.push(SldWarning {
                    kind: "perpendicular-offset-non-numeric",
                    message: format!("LineSymbolizer/PerpendicularOffset `{raw}` is not a numeric literal; dropped"),
                    element_path: "LineSymbolizer/PerpendicularOffset".into(),
                }),
            }
        }
    }

    Ok((style, GeomKindHint::Line))
}

fn apply_graphic_stroke(
    gs: &ast::GraphicStroke,
    style: &mut Style,
    warnings: &mut Vec<SldWarning>,
) -> Result<(), SldError> {
    let Some(graphic) = gs.graphic.as_ref() else {
        return Err(SldError::Malformed(
            "LineSymbolizer/Stroke/GraphicStroke without a Graphic child".into(),
        ));
    };
    match lower_graphic(graphic, warnings)? {
        MarkerSpec::Marker(bits) => {
            style.marker = Some(bits.symbol);
            // marker-level fill/stroke are not exposed on Style for line stamps;
            // a point-symbol's fill is implicit in its rasterisation. flag only
            // when the author set them so future round-trips can be audited.
            if bits.fill.is_some() || bits.stroke.is_some() {
                warnings.push(SldWarning {
                    kind: "graphic-stroke-mark-paint-dropped",
                    message: "GraphicStroke/Graphic/Mark fill+stroke are folded into the marker shape".into(),
                    element_path: "LineSymbolizer/Stroke/GraphicStroke/Graphic/Mark".into(),
                });
            }
            if let Some(op) = bits.opacity {
                style.opacity = Some(style.opacity.unwrap_or(1.0) * op);
            }
        }
        MarkerSpec::Hatch(_) | MarkerSpec::Image(_) => {
            warnings.push(SldWarning {
                kind: "graphic-stroke-degraded",
                message: "LineSymbolizer/Stroke/GraphicStroke only supports point-marker Graphics; degraded".into(),
                element_path: "LineSymbolizer/Stroke/GraphicStroke".into(),
            });
            return Ok(());
        }
    }

    let interval_px = parse_optional_f32(gs.gap.as_deref(), "GraphicStroke/Gap")?.unwrap_or(0.0);
    let initial_px = parse_optional_f32(gs.initial_gap.as_deref(), "GraphicStroke/InitialGap")?.unwrap_or(0.0);
    style.stroke_gap = Some(StrokeGap {
        interval_px,
        initial_px,
    });
    Ok(())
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

fn parse_float(raw: &str, ctx: &str) -> Result<f32, SldError> {
    raw.parse::<f32>()
        .map_err(|_| SldError::Malformed(format!("Stroke/CssParameter[@name=\"{ctx}\"] `{raw}` not numeric")))
}

fn parse_width(raw: &str) -> Result<ScaledSize, SldError> {
    if let Some(ident) = bracketed_ident(raw) {
        return Ok(ScaledSize {
            base_px: 0.0,
            min_px: None,
            max_px: None,
            ref_denom: None,
            attribute: Some(ident.to_owned()),
        });
    }
    raw.parse::<f32>().map(ScaledSize::from_px).map_err(|_| {
        SldError::Malformed(format!(
            "Stroke/CssParameter[@name=\"stroke-width\"] `{raw}` not numeric"
        ))
    })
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

fn parse_linecap(raw: &str, warnings: &mut Vec<SldWarning>) -> Option<LineCap> {
    match raw.to_ascii_lowercase().as_str() {
        "butt" => Some(LineCap::Butt),
        "round" => Some(LineCap::Round),
        "square" => Some(LineCap::Square),
        other => {
            warnings.push(SldWarning {
                kind: "stroke-linecap-unknown",
                message: format!("stroke-linecap `{other}` is not one of butt/round/square; dropped"),
                element_path: "Stroke/CssParameter".into(),
            });
            None
        }
    }
}

fn parse_linejoin(raw: &str, warnings: &mut Vec<SldWarning>) -> Option<LineJoin> {
    match raw.to_ascii_lowercase().as_str() {
        "miter" | "mitre" => Some(LineJoin::Miter),
        "round" => Some(LineJoin::Round),
        "bevel" => Some(LineJoin::Bevel),
        other => {
            warnings.push(SldWarning {
                kind: "stroke-linejoin-unknown",
                message: format!("stroke-linejoin `{other}` is not one of miter/round/bevel; dropped"),
                element_path: "Stroke/CssParameter".into(),
            });
            None
        }
    }
}

fn parse_dasharray(raw: &str, warnings: &mut Vec<SldWarning>) -> Option<Vec<f32>> {
    // SLD dasharray is whitespace-separated; tolerate commas as separators
    // since some authoring tools emit `5,5`.
    let parts: Vec<&str> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        match part.parse::<f32>() {
            Ok(v) => out.push(v),
            Err(_) => {
                warnings.push(SldWarning {
                    kind: "stroke-dasharray-malformed",
                    message: format!("stroke-dasharray segment `{part}` not numeric; entire dasharray dropped"),
                    element_path: "Stroke/CssParameter".into(),
                });
                return None;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
