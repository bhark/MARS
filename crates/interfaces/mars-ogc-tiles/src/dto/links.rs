//! Link relation type, media-type, and rel constants used across all OGC
//! API - Tiles documents. Names match the OGC spec strings verbatim so
//! clients that grep on `rel` / `type` find what they expect.

use serde::Serialize;
use utoipa::ToSchema;

/// `application/json` - default representation for OGC API metadata.
pub const MEDIA_JSON: &str = "application/json";
/// `application/problem+json` - RFC 7807 error responses.
pub const MEDIA_PROBLEM_JSON: &str = "application/problem+json";
/// OpenAPI 3.0 JSON description, served at `/ogc/tiles/api`.
pub const MEDIA_OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";
/// TileMatrixSet 2.0 JSON encoding.
pub const MEDIA_TMS_JSON: &str = "application/json";

/// IANA-registered rel for the document's own URI.
pub const REL_SELF: &str = "self";
/// IANA-registered rel for an alternate representation of the same resource.
pub const REL_ALTERNATE: &str = "alternate";
/// OGC: link to the API service description (OpenAPI doc).
pub const REL_SERVICE_DESC: &str = "service-desc";
/// OGC: link to the human-readable API documentation.
pub const REL_SERVICE_DOC: &str = "service-doc";
/// OGC: link to the conformance declaration.
pub const REL_CONFORMANCE: &str = "http://www.opengis.net/def/rel/ogc/1.0/conformance";
/// OGC: link to the data resource (collections list).
pub const REL_DATA: &str = "http://www.opengis.net/def/rel/ogc/1.0/data";
/// OGC: link from collection to its tilesets list.
pub const REL_TILESETS_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map";
/// OGC: link to a single tileset descriptor.
pub const REL_TILESET: &str = "http://www.opengis.net/def/rel/ogc/1.0/tileset";
/// OGC: link template for individual map tiles.
pub const REL_ITEM: &str = "item";
/// OGC: link to a TileMatrixSet definition document.
pub const REL_TILING_SCHEME: &str = "http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme";

/// OGC API - Common 1.0 `Link` object. Carries `href`, `rel`, optional
/// `type` (media type) and `title`. Used in every JSON metadata document.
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
