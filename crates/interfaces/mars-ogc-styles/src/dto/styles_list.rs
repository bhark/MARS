//! `/ogc/styles/styles` list document.

use mars_ogc_common::dto::links::Link;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StylesList {
    pub styles: Vec<StyleSummary>,
    pub links: Vec<Link>,
}

/// Per-entry summary in the styles list. Carries the style identifier, an
/// operator-friendly title (today derived from the id) and a link set
/// (self + the style document itself).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StyleSummary {
    pub id: String,
    pub title: String,
    pub links: Vec<Link>,
}
