//! Resource-path parsing for the items / item endpoints. The HTTP router
//! captures `{collectionId}` and `{featureId}`; these helpers validate the
//! captures and surface typed errors.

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
