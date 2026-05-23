//! WFS 2.0.0 GetCapabilities builder. Version-agnostic shell that dispatches
//! into per-version emit; phase 1 carries one version (`v200`).

mod v200;

use mars_config::Config;
use mars_types::Manifest;

use crate::WfsError;

/// Render the WFS 2.0.0 GetCapabilities XML.
///
/// `public_url` is the resolved public base URL for the service; it is used
/// verbatim as the `OnlineResource` href and joined with `/wfs` for the
/// per-operation DCPType entries.
pub fn capabilities_xml(cfg: &Config, manifest: &Manifest, public_url: &str) -> Result<String, WfsError> {
    v200::capabilities_xml(cfg, manifest, public_url)
}

#[cfg(test)]
mod tests;
