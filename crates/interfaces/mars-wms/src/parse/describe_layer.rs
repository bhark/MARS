//! `DescribeLayer` KVP extraction.
//!
//! Parses `LAYERS=` (required, non-empty comma list) and `SLD_VERSION=`
//! (optional, `1.0.0` or `1.1.0`, defaults to `1.1.0` when absent or empty).
//! Unknown layers fail with [`WmsError::InvalidParam`] so the response does
//! not have to silently drop tokens.

use mars_types::LayerId;

use super::common::{Kvp, nonempty, require};
use crate::describe_layer::{ResolvedDescribeLayer, SldVersion};
use crate::{WmsConfig, WmsError};

pub(super) fn resolve_describe_layer_from_kvp(kvp: &Kvp, cfg: &WmsConfig) -> Result<ResolvedDescribeLayer, WmsError> {
    let raw_layers = require(kvp, "layers")?;
    let layers: Vec<LayerId> = raw_layers
        .split(',')
        .filter(|s| !s.is_empty())
        .map(LayerId::new)
        .collect();
    if layers.is_empty() {
        return Err(WmsError::MissingParam("layers"));
    }
    for l in &layers {
        if !cfg.layer_kinds.contains_key(l) {
            return Err(WmsError::InvalidParam {
                name: "layers",
                reason: format!("unknown layer `{}`", l.as_str()),
            });
        }
    }
    let sld_version = parse_sld_version(kvp)?;
    Ok(ResolvedDescribeLayer { layers, sld_version })
}

fn parse_sld_version(kvp: &Kvp) -> Result<SldVersion, WmsError> {
    let Some(raw) = nonempty(kvp, "sld_version") else {
        return Ok(SldVersion::default());
    };
    match raw.as_str() {
        "1.0.0" => Ok(SldVersion::V100),
        "1.1.0" => Ok(SldVersion::V110),
        other => Err(WmsError::InvalidParam {
            name: "sld_version",
            reason: format!("unsupported `{other}` (server speaks 1.0.0 and 1.1.0)"),
        }),
    }
}
