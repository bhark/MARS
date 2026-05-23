//! Maps SLD `Mark` and `ExternalGraphic` references onto mars-style marker
//! and fill primitives.
//!
//! Three output shapes share one entry point:
//! - [`MarkerSpec::Marker`] - a point-marker symbol (`PointSymbolizer` path).
//! - [`MarkerSpec::Hatch`]  - parallel-line `shape://` WellKnownNames
//!   (`PolygonSymbolizer` / `GraphicFill` parallel-hatch path).
//! - [`MarkerSpec::Image`]  - external bitmap reservation
//!   (`PolygonSymbolizer` / `GraphicFill` image-fill path).
//!
//! `Graphic/Size`, `Graphic/Rotation`, and `Graphic/Opacity` route through
//! the `[col]` ↔ static-numeric normalisation here. The AST captures those
//! slots as raw text, so embedded `<ogc:PropertyName>` children are not
//! visible to this layer; if SE 1.1 expression-typed Size/Rotation arrive in
//! real-world fixtures the AST and this normaliser need to be lifted onto
//! [`crate::svg_param`] in lockstep.

use mars_style::{Colour, MarkerShape, MarkerSymbol, NumericField, ScaledSize};

use crate::ast;
use crate::colour::parse_colour;
use crate::error::{SldError, SldWarning};
use crate::svg_param::parameter_value;

/// Lowered `<Graphic>` ready for a `PointSymbolizer` or a polygon
/// `GraphicFill`. Carries one of three concrete shapes depending on the
/// underlying `Mark/WellKnownName` or `ExternalGraphic/OnlineResource`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MarkerSpec {
    Marker(MarkerBits),
    Hatch(HatchBits),
    Image(ImageBits),
}

/// Point-marker payload: symbol plus the Mark's authored fill/stroke and the
/// Graphic-level opacity. Point lowering plumbs `fill`/`stroke`/`stroke_width`
/// onto the enclosing `Style`; polygon lowering treats this variant as
/// "generic mark in a GraphicFill" and degrades to `FillPaint::Solid` using
/// `fill`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MarkerBits {
    pub symbol: MarkerSymbol,
    pub fill: Option<Colour>,
    pub stroke: Option<Colour>,
    pub stroke_width: Option<f32>,
    pub opacity: Option<f32>,
}

/// Parallel-line hatch payload. Polygon lowering folds this into
/// `FillPaint::Hatch`; opacity composes with the enclosing `Style.opacity`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchBits {
    pub angle_deg: f32,
    pub spacing: f32,
    pub line_width: f32,
    pub colour: Colour,
    pub opacity: Option<f32>,
}

/// External-image payload. `name` is the registered image key; the bitmap
/// itself is resolved out-of-band by the runtime image registry. `size` and
/// `angle` carry the SLD `Graphic/Size` and `Graphic/Rotation` so the point-
/// lowering path can lift this into a `MarkerShape::Image` symbol; polygon
/// `GraphicFill` lowering ignores them (the fill tiles at the bitmap's
/// native resolution).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImageBits {
    pub name: String,
    pub opacity: Option<f32>,
    pub size: ScaledSize,
    pub angle: Option<NumericField>,
}

/// Lower an `<sld:Graphic>` body. Walks the first `GraphicSource` (Mark or
/// ExternalGraphic) and produces a [`MarkerSpec`] that downstream
/// symbolizer-lowering modules consume. Recoverable degradations append to
/// `warnings`; fatal cases (malformed mark, unknown WellKnownName with no
/// fallback) return [`SldError`].
#[allow(clippy::ptr_arg)]
pub(crate) fn lower_graphic(g: &ast::Graphic, warnings: &mut Vec<SldWarning>) -> Result<MarkerSpec, SldError> {
    let opacity = parse_opacity(g.opacity.as_deref())?;
    let size = parse_size(g.size.as_deref())?;
    let angle = parse_rotation(g.rotation.as_deref())?;

    let Some(source) = g.sources.first() else {
        return Err(SldError::Malformed(
            "Graphic without a Mark or ExternalGraphic child".into(),
        ));
    };

    match source {
        ast::GraphicSource::Mark(mark) => lower_mark(mark, size, angle, opacity),
        ast::GraphicSource::ExternalGraphic(eg) => lower_external_graphic(eg, size, angle, opacity, warnings),
    }
}

fn lower_mark(
    mark: &ast::Mark,
    size: ScaledSize,
    angle: Option<NumericField>,
    opacity: Option<f32>,
) -> Result<MarkerSpec, SldError> {
    let raw = mark.well_known_name.as_deref().unwrap_or("square");
    let name = raw.trim();

    // shape:// names are parallel-line hatches; downstream polygon lowering
    // composes the FillPaint::Hatch knobs from this hint plus the Mark's
    // own Fill / Stroke parameters.
    if let Some(angle_deg) = hatch_angle(name) {
        let stroke = extract_stroke(mark.stroke.as_ref())?;
        let fill_colour = extract_fill(mark.fill.as_ref())?;
        let colour = stroke.colour.or(fill_colour).unwrap_or(Colour::rgb(0, 0, 0));
        return Ok(MarkerSpec::Hatch(HatchBits {
            angle_deg,
            spacing: size.base_px.max(0.0).max(1.0),
            line_width: stroke.width.unwrap_or(1.0),
            colour,
            opacity,
        }));
    }

    let shape = well_known_shape(name).ok_or_else(|| SldError::Unsupported {
        what: format!("Mark/WellKnownName/{name}"),
    })?;

    let fill_colour = extract_fill(mark.fill.as_ref())?;
    let stroke = extract_stroke(mark.stroke.as_ref())?;

    Ok(MarkerSpec::Marker(MarkerBits {
        symbol: MarkerSymbol { shape, size, angle },
        fill: fill_colour,
        stroke: stroke.colour,
        stroke_width: stroke.width,
        opacity,
    }))
}

#[allow(clippy::ptr_arg)]
fn lower_external_graphic(
    eg: &ast::ExternalGraphic,
    size: ScaledSize,
    angle: Option<NumericField>,
    opacity: Option<f32>,
    warnings: &mut Vec<SldWarning>,
) -> Result<MarkerSpec, SldError> {
    let href = eg
        .online_resource
        .as_ref()
        .and_then(|r| r.href.as_deref())
        .ok_or_else(|| SldError::Malformed("ExternalGraphic without OnlineResource/@href".into()))?;

    if let Some((font_family, ch)) = parse_font_glyph_uri(href) {
        warnings.push(SldWarning {
            kind: "external-graphic-glyph",
            message: format!("ExternalGraphic href `{href}` -> Glyph"),
            element_path: "ExternalGraphic/OnlineResource".into(),
        });
        let shape = MarkerShape::Glyph { font_family, ch };
        return Ok(MarkerSpec::Marker(MarkerBits {
            symbol: MarkerSymbol { shape, size, angle },
            fill: None,
            stroke: None,
            stroke_width: None,
            opacity,
        }));
    }

    let name = image_name_for_href(href);
    warnings.push(SldWarning {
        kind: "external-graphic-image",
        message: format!("ExternalGraphic href `{href}` reserved as image `{name}`"),
        element_path: "ExternalGraphic/OnlineResource".into(),
    });
    Ok(MarkerSpec::Image(ImageBits {
        name,
        opacity,
        size,
        angle,
    }))
}

/// Lift an [`ImageBits`] (a polygon GraphicFill payload) into a point-marker
/// [`MarkerBits`] carrying `MarkerShape::Image`. Point lowering uses this to
/// render an ExternalGraphic on a PointSymbolizer as an actual bitmap stamp
/// instead of degrading to an empty marker.
#[must_use]
pub(crate) fn image_bits_as_marker(bits: ImageBits) -> MarkerBits {
    MarkerBits {
        symbol: MarkerSymbol {
            shape: MarkerShape::Image { name: bits.name },
            size: bits.size,
            angle: bits.angle,
        },
        fill: None,
        stroke: None,
        stroke_width: None,
        opacity: bits.opacity,
    }
}

// `shape://` parallel-line WellKnownNames. `plus` and `times` are
// degenerate (need two orthogonal hatches); we pick a representative
// orientation and rely on the caller's `graphic-fill-degraded` policy if
// stricter fidelity is required later.
fn hatch_angle(name: &str) -> Option<f32> {
    Some(match name {
        "shape://horline" => 0.0,
        "shape://vertline" => 90.0,
        "shape://slash" => -45.0,
        "shape://backslash" => 45.0,
        "shape://times" => 45.0,
        "shape://plus" => 0.0,
        _ => return None,
    })
}

fn well_known_shape(name: &str) -> Option<MarkerShape> {
    Some(match name {
        "circle" => MarkerShape::Circle,
        "square" => MarkerShape::Square,
        "triangle" => MarkerShape::Triangle,
        "cross" => MarkerShape::Cross,
        "x" => MarkerShape::X,
        "star" => MarkerShape::VectorShape {
            points: star_points(),
            anchor: (0.5, 0.5),
            filled: true,
        },
        "arrow" => MarkerShape::VectorShape {
            points: arrow_points(),
            anchor: (0.5, 0.5),
            filled: true,
        },
        "arrowhead" => MarkerShape::VectorShape {
            points: arrowhead_points(),
            anchor: (0.5, 0.5),
            filled: false,
        },
        _ => return None,
    })
}

// five-pointed star inscribed in the unit square; outer radius 0.5, inner
// radius 0.5 * (3 - sqrt(5)) / 2 ≈ 0.191. vertices wound CCW from the top.
fn star_points() -> Vec<(f32, f32)> {
    const OUTER: f32 = 0.5;
    const INNER: f32 = 0.191;
    let cx = 0.5;
    let cy = 0.5;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let r = if i % 2 == 0 { OUTER } else { INNER };
        let theta = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
        pts.push((cx + r * theta.cos(), cy + r * theta.sin()));
    }
    pts
}

// right-pointing filled arrow within the unit square.
fn arrow_points() -> Vec<(f32, f32)> {
    vec![
        (0.0, 0.35),
        (0.6, 0.35),
        (0.6, 0.10),
        (1.0, 0.50),
        (0.6, 0.90),
        (0.6, 0.65),
        (0.0, 0.65),
    ]
}

// right-pointing open arrowhead (just the chevron). filled=false renders
// as an open polyline stroke.
fn arrowhead_points() -> Vec<(f32, f32)> {
    vec![(0.0, 0.10), (1.0, 0.50), (0.0, 0.90)]
}

#[derive(Debug, Default)]
struct StrokeBits {
    colour: Option<Colour>,
    width: Option<f32>,
}

fn extract_stroke(s: Option<&ast::Stroke>) -> Result<StrokeBits, SldError> {
    let Some(stroke) = s else {
        return Ok(StrokeBits::default());
    };
    let mut out = StrokeBits::default();
    for p in &stroke.parameters {
        match p.name.as_str() {
            "stroke" => {
                if let Some(lit) = parameter_value(p).as_literal_str() {
                    out.colour = Some(parse_colour(lit)?);
                }
            }
            "stroke-width" => {
                if let Some(lit) = parameter_value(p).as_literal_str()
                    && let Ok(w) = lit.trim().parse::<f32>()
                {
                    out.width = Some(w);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn extract_fill(f: Option<&ast::Fill>) -> Result<Option<Colour>, SldError> {
    let Some(fill) = f else {
        return Ok(None);
    };
    for p in &fill.parameters {
        if p.name == "fill"
            && let Some(lit) = parameter_value(p).as_literal_str()
        {
            return Ok(Some(parse_colour(lit)?));
        }
    }
    Ok(None)
}

fn parse_opacity(s: Option<&str>) -> Result<Option<f32>, SldError> {
    let Some(raw) = s else {
        return Ok(None);
    };
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<f32>()
        .map(Some)
        .map_err(|_| SldError::Malformed(format!("invalid Graphic/Opacity `{raw}`")))
}

fn parse_size(s: Option<&str>) -> Result<ScaledSize, SldError> {
    let Some(raw) = s else {
        return Ok(ScaledSize::from_px(MarkerSymbol::default_size_for(false)));
    };
    let t = raw.trim();
    if t.is_empty() {
        return Ok(ScaledSize::from_px(MarkerSymbol::default_size_for(false)));
    }
    if let Some(ident) = bracketed_ident(t) {
        return Ok(ScaledSize {
            base_px: 0.0,
            min_px: None,
            max_px: None,
            ref_denom: None,
            attribute: Some(ident.to_owned()),
        });
    }
    let v = t
        .parse::<f32>()
        .map_err(|_| SldError::Malformed(format!("invalid Graphic/Size `{raw}`")))?;
    Ok(ScaledSize::from_px(v))
}

fn parse_rotation(s: Option<&str>) -> Result<Option<NumericField>, SldError> {
    let Some(raw) = s else {
        return Ok(None);
    };
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if let Some(ident) = bracketed_ident(t) {
        return Ok(Some(NumericField::Attribute(ident.to_owned())));
    }
    let v = t
        .parse::<f32>()
        .map_err(|_| SldError::Malformed(format!("invalid Graphic/Rotation `{raw}`")))?;
    Ok(Some(NumericField::Static(v)))
}

fn bracketed_ident(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    if !is_ident(inner) {
        return None;
    }
    Some(inner)
}

// matches mars_expr's interpolate ident rules: `[A-Za-z_][A-Za-z0-9_]*`.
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

// recognise `ttf://Family#65`, `ttf://Family#U+0041`, and the `font://`
// equivalent. fragment is the glyph as decimal codepoint or `U+HHHH`.
fn parse_font_glyph_uri(href: &str) -> Option<(String, String)> {
    let body = href.strip_prefix("ttf://").or_else(|| href.strip_prefix("font://"))?;
    let (family, frag) = body.split_once('#')?;
    if family.is_empty() {
        return None;
    }
    let ch = decode_glyph_fragment(frag)?;
    Some((family.to_owned(), ch))
}

fn decode_glyph_fragment(frag: &str) -> Option<String> {
    let codepoint = match frag.strip_prefix("U+").or_else(|| frag.strip_prefix("u+")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => frag.parse::<u32>().ok()?,
    };
    char::from_u32(codepoint).map(|c| c.to_string())
}

// strip scheme + non-alphanumeric noise to derive a stable image-registry
// key. callers (compiler / runtime) resolve the bytes out-of-band.
fn image_name_for_href(href: &str) -> String {
    let raw = href.rsplit('/').next().unwrap_or(href);
    let base = raw.split('?').next().unwrap_or(raw);
    let base = base.split('#').next().unwrap_or(base);
    let base = base.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(base);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() { "external".into() } else { cleaned }
}

#[cfg(test)]
mod tests;
