//! Maps-specific link relations, plus re-exports of OGC API - Common
//! `Link` and shared rel/media constants.

pub use mars_ogc_common::dto::links::Link;
pub use mars_ogc_common::media::{MEDIA_JSON, MEDIA_OPENAPI_JSON, MEDIA_PROBLEM_JSON};
pub use mars_ogc_common::rels::{
    REL_ALTERNATE, REL_CONFORMANCE, REL_DATA, REL_ITEM, REL_MAP, REL_SELF, REL_SERVICE_DESC, REL_SERVICE_DOC,
    REL_STYLESHEET,
};

/// OGC: link from a collection to a styled-map variant.
pub const REL_STYLED_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/styled-map";
/// OGC: link from a collection to its tilesets list. Cross-link to OGC API -
/// Tiles; same string as `mars_ogc_tiles::dto::links::REL_TILESETS_MAP` (we
/// duplicate the constant rather than depend on the sibling protocol crate).
pub const REL_TILESETS_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map";
