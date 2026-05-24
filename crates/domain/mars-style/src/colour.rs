//! colour + fill-paint primitives.

mod named;

pub use named::lookup_css_named;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::StyleError;

/// Colour parsed from one of:
/// - `#rrggbb` / `#rrggbbaa`
/// - css3 named colours (case-insensitive, e.g. `red`, `SteelBlue`)
/// - `rgb(r, g, b)` / `rgba(r, g, b, a)` with components 0-255 or 0-100%, a in 0..=1
/// - `hsl(h, s%, l%)` / `hsla(h, s%, l%, a)` with h in degrees, a in 0..=1
///
/// Serialises back to the canonical `#rrggbb` form when alpha is opaque,
/// `#rrggbbaa` otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// hand-coded ser/de emits a hex string; schema mirrors that wire form.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "String"))]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Colour {
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0xff }
    }

    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

impl FromStr for Colour {
    type Err = StyleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if let Some(raw) = trimmed.strip_prefix('#') {
            return parse_hex(s, raw);
        }
        if let Some(rest) = strip_fn_ci(trimmed, "rgba") {
            return parse_rgb_fn(s, rest, true);
        }
        if let Some(rest) = strip_fn_ci(trimmed, "rgb") {
            return parse_rgb_fn(s, rest, false);
        }
        if let Some(rest) = strip_fn_ci(trimmed, "hsla") {
            return parse_hsl_fn(s, rest, true);
        }
        if let Some(rest) = strip_fn_ci(trimmed, "hsl") {
            return parse_hsl_fn(s, rest, false);
        }
        named::lookup_css_named(trimmed).ok_or_else(|| StyleError::InvalidColour(s.to_owned()))
    }
}

fn parse_hex(orig: &str, raw: &str) -> Result<Colour, StyleError> {
    let parse = |i: usize| -> Result<u8, StyleError> {
        let slice = raw
            .get(i..i + 2)
            .ok_or_else(|| StyleError::InvalidColour(orig.to_owned()))?;
        u8::from_str_radix(slice, 16).map_err(|_| StyleError::InvalidColour(orig.to_owned()))
    };
    match raw.len() {
        6 => Ok(Colour::rgba(parse(0)?, parse(2)?, parse(4)?, 0xff)),
        8 => Ok(Colour::rgba(parse(0)?, parse(2)?, parse(4)?, parse(6)?)),
        _ => Err(StyleError::InvalidColour(orig.to_owned())),
    }
}

// case-insensitive `<name>(...)` matcher; returns the inner argument list
// without the surrounding parens, or None if shape doesn't match.
fn strip_fn_ci<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let head = s.get(..name.len())?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let after = s.get(name.len()..)?.trim_start();
    let inner = after.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner)
}

fn parse_rgb_fn(orig: &str, inner: &str, expect_alpha: bool) -> Result<Colour, StyleError> {
    let mut parts = inner.split(',').map(str::trim);
    let r = parse_byte_component(orig, next(orig, &mut parts)?)?;
    let g = parse_byte_component(orig, next(orig, &mut parts)?)?;
    let b = parse_byte_component(orig, next(orig, &mut parts)?)?;
    let a = if expect_alpha {
        parse_alpha(orig, next(orig, &mut parts)?)?
    } else {
        0xff
    };
    if parts.next().is_some() {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    Ok(Colour::rgba(r, g, b, a))
}

fn parse_hsl_fn(orig: &str, inner: &str, expect_alpha: bool) -> Result<Colour, StyleError> {
    let mut parts = inner.split(',').map(str::trim);
    let h = parse_hue(orig, next(orig, &mut parts)?)?;
    let s = parse_percent_unit(orig, next(orig, &mut parts)?)?;
    let l = parse_percent_unit(orig, next(orig, &mut parts)?)?;
    let a = if expect_alpha {
        parse_alpha(orig, next(orig, &mut parts)?)?
    } else {
        0xff
    };
    if parts.next().is_some() {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    let (r, g, b) = hsl_to_rgb(h, s, l);
    Ok(Colour::rgba(r, g, b, a))
}

fn next<'a, I: Iterator<Item = &'a str>>(orig: &str, it: &mut I) -> Result<&'a str, StyleError> {
    it.next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| StyleError::InvalidColour(orig.to_owned()))
}

// rgb component: integer 0..=255 OR percent 0..=100% mapped to 0..=255.
fn parse_byte_component(orig: &str, raw: &str) -> Result<u8, StyleError> {
    if let Some(p) = raw.strip_suffix('%') {
        let pct: f32 = p
            .trim()
            .parse()
            .map_err(|_| StyleError::InvalidColour(orig.to_owned()))?;
        if !(0.0..=100.0).contains(&pct) {
            return Err(StyleError::InvalidColour(orig.to_owned()));
        }
        return Ok((pct * 2.55).round().clamp(0.0, 255.0) as u8);
    }
    let n: i32 = raw.parse().map_err(|_| StyleError::InvalidColour(orig.to_owned()))?;
    if !(0..=255).contains(&n) {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    Ok(n as u8)
}

// alpha: float 0..=1 -> 0..=255.
fn parse_alpha(orig: &str, raw: &str) -> Result<u8, StyleError> {
    let a: f32 = raw.parse().map_err(|_| StyleError::InvalidColour(orig.to_owned()))?;
    if !(0.0..=1.0).contains(&a) {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    Ok((a * 255.0).round().clamp(0.0, 255.0) as u8)
}

// hue: degrees, any real; normalised into [0, 360).
fn parse_hue(orig: &str, raw: &str) -> Result<f32, StyleError> {
    let raw = raw.strip_suffix("deg").map_or(raw, str::trim_end);
    let h: f32 = raw.parse().map_err(|_| StyleError::InvalidColour(orig.to_owned()))?;
    if !h.is_finite() {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    let h = h.rem_euclid(360.0);
    Ok(h)
}

// s/l percentage: trailing `%` required; result in 0..=1.
fn parse_percent_unit(orig: &str, raw: &str) -> Result<f32, StyleError> {
    let p = raw
        .strip_suffix('%')
        .ok_or_else(|| StyleError::InvalidColour(orig.to_owned()))?;
    let pct: f32 = p
        .trim()
        .parse()
        .map_err(|_| StyleError::InvalidColour(orig.to_owned()))?;
    if !(0.0..=100.0).contains(&pct) {
        return Err(StyleError::InvalidColour(orig.to_owned()));
    }
    Ok(pct / 100.0)
}

// css hsl -> rgb (https://www.w3.org/TR/css-color-3/#hsl-color).
fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let h = h_deg / 360.0;
    let m2 = if l <= 0.5 { l * (s + 1.0) } else { l + s - l * s };
    let m1 = l * 2.0 - m2;
    let r = hue_to_channel(m1, m2, h + 1.0 / 3.0);
    let g = hue_to_channel(m1, m2, h);
    let b = hue_to_channel(m1, m2, h - 1.0 / 3.0);
    (channel_to_u8(r), channel_to_u8(g), channel_to_u8(b))
}

fn hue_to_channel(m1: f32, m2: f32, mut h: f32) -> f32 {
    if h < 0.0 {
        h += 1.0;
    }
    if h > 1.0 {
        h -= 1.0;
    }
    if h * 6.0 < 1.0 {
        return m1 + (m2 - m1) * 6.0 * h;
    }
    if h * 2.0 < 1.0 {
        return m2;
    }
    if h * 3.0 < 2.0 {
        return m1 + (m2 - m1) * (2.0 / 3.0 - h) * 6.0;
    }
    m1
}

fn channel_to_u8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.a == 0xff {
            write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            write!(f, "#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }
}

impl Serialize for Colour {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Colour {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Self::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

/// One colour stop on a gradient. `offset` is in `[0.0, 1.0]`; the renderer
/// clamps and sorts stops at lower-time so out-of-range or unordered authored
/// values still produce a stable shader.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GradientStop {
    pub offset: f32,
    pub colour: Colour,
}

/// Polygon fill paint. `Solid` is a bare hex string on the wire; `Hatch`,
/// `Image`, and the gradient variants are tagged maps. Dispatch is
/// exhaustive on purpose so a new variant breaks the build at every match
/// site (see `docs/EXTENDING.md` principle 2).
///
/// Procedural variants (`Solid`, `Hatch`, `LinearGradient`, `RadialGradient`)
/// reach the renderer through `DrawOp::Path` and the `fill/` dispatcher.
/// Non-procedural variants (`Image`, future `Svg`) reach the renderer through
/// `DrawOp::Pattern` and the `pattern/` dispatcher; the runtime is responsible
/// for picking the right DrawOp variant per fill paint.
///
/// Gradient endpoint coordinates are normalised to the path's axis-aligned
/// bounding box: `(0,0)` = top-left, `(1,1)` = bottom-right. Radial gradients
/// scale `radius` by the bbox's longer extent. This matches SVG's
/// `gradientUnits="objectBoundingBox"` so authored configs are independent of
/// the polygon's pixel size.
#[derive(Debug, Clone, PartialEq)]
// hand-coded ser/de accepts a hex string or a tagged map; the schema stub
// captures the tagged-map shape and falls back to string for `Solid`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "FillPaintSchema"))]
pub enum FillPaint {
    Solid(Colour),
    Hatch {
        spacing: f32,
        angle_deg: f32,
        line_width: f32,
        colour: Colour,
    },
    /// Tiled non-procedural image pattern. `name` keys into a renderer-
    /// side image registry (analog of the `Fonts` registry passed to the
    /// rasteriser); opacity flows from `Style::opacity`. Sizing /
    /// rotation knobs are deferred until a concrete need surfaces.
    Image {
        name: String,
    },
    /// Linear gradient. `start` and `end` are bbox-relative `[x, y]` in
    /// `[0.0, 1.0]`. At least two stops are required for a visible gradient;
    /// fewer collapse to a solid colour at the rasteriser.
    LinearGradient {
        stops: Vec<GradientStop>,
        start: [f32; 2],
        end: [f32; 2],
    },
    /// Radial gradient. `center` is bbox-relative `[x, y]` in `[0.0, 1.0]`;
    /// `radius` is bbox-relative (multiplied by the longer of width/height at
    /// render time). At least two stops are required for a visible gradient.
    RadialGradient {
        stops: Vec<GradientStop>,
        center: [f32; 2],
        radius: f32,
    },
}

impl Serialize for FillPaint {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        match self {
            // bare hex string preserves wire-format symmetry with the legacy
            // `fill: Option<Colour>` form. existing configs and goldens stay
            // diff-clean.
            Self::Solid(c) => c.serialize(s),
            Self::Hatch {
                spacing,
                angle_deg,
                line_width,
                colour,
            } => {
                let mut st = s.serialize_struct("Hatch", 5)?;
                st.serialize_field("kind", "hatch")?;
                st.serialize_field("spacing", spacing)?;
                st.serialize_field("angle_deg", angle_deg)?;
                st.serialize_field("line_width", line_width)?;
                st.serialize_field("colour", colour)?;
                st.end()
            }
            Self::Image { name } => {
                let mut st = s.serialize_struct("Image", 2)?;
                st.serialize_field("kind", "image")?;
                st.serialize_field("name", name)?;
                st.end()
            }
            Self::LinearGradient { stops, start, end } => {
                let mut st = s.serialize_struct("LinearGradient", 4)?;
                st.serialize_field("kind", "linear_gradient")?;
                st.serialize_field("stops", stops)?;
                st.serialize_field("start", start)?;
                st.serialize_field("end", end)?;
                st.end()
            }
            Self::RadialGradient { stops, center, radius } => {
                let mut st = s.serialize_struct("RadialGradient", 4)?;
                st.serialize_field("kind", "radial_gradient")?;
                st.serialize_field("stops", stops)?;
                st.serialize_field("center", center)?;
                st.serialize_field("radius", radius)?;
                st.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for FillPaint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // accept either a hex string (Solid, legacy form preserved for
        // wire-format symmetry) or a tagged map (Hatch et al.).
        d.deserialize_any(FillPaintVisitor)
    }
}

struct FillPaintVisitor;

impl<'de> serde::de::Visitor<'de> for FillPaintVisitor {
    type Value = FillPaint;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a hex colour string (#rrggbb / #rrggbbaa) or a tagged map \
             (kind: solid|hatch|image|linear_gradient|radial_gradient)",
        )
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
        Colour::from_str(v).map(FillPaint::Solid).map_err(E::custom)
    }

    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
        self.visit_str(&v)
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        // tagged shim: serde derives Deserialize over the field-set, we map
        // its variants onto FillPaint inline so no module-level helper type
        // leaks.
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Tagged {
            Solid {
                colour: Colour,
            },
            Hatch {
                spacing: f32,
                angle_deg: f32,
                line_width: f32,
                colour: Colour,
            },
            Image {
                name: String,
            },
            LinearGradient {
                stops: Vec<GradientStop>,
                start: [f32; 2],
                end: [f32; 2],
            },
            RadialGradient {
                stops: Vec<GradientStop>,
                center: [f32; 2],
                radius: f32,
            },
        }
        let tagged = Tagged::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
        Ok(match tagged {
            Tagged::Solid { colour } => FillPaint::Solid(colour),
            Tagged::Hatch {
                spacing,
                angle_deg,
                line_width,
                colour,
            } => FillPaint::Hatch {
                spacing,
                angle_deg,
                line_width,
                colour,
            },
            Tagged::Image { name } => FillPaint::Image { name },
            Tagged::LinearGradient { stops, start, end } => FillPaint::LinearGradient { stops, start, end },
            Tagged::RadialGradient { stops, center, radius } => FillPaint::RadialGradient { stops, center, radius },
        })
    }
}

// stub mirroring the runtime visitor's accepted shapes (hex string or tagged
// map). only compiled when emitting json-schema so it carries no runtime cost.
#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[schemars(untagged)]
#[allow(dead_code)]
enum FillPaintSchema {
    Hex(String),
    Tagged(FillPaintSchemaTagged),
}

#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[schemars(tag = "kind", rename_all = "snake_case")]
#[allow(dead_code)]
enum FillPaintSchemaTagged {
    Solid {
        colour: Colour,
    },
    Hatch {
        spacing: f32,
        angle_deg: f32,
        line_width: f32,
        colour: Colour,
    },
    Image {
        name: String,
    },
    LinearGradient {
        stops: Vec<GradientStop>,
        start: [f32; 2],
        end: [f32; 2],
    },
    RadialGradient {
        stops: Vec<GradientStop>,
        center: [f32; 2],
        radius: f32,
    },
}

#[cfg(test)]
mod tests;
