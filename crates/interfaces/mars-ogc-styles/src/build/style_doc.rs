//! Build the per-style "style document". Today this is simply the JSON
//! serialisation of [`mars_config::StyleEntry`] - the native MARS encoding.
//! Future SLD / Mapbox / 3D Styles encodings will branch on `Accept` / `f=`.

use mars_config::Config;
use serde_json::Value;

/// Return the style document for `style_id`. `None` when the id is absent
/// from `cfg.styles`; allowlist gating is the resolver's job (the edge
/// invokes [`crate::resolve_get_style`] before reaching this builder).
#[must_use]
pub fn build_style_doc_json(cfg: &Config, style_id: &str) -> Option<Value> {
    cfg.styles
        .get(style_id)
        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null))
}
