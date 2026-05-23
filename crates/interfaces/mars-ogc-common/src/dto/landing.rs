//! OGC API - Common landing page document. The entry point clients hit at
//! a protocol root (eg `/ogc/tiles/`). `title` and `description` typically
//! come from `service.title` and `service.abstract_`; the rest is link
//! traversal.

use serde::Serialize;
use utoipa::ToSchema;

use super::links::Link;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LandingPage {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub links: Vec<Link>,
}
