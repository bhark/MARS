//! `/ogc/styles/styles/{id}/metadata` document.

use mars_ogc_common::dto::links::Link;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StyleMetadata {
    pub id: String,
    pub title: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub layers: Vec<StyleLayerRef>,
    pub links: Vec<Link>,
}

/// Reverse-index entry pointing back at a layer that uses this style.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StyleLayerRef {
    pub id: String,
}
