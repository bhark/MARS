//! SLD colour-literal parser.
//!
//! Accepts canonical hex (`#rrggbb`, `#rrggbbaa`), CSS shorthand (`#rgb`,
//! `#rgba`), and the 147 SVG 1.1 named colours plus `transparent`. Named
//! lookup is case-insensitive.

use std::str::FromStr;

use mars_style::{Colour, lookup_css_named};

use crate::error::SldError;

/// Parse an SLD colour literal into a [`Colour`]. Returns
/// [`SldError::InvalidColour`] carrying the original (untrimmed) input on miss.
pub(crate) fn parse_colour(raw: &str) -> Result<Colour, SldError> {
    let trimmed = raw.trim();
    if let Some(c) = parse_hex(trimmed) {
        return Ok(c);
    }
    if let Some(c) = named_colour(trimmed) {
        return Ok(c);
    }
    Err(SldError::InvalidColour(raw.to_owned()))
}

/// Multiply `c.a` by `opacity`, clamping to `[0.0, 1.0]`. NaN passes the
/// input through unchanged. r/g/b are preserved.
pub(crate) fn apply_opacity(c: Colour, opacity: f32) -> Colour {
    if opacity.is_nan() {
        return c;
    }
    let k = opacity.clamp(0.0, 1.0);
    let a = (f32::from(c.a) * k).round() as u8;
    Colour::rgba(c.r, c.g, c.b, a)
}

fn parse_hex(s: &str) -> Option<Colour> {
    let body = s.strip_prefix('#')?;
    match body.len() {
        // delegate canonical forms to the domain parser
        6 | 8 => Colour::from_str(s).ok(),
        3 | 4 => {
            let mut expanded = String::with_capacity(1 + body.len() * 2);
            expanded.push('#');
            for ch in body.chars() {
                if !ch.is_ascii_hexdigit() {
                    return None;
                }
                expanded.push(ch);
                expanded.push(ch);
            }
            Colour::from_str(&expanded).ok()
        }
        _ => None,
    }
}

fn named_colour(s: &str) -> Option<Colour> {
    // `transparent` is called out by the sld spec as a colour keyword
    // distinct from svg-named colours; short-circuit so the domain table
    // can't drift away from sld semantics.
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Colour::rgba(0, 0, 0, 0));
    }
    lookup_css_named(s)
}

#[cfg(test)]
mod tests;
