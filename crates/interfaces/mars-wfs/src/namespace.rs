//! Namespace qualification for WFS feature type names.
//!
//! Pure helpers reading `WfsConfig.default_namespace`. When unset the WFS
//! surfaces (capabilities, DescribeFeatureType XSD, GML output) emit bare
//! feature type names; when set the prefix is bound to the configured URI
//! and feature type names are qualified `prefix:layer`.

use mars_config::{Config, NamespaceConfig};
use mars_types::LayerId;

/// Configured XML namespace for the WFS interface, if any.
#[must_use]
pub fn default_namespace(cfg: &Config) -> Option<&NamespaceConfig> {
    cfg.interfaces.wfs.default_namespace.as_ref()
}

/// Qualified feature-type name: `prefix:layer` when a namespace is configured,
/// otherwise the bare layer name.
#[must_use]
pub fn qualified_name(cfg: &Config, layer: &LayerId) -> String {
    match default_namespace(cfg) {
        Some(ns) => format!("{}:{}", ns.prefix, layer.as_str()),
        None => layer.as_str().to_owned(),
    }
}
