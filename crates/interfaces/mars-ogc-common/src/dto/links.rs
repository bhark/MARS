//! OGC API - Common 1.0 `Link` object. Carries `href`, `rel`, optional
//! `type` (media type) and `title`. Used in every JSON metadata document.

use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub href: String,
    pub rel: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Link {
    /// Construct a link with `href` + `rel`; no media type, no title.
    #[must_use]
    pub fn new(href: impl Into<String>, rel: impl Into<String>) -> Self {
        Self {
            href: href.into(),
            rel: rel.into(),
            type_: None,
            title: None,
        }
    }

    /// Set the `type` field (media type).
    #[must_use]
    pub fn with_type(mut self, media: impl Into<String>) -> Self {
        self.type_ = Some(media.into());
        self
    }

    /// Set the `title` field.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}
