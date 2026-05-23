//! OGC API - Styles 1.0 protocol crate. Pure: DTOs, JSON builders, request
//! parsing, style-document resolution. Metadata-only - no rendering, no DB.
//! HTTP wiring lives in `mars-http`.

#![forbid(unsafe_code)]

pub mod build;
pub mod dto;
mod error;
pub mod parse;
pub mod prepare;

use std::collections::BTreeSet;

use mars_config::Config;

pub use build::{
    build_conformance_json, build_landing_json, build_style_doc_json, build_style_metadata_json, build_styles_list_json,
};
pub use error::OgcStylesError;
pub use parse::parse_get_style_path;
pub use prepare::{ParsedGetStyle, ResolvedGetStyle, resolve_get_style};

/// Per-request configuration distilled from the service [`Config`]. Built
/// once at startup; the edge passes it by reference per request. Mirrors
/// `OgcTilesConfig::from_config` so OGC API crates stay structurally aligned.
#[derive(Debug, Clone)]
pub struct OgcStylesConfig {
    /// Whether the endpoint is mounted (drives 404 / 503 at the edge).
    pub enabled: bool,
    /// Allowlist of style ids exposed to clients. Empty = expose every style
    /// declared in `Config.styles`.
    pub exposed_styles: BTreeSet<String>,
    /// `Cache-Control: max-age=...` on metadata responses.
    pub metadata_cache_max_age_seconds: u64,
}

impl OgcStylesConfig {
    /// Derive an [`OgcStylesConfig`] from the service config. Falls back to
    /// "endpoint disabled" when `interfaces.ogc_styles` is absent.
    #[must_use]
    pub fn from_config(cfg: &Config) -> Self {
        let ogc = cfg.interfaces.ogc_styles.as_ref();
        let exposed_styles = ogc
            .map(|o| o.exposed_styles.iter().cloned().collect())
            .unwrap_or_default();
        let metadata_cache_max_age_seconds = ogc.map(|o| o.metadata_cache_max_age_seconds).unwrap_or(300);
        let enabled = ogc.is_some_and(|o| o.enabled);
        Self {
            enabled,
            exposed_styles,
            metadata_cache_max_age_seconds,
        }
    }

    /// Whether `style_id` is exposed through this endpoint. Empty allowlist
    /// means "all styles in `Config.styles` are exposed"; otherwise only the
    /// listed ids are surfaced.
    #[must_use]
    pub fn is_exposed(&self, style_id: &str) -> bool {
        self.exposed_styles.is_empty() || self.exposed_styles.contains(style_id)
    }
}
