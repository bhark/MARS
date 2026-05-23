//! Shared WFS KVP helpers: service / version negotiation, output format
//! resolution.

use mars_ows_common::Kvp;

use crate::{OutputFormat, WfsConfig, WfsError, WfsVersion};

/// Enforce `service=WFS`. Missing tolerates (some clients omit it on bare
/// requests) so the GetCapabilities fall-through still works; present-but-
/// wrong is a typed error.
pub(super) fn expect_service(kvp: &Kvp) -> Result<(), WfsError> {
    if let Some(s) = kvp.get("service")
        && !s.is_empty()
        && !s.eq_ignore_ascii_case("WFS")
    {
        return Err(WfsError::InvalidParam {
            name: "service",
            reason: format!("expected WFS, got {s}"),
        });
    }
    Ok(())
}

/// Strict version negotiation. Empty / missing resolves to the default
/// (2.0.0); anything outside the supported set is a typed error.
pub(super) fn negotiate_version(kvp: &Kvp) -> Result<WfsVersion, WfsError> {
    let raw = kvp.get("version").map(String::as_str).filter(|s| !s.is_empty());
    let Some(raw) = raw else {
        return Ok(WfsVersion::default());
    };
    match raw {
        "2.0.0" => Ok(WfsVersion::V200),
        other => Err(WfsError::UnsupportedVersion {
            requested: other.to_owned(),
        }),
    }
}

/// Resolve `outputFormat=` against `cfg.formats`. Empty / missing falls back
/// to `cfg.default_format` (when set and advertised) or the first entry in
/// `cfg.formats` for the matching protocol shape; unsupported values reject.
pub(super) fn resolve_output_format(kvp: &Kvp, cfg: &WfsConfig) -> Result<OutputFormat, WfsError> {
    let raw = kvp.get("outputformat").or_else(|| kvp.get("f"));
    if let Some(raw) = raw
        && !raw.is_empty()
    {
        if !format_in_set(raw, &cfg.formats) {
            return Err(WfsError::UnsupportedFormat { format: raw.clone() });
        }
        return OutputFormat::from_wire(raw).ok_or_else(|| WfsError::UnsupportedFormat { format: raw.clone() });
    }
    // missing: try default_format, else first matching format in config
    if let Some(def) = cfg.default_format.as_deref()
        && let Some(f) = OutputFormat::from_wire(def)
    {
        return Ok(f);
    }
    cfg.formats
        .iter()
        .find_map(|s| OutputFormat::from_wire(s))
        .ok_or(WfsError::MissingParam("outputFormat"))
}

/// Case-insensitive membership in the configured advertised-format list.
/// Tolerates whitespace differences inside the gml MIME parameter.
fn format_in_set(s: &str, formats: &[String]) -> bool {
    let want = s.trim().to_ascii_lowercase().replace(' ', "");
    formats
        .iter()
        .any(|f| f.trim().to_ascii_lowercase().replace(' ', "") == want)
}
