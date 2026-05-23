//! Maps-specific link relations, plus re-exports of OGC API - Common
//! `Link` and shared rel/media constants.

pub use mars_ogc_common::dto::links::Link;
pub use mars_ogc_common::media::{MEDIA_JSON, MEDIA_OPENAPI_JSON, MEDIA_PROBLEM_JSON};
pub use mars_ogc_common::rels::{
    REL_ALTERNATE, REL_CONFORMANCE, REL_DATA, REL_ITEM, REL_SELF, REL_SERVICE_DESC, REL_SERVICE_DOC,
};

/// OGC: link from a collection to its default-style map resource.
pub const REL_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/map";
/// OGC: link from a collection to a styled-map variant.
pub const REL_STYLED_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/styled-map";
