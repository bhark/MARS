//! Protocol-agnostic viewport primitive parsers shared by WMS GetMap and
//! the OGC API - Maps GetMap glue. Each primitive validates a single raw
//! KVP value and surfaces typed [`OwsParseError`]s on failure. Higher-level
//! glue (default CRS, axis order, allowlist) stays in the calling crate -
//! these helpers carry no protocol-specific semantics.

use mars_style::Colour;

use crate::parse::OwsParseError;

/// Parse a 4-tuple bbox `"a,b,c,d"` into raw f64s in the order given.
/// **No axis swap** - the caller owns axis convention (WMS 1.3.0 swaps for
/// geographic CRSes; OGC API - Maps uses CRS84 east/north). Validates the
/// component count, non-empty tokens, finiteness, and parseability; bound
/// + axis logic live in the caller.
pub fn parse_bbox_4tuple<E: OwsParseError>(raw: &str, name: &'static str) -> Result<[f64; 4], E> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(E::invalid(name, "expected 4 comma-separated floats".into()));
    }
    let mut out = [0.0_f64; 4];
    for (i, p) in parts.iter().enumerate() {
        let v: f64 = p
            .trim()
            .parse()
            .map_err(|e: std::num::ParseFloatError| E::invalid(name, e.to_string()))?;
        if !v.is_finite() {
            return Err(E::invalid(name, "coordinates must be finite".into()));
        }
        out[i] = v;
    }
    Ok(out)
}

/// Parse a single image dimension (`WIDTH` or `HEIGHT`). Rejects zero with a
/// descriptive reason; non-numeric input surfaces the underlying parse
/// error. Upper-bound enforcement is the caller's job.
pub fn parse_dimension<E: OwsParseError>(raw: &str, name: &'static str) -> Result<u32, E> {
    let n: u32 = raw
        .parse()
        .map_err(|e: std::num::ParseIntError| E::invalid(name, e.to_string()))?;
    if n == 0 {
        return Err(E::invalid(name, "must be > 0".into()));
    }
    Ok(n)
}

/// Parse a `BGCOLOR` hex string into a [`Colour`]. Accepts `0xRRGGBB` /
/// `0xrrggbb` (case-insensitive on both prefix and digits), no alpha - same
/// strict spec form WMS 1.3.0 advertises. Plain `RRGGBB` without prefix is
/// rejected to keep symmetry with the existing WMS behaviour.
pub fn parse_bgcolor_hex<E: OwsParseError>(raw: &str, name: &'static str) -> Result<Colour, E> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .ok_or_else(|| E::invalid(name, format!("expected `0xRRGGBB`, got `{trimmed}`")))?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(E::invalid(name, format!("expected 6 hex digits, got `{trimmed}`")));
    }
    let component = |i: usize| {
        u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e: std::num::ParseIntError| E::invalid(name, e.to_string()))
    };
    Ok(Colour::rgb(component(0)?, component(2)?, component(4)?))
}

/// Parse a `TRANSPARENT`-style boolean per WMS convention: case-insensitive
/// `true`/`false`/`1`/`0`. Anything else is rejected.
pub fn parse_transparent_bool<E: OwsParseError>(raw: &str, name: &'static str) -> Result<bool, E> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        Ok(true)
    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        Ok(false)
    } else {
        Err(E::invalid(
            name,
            format!("expected TRUE, FALSE, 1 or 0, got `{trimmed}`"),
        ))
    }
}

#[cfg(test)]
mod tests;
