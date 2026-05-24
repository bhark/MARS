//! Lowers `sld:PolygonSymbolizer` into a [`mars_style::Style`].
//!
//! Fill walks the SVG-style CssParameter table (`fill`, `fill-opacity`) and
//! either produces [`FillPaint::Solid`] or, if `<GraphicFill>` is present,
//! defers to [`crate::lower::marker_shape::lower_graphic`] and folds the
//! result into [`FillPaint::Hatch`] / [`FillPaint::Image`] / a degraded
//! [`FillPaint::Solid`] for the generic-mark case. Stroke reuses
//! [`crate::lower::line::lower_stroke`] so the SVG-style stroke knobs live
//! in one place.

use mars_style::{Colour, FillPaint, FillSpec, GradientStop, Style};

use crate::GeomKindHint;
use crate::ast;
use crate::colour::{apply_opacity, parse_colour};
use crate::error::{SldError, SldWarning};
use crate::lower::line::lower_stroke;
use crate::lower::marker_shape::{HatchBits, ImageBits, MarkerSpec, lower_graphic};
use crate::svg_param::parameter_value;

/// Lower a `<PolygonSymbolizer>` body into a `Style` plus a polygon
/// geometry-kind hint. Lossy mappings push [`SldWarning`]; only unrecoverable
/// nested failures surface as [`SldError`].
#[allow(clippy::ptr_arg)]
pub(crate) fn lower_polygon(
    sym: &ast::PolygonSymbolizer,
    warnings: &mut Vec<SldWarning>,
) -> Result<(Style, GeomKindHint), SldError> {
    if sym.geometry.is_some() {
        warnings.push(SldWarning {
            kind: "geometry-dropped",
            message: "PolygonSymbolizer/Geometry dropped - layer geometry binding is authoritative".into(),
            element_path: "PolygonSymbolizer/Geometry".into(),
        });
    }
    if sym.displacement.is_some() {
        warnings.push(SldWarning {
            kind: "displacement-dropped",
            message: "PolygonSymbolizer/Displacement dropped".into(),
            element_path: "PolygonSymbolizer/Displacement".into(),
        });
    }

    let mut style = Style::default();

    if let Some(fill) = sym.fill.as_ref() {
        apply_fill(fill, &mut style, warnings)?;
    }

    if let Some(stroke) = sym.stroke.as_ref() {
        let bits = lower_stroke(stroke, warnings)?;
        style.stroke = bits.colour;
        style.stroke_width = bits.width;
        style.stroke_linecap = bits.linecap;
        style.stroke_linejoin = bits.linejoin;
        style.stroke_dasharray = bits.dasharray;
        if stroke.graphic_stroke.is_some() {
            warnings.push(SldWarning {
                kind: "graphic-stroke-on-polygon-dropped",
                message: "PolygonSymbolizer/Stroke/GraphicStroke dropped - polygon outline stamping not modelled"
                    .into(),
                element_path: "PolygonSymbolizer/Stroke/GraphicStroke".into(),
            });
        }
        if stroke.graphic_fill.is_some() {
            warnings.push(SldWarning {
                kind: "graphic-fill-on-stroke-dropped",
                message: "PolygonSymbolizer/Stroke/GraphicFill dropped - applies only to Fill".into(),
                element_path: "PolygonSymbolizer/Stroke/GraphicFill".into(),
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
                    message: format!("PolygonSymbolizer/PerpendicularOffset `{raw}` is not numeric; dropped"),
                    element_path: "PolygonSymbolizer/PerpendicularOffset".into(),
                }),
            }
        }
    }

    Ok((style, GeomKindHint::Polygon))
}

// fill dispatch precedence:
// 1. VendorOption[name="gradient"] - mars convention for sld gradient fills
// 2. GraphicFill                   - sld spec graphic-based fill
// 3. CssParameter fill/fill-opacity - sld spec solid colour
//
// gradient wins over both because authors who opt into the vendor extension
// have explicitly chosen the procedural paint; graphicfill wins over solid
// per the sld spec.
fn apply_fill(fill: &ast::Fill, style: &mut Style, warnings: &mut Vec<SldWarning>) -> Result<(), SldError> {
    let (colour, opacity) = extract_fill_paint(fill, warnings)?;

    if let Some(vo) = find_gradient_vendor_option(&fill.vendor_options) {
        let paint = parse_gradient_vendor_option(&vo.value, warnings)?;
        style.fill = Some(FillSpec::Literal(paint));
        if let Some(o) = opacity {
            style.opacity = Some(o);
        }
        warn_unused_fill_companions(colour.is_some(), fill.graphic_fill.is_some(), warnings);
        warn_other_vendor_options(&fill.vendor_options, warnings);
        return Ok(());
    }
    warn_other_vendor_options(&fill.vendor_options, warnings);

    if let Some(gf) = fill.graphic_fill.as_ref() {
        apply_graphic_fill(gf, style, opacity, warnings)?;
        // `fill`/`fill-opacity` CssParameters are spec-ambiguous when
        // GraphicFill is also present; the inner Graphic supplies its own
        // colour, so we surface the duplication as a warning rather than
        // letting it silently override.
        if colour.is_some() {
            warnings.push(SldWarning {
                kind: "fill-css-shadowed-by-graphic",
                message:
                    "PolygonSymbolizer/Fill has both CssParameter colour and GraphicFill; CssParameter colour ignored"
                        .into(),
                element_path: "PolygonSymbolizer/Fill".into(),
            });
        }
        return Ok(());
    }

    if let Some(c) = colour {
        let folded = opacity.map(|o| apply_opacity(c, o)).unwrap_or(c);
        style.fill = Some(FillSpec::Literal(FillPaint::Solid(folded)));
        if let Some(o) = opacity {
            // fill-opacity also flows onto Style.opacity so a downstream
            // ResolvedStyle multiplier is consistent with the alpha we baked
            // into the colour. callers can choose to interpret one or the
            // other; we expose both for round-trip fidelity.
            style.opacity = Some(o);
        }
    }
    Ok(())
}

fn find_gradient_vendor_option(vos: &[ast::VendorOption]) -> Option<&ast::VendorOption> {
    vos.iter().find(|v| v.name.eq_ignore_ascii_case("gradient"))
}

fn warn_unused_fill_companions(has_solid: bool, has_graphic: bool, warnings: &mut Vec<SldWarning>) {
    if has_solid {
        warnings.push(SldWarning {
            kind: "fill-css-shadowed-by-gradient",
            message:
                "PolygonSymbolizer/Fill has both CssParameter colour and gradient VendorOption; CssParameter ignored"
                    .into(),
            element_path: "PolygonSymbolizer/Fill".into(),
        });
    }
    if has_graphic {
        warnings.push(SldWarning {
            kind: "graphic-fill-shadowed-by-gradient",
            message: "PolygonSymbolizer/Fill GraphicFill ignored - gradient VendorOption wins".into(),
            element_path: "PolygonSymbolizer/Fill".into(),
        });
    }
}

fn warn_other_vendor_options(vos: &[ast::VendorOption], warnings: &mut Vec<SldWarning>) {
    for vo in vos {
        if vo.name.eq_ignore_ascii_case("gradient") {
            continue;
        }
        warnings.push(SldWarning {
            kind: "fill-vendor-option-unknown",
            message: format!("PolygonSymbolizer/Fill/VendorOption[@name=\"{}\"] dropped", vo.name),
            element_path: "PolygonSymbolizer/Fill/VendorOption".into(),
        });
    }
}

// Parse the body of `<VendorOption name="gradient">...</VendorOption>` into a
// FillPaint. Grammar:
//   body      := kind ';' kv (';' kv)*
//   kind      := "linear" | "radial"
//   kv        := key '=' value
//   key       := "start" | "end" | "center" | "radius" | "stops"
//   start/end/center := "x,y"      (floats, bbox-relative)
//   radius           := f32        (bbox-relative)
//   stops            := "off:#rrggbb[aa],off:#rrggbb[aa],..." (>=2 stops)
//
// linear requires start+end+stops. radial requires center+radius+stops. unknown
// keys are warned and dropped so authors can experiment without breaking the
// parse. validation matches what mars-style's serde de does at config-load.
fn parse_gradient_vendor_option(body: &str, warnings: &mut Vec<SldWarning>) -> Result<FillPaint, SldError> {
    let mut tokens = body.split(';').map(str::trim).filter(|t| !t.is_empty());
    let kind = tokens
        .next()
        .ok_or_else(|| SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[gradient]: empty body".into()))?;

    let mut start: Option<[f32; 2]> = None;
    let mut end: Option<[f32; 2]> = None;
    let mut center: Option<[f32; 2]> = None;
    let mut radius: Option<f32> = None;
    let mut stops: Option<Vec<GradientStop>> = None;

    for kv in tokens {
        let Some((k, v)) = kv.split_once('=') else {
            return Err(SldError::Malformed(format!(
                "PolygonSymbolizer/Fill/VendorOption[gradient]: expected key=value in `{kv}`"
            )));
        };
        let key = k.trim();
        let val = v.trim();
        match key.to_ascii_lowercase().as_str() {
            "start" => start = Some(parse_pair_f32(val, "start")?),
            "end" => end = Some(parse_pair_f32(val, "end")?),
            "center" => center = Some(parse_pair_f32(val, "center")?),
            "radius" => {
                radius = Some(val.parse::<f32>().map_err(|_| {
                    SldError::Malformed(format!(
                        "PolygonSymbolizer/Fill/VendorOption[gradient]: radius `{val}` not numeric"
                    ))
                })?)
            }
            "stops" => stops = Some(parse_stops(val)?),
            _ => warnings.push(SldWarning {
                kind: "gradient-vendor-option-key-unknown",
                message: format!("VendorOption[gradient] key `{key}` dropped"),
                element_path: "PolygonSymbolizer/Fill/VendorOption".into(),
            }),
        }
    }

    let stops = stops
        .ok_or_else(|| SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[gradient]: missing `stops`".into()))?;
    if stops.len() < 2 {
        return Err(SldError::Malformed(
            "PolygonSymbolizer/Fill/VendorOption[gradient]: at least two stops are required".into(),
        ));
    }

    match kind.to_ascii_lowercase().as_str() {
        "linear" => {
            let start = start.ok_or_else(|| {
                SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[linear gradient]: missing `start`".into())
            })?;
            let end = end.ok_or_else(|| {
                SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[linear gradient]: missing `end`".into())
            })?;
            if center.is_some() || radius.is_some() {
                warnings.push(SldWarning {
                    kind: "gradient-vendor-option-irrelevant-key",
                    message: "VendorOption[linear gradient] ignored center/radius keys".into(),
                    element_path: "PolygonSymbolizer/Fill/VendorOption".into(),
                });
            }
            Ok(FillPaint::LinearGradient { stops, start, end })
        }
        "radial" => {
            let center = center.ok_or_else(|| {
                SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[radial gradient]: missing `center`".into())
            })?;
            let radius = radius.ok_or_else(|| {
                SldError::Malformed("PolygonSymbolizer/Fill/VendorOption[radial gradient]: missing `radius`".into())
            })?;
            if start.is_some() || end.is_some() {
                warnings.push(SldWarning {
                    kind: "gradient-vendor-option-irrelevant-key",
                    message: "VendorOption[radial gradient] ignored start/end keys".into(),
                    element_path: "PolygonSymbolizer/Fill/VendorOption".into(),
                });
            }
            Ok(FillPaint::RadialGradient { stops, center, radius })
        }
        other => Err(SldError::Malformed(format!(
            "PolygonSymbolizer/Fill/VendorOption[gradient]: unknown kind `{other}` (expected linear|radial)"
        ))),
    }
}

fn parse_pair_f32(raw: &str, key: &str) -> Result<[f32; 2], SldError> {
    let mut parts = raw.split(',').map(str::trim);
    let x = parts
        .next()
        .ok_or_else(|| SldError::Malformed(format!("VendorOption[gradient] `{key}` empty")))?;
    let y = parts
        .next()
        .ok_or_else(|| SldError::Malformed(format!("VendorOption[gradient] `{key}` requires `x,y`")))?;
    if parts.next().is_some() {
        return Err(SldError::Malformed(format!(
            "VendorOption[gradient] `{key}` has too many components in `{raw}`"
        )));
    }
    let x: f32 = x
        .parse()
        .map_err(|_| SldError::Malformed(format!("VendorOption[gradient] `{key}` non-numeric x `{x}`")))?;
    let y: f32 = y
        .parse()
        .map_err(|_| SldError::Malformed(format!("VendorOption[gradient] `{key}` non-numeric y `{y}`")))?;
    Ok([x, y])
}

fn parse_stops(raw: &str) -> Result<Vec<GradientStop>, SldError> {
    let mut out = Vec::new();
    for stop in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((off, hex)) = stop.split_once(':') else {
            return Err(SldError::Malformed(format!(
                "VendorOption[gradient] stop `{stop}` expected `offset:#rrggbb[aa]`"
            )));
        };
        let offset: f32 = off
            .trim()
            .parse()
            .map_err(|_| SldError::Malformed(format!("VendorOption[gradient] stop offset `{off}` non-numeric")))?;
        let colour = parse_colour(hex.trim())?;
        out.push(GradientStop { offset, colour });
    }
    Ok(out)
}

fn extract_fill_paint(
    fill: &ast::Fill,
    warnings: &mut Vec<SldWarning>,
) -> Result<(Option<Colour>, Option<f32>), SldError> {
    let mut colour: Option<Colour> = None;
    let mut opacity: Option<f32> = None;
    for p in &fill.parameters {
        let lit = match parameter_value(p).as_literal_str() {
            Some(s) => s.trim().to_owned(),
            None => {
                warnings.push(SldWarning {
                    kind: "fill-param-non-literal",
                    message: format!("Fill/CssParameter[@name=\"{}\"] non-literal body dropped", p.name),
                    element_path: "Fill/CssParameter".into(),
                });
                continue;
            }
        };
        match p.name.as_str() {
            "fill" => colour = Some(parse_colour(&lit)?),
            "fill-opacity" => {
                opacity = Some(lit.parse::<f32>().map_err(|_| {
                    SldError::Malformed(format!("Fill/CssParameter[@name=\"fill-opacity\"] `{lit}` not numeric"))
                })?);
            }
            other => warnings.push(SldWarning {
                kind: "fill-param-unknown",
                message: format!("Fill/CssParameter[@name=\"{other}\"] not recognised; dropped"),
                element_path: "Fill/CssParameter".into(),
            }),
        }
    }
    Ok((colour, opacity))
}

fn apply_graphic_fill(
    gf: &ast::GraphicFill,
    style: &mut Style,
    css_opacity: Option<f32>,
    warnings: &mut Vec<SldWarning>,
) -> Result<(), SldError> {
    let Some(graphic) = gf.graphic.as_ref() else {
        return Err(SldError::Malformed(
            "PolygonSymbolizer/Fill/GraphicFill without a Graphic child".into(),
        ));
    };
    match lower_graphic(graphic, warnings)? {
        MarkerSpec::Hatch(hatch) => apply_hatch(hatch, style, css_opacity),
        MarkerSpec::Image(image) => apply_image(image, style, css_opacity),
        MarkerSpec::Marker(bits) => {
            warnings.push(SldWarning {
                kind: "graphic-fill-degraded",
                message: "PolygonSymbolizer/Fill/GraphicFill generic mark degraded to FillPaint::Solid".into(),
                element_path: "PolygonSymbolizer/Fill/GraphicFill".into(),
            });
            if let Some(c) = bits.fill {
                let folded = bits.opacity.map(|o| apply_opacity(c, o)).unwrap_or(c);
                style.fill = Some(FillSpec::Literal(FillPaint::Solid(folded)));
            }
            // graphic opacity propagates to the style even when the colour
            // is missing, so downstream renderers see the author's intent.
            if let Some(o) = bits.opacity.or(css_opacity) {
                style.opacity = Some(o);
            }
        }
    }
    Ok(())
}

fn apply_hatch(bits: HatchBits, style: &mut Style, css_opacity: Option<f32>) {
    let colour = bits
        .opacity
        .map(|o| apply_opacity(bits.colour, o))
        .unwrap_or(bits.colour);
    style.fill = Some(FillSpec::Literal(FillPaint::Hatch {
        spacing: bits.spacing,
        angle_deg: bits.angle_deg,
        line_width: bits.line_width,
        colour,
    }));
    if let Some(o) = bits.opacity.or(css_opacity) {
        style.opacity = Some(o);
    }
}

fn apply_image(bits: ImageBits, style: &mut Style, css_opacity: Option<f32>) {
    style.fill = Some(FillSpec::Literal(FillPaint::Image { name: bits.name }));
    if let Some(o) = bits.opacity.or(css_opacity) {
        style.opacity = Some(o);
    }
}

#[cfg(test)]
mod tests;
