//! GetStyle resolver. Looks up a style id in `Config.styles`, checks the
//! `OgcStylesConfig` allowlist, computes the reverse-index of layers
//! referencing the style via `ClassStyle::Ref { name }`.

use mars_config::{ClassStyle, Config, StyleEntry};
use mars_types::LayerId;

use super::ParsedGetStyle;
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::{OgcStylesConfig, OgcStylesError};

/// Fully-validated GetStyle request, ready for the builder.
#[derive(Debug, Clone)]
pub struct ResolvedGetStyle {
    pub style_id: String,
    pub entry: StyleEntry,
    /// Negotiated encoding; today always [`NATIVE_STYLE_MIME`].
    pub encoding: String,
    /// Layers (by id) that reference this style through `ClassStyle::Ref`.
    /// Order matches `Config.layers` so output is deterministic.
    pub used_by: Vec<LayerId>,
}

/// Resolve a parsed request against the runtime config. Maps every
/// failure (denied, unknown style, denied encoding) to an [`OgcStylesError`]
/// variant the edge can translate to RFC 7807.
pub fn resolve_get_style(
    p: ParsedGetStyle,
    cfg: &Config,
    ogc_cfg: &OgcStylesConfig,
) -> Result<ResolvedGetStyle, OgcStylesError> {
    if p.style_id.is_empty() {
        return Err(OgcStylesError::MissingParam("styleId"));
    }
    if !ogc_cfg.is_exposed(&p.style_id) {
        return Err(OgcStylesError::StyleNotFound(p.style_id));
    }
    let entry = cfg
        .styles
        .get(&p.style_id)
        .cloned()
        .ok_or_else(|| OgcStylesError::StyleNotFound(p.style_id.clone()))?;

    let encoding = match p.encoding.as_deref() {
        None => NATIVE_STYLE_MIME.to_owned(),
        Some(e) if e == NATIVE_STYLE_MIME => NATIVE_STYLE_MIME.to_owned(),
        Some(other) => return Err(OgcStylesError::UnsupportedMediaType(other.to_owned())),
    };

    let used_by = layers_using_style(cfg, &p.style_id);

    Ok(ResolvedGetStyle {
        style_id: p.style_id,
        entry,
        encoding,
        used_by,
    })
}

/// Reverse-index over `cfg.layers[].classes[].style` for `ClassStyle::Ref`
/// entries that name `style_id`. Stable order; duplicates de-duplicated
/// (a layer with multiple classes pointing at the same style appears once).
pub fn layers_using_style(cfg: &Config, style_id: &str) -> Vec<LayerId> {
    let mut out: Vec<LayerId> = Vec::new();
    for layer in &cfg.layers {
        let referenced = layer.classes.iter().any(|c| match &c.style {
            ClassStyle::Ref { name } => name == style_id,
            _ => false,
        });
        if referenced && !out.contains(&layer.name) {
            out.push(layer.name.clone());
        }
    }
    out
}
