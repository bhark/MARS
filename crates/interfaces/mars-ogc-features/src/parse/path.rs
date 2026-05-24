//! Resource-path parsing for the items / item endpoints. The HTTP router
//! captures `{collectionId}` and `{featureId}`; these helpers validate the
//! captures and surface typed errors.

use mars_types::{FeatureId, FeatureIdKind};

use crate::OgcFeaturesError;

/// `/collections/{collectionId}/items` path captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedItemsPath {
    pub collection: String,
}

/// `/collections/{collectionId}/items/{featureId}` path captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedItemPath {
    pub collection: String,
    pub feature_id: String,
}

/// Validate the items-list path captures.
pub fn parse_items_path(collection: &str) -> Result<ParsedItemsPath, OgcFeaturesError> {
    if collection.is_empty() {
        return Err(OgcFeaturesError::MissingParam("collectionId"));
    }
    Ok(ParsedItemsPath {
        collection: collection.to_owned(),
    })
}

/// Validate the single-item path captures.
pub fn parse_item_path(collection: &str, feature_id: &str) -> Result<ParsedItemPath, OgcFeaturesError> {
    if collection.is_empty() {
        return Err(OgcFeaturesError::MissingParam("collectionId"));
    }
    if feature_id.is_empty() {
        return Err(OgcFeaturesError::MissingParam("featureId"));
    }
    Ok(ParsedItemPath {
        collection: collection.to_owned(),
        feature_id: feature_id.to_owned(),
    })
}

/// Decode the raw `{featureId}` path capture according to the binding's
/// declared `FeatureIdKind`. integer bindings parse as `i64`, uuid bindings
/// parse as rfc 4122, string bindings pass through verbatim. mismatches
/// surface as [`OgcFeaturesError::InvalidFeatureId`] so the HTTP edge can
/// respond with a 400 rather than the existence-leak-prone 404.
pub fn parse_feature_id(raw: &str, kind: FeatureIdKind, collection: &str) -> Result<FeatureId, OgcFeaturesError> {
    match kind {
        FeatureIdKind::I64 => raw
            .parse::<i64>()
            .map(FeatureId::I64)
            .map_err(|_| invalid(raw, kind, collection)),
        FeatureIdKind::Uuid => uuid::Uuid::parse_str(raw)
            .map(FeatureId::Uuid)
            .map_err(|_| invalid(raw, kind, collection)),
        // any non-empty string is acceptable; empty was rejected by parse_item_path
        FeatureIdKind::String => Ok(FeatureId::String(raw.to_owned())),
    }
}

fn invalid(raw: &str, kind: FeatureIdKind, collection: &str) -> OgcFeaturesError {
    OgcFeaturesError::InvalidFeatureId {
        collection: collection.to_owned(),
        raw: raw.to_owned(),
        expected_kind: kind,
    }
}
