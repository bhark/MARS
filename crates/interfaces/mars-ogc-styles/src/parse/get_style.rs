//! Extract a [`ParsedGetStyle`] from the `{styleId}` path. The optional
//! `f=` query parameter picks an encoding; today only the native MARS style
//! encoding is supported (SLD / Mapbox are deferred).

use crate::OgcStylesError;
use crate::prepare::ParsedGetStyle;

/// Native MARS style-document MIME. Distinct from `application/json` so
/// clients can negotiate this representation explicitly via `Accept` or `f=`.
pub const NATIVE_STYLE_MIME: &str = "application/vnd.mars.style+json";

/// Parse a GetStyle resource-path request. `f` is optional; when absent the
/// edge serves the native encoding. Unknown encodings yield `InvalidParam`.
pub fn parse_get_style_path(style_id: &str, f: Option<&str>) -> Result<ParsedGetStyle, OgcStylesError> {
    if style_id.is_empty() {
        return Err(OgcStylesError::MissingParam("styleId"));
    }
    let encoding = match f {
        None | Some("") => None,
        Some(raw) => Some(parse_encoding(raw)?),
    };
    Ok(ParsedGetStyle {
        style_id: style_id.to_owned(),
        encoding,
    })
}

/// Parse the `f=` query value. Accepts either an extension-style token
/// (`mars`, `json`) or the full MIME. Anything else is rejected.
fn parse_encoding(raw: &str) -> Result<String, OgcStylesError> {
    match raw {
        NATIVE_STYLE_MIME | "mars" | "json" | "application/json" => Ok(NATIVE_STYLE_MIME.to_owned()),
        other => Err(OgcStylesError::InvalidParam {
            name: "f",
            reason: format!("unsupported encoding `{other}`"),
        }),
    }
}
