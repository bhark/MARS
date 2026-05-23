//! WFS `GetPropertyValue` request parsing. Shares semantics with
//! `GetFeature` plus the mandatory `valueReference=` property reference.

use mars_ows_common::Kvp;

use super::get_feature::{self, GetFeatureParams};
use crate::{WfsConfig, WfsError};

/// Parsed `GetPropertyValue` parameters: a `GetFeature` body plus the
/// property name to project.
#[derive(Debug, Clone)]
pub struct GetPropertyValueParams {
    /// Underlying `GetFeature` parameters.
    pub feature: GetFeatureParams,
    /// `valueReference=` property name. Required.
    pub value_reference: String,
}

pub(super) fn parse(kvp: &Kvp, cfg: &WfsConfig) -> Result<GetPropertyValueParams, WfsError> {
    let value_reference = kvp
        .get("valuereference")
        .filter(|s| !s.is_empty())
        .ok_or(WfsError::MissingParam("valueReference"))?
        .to_owned();
    let feature = get_feature::parse(kvp, cfg)?;
    Ok(GetPropertyValueParams {
        feature,
        value_reference,
    })
}
