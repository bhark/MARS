//! Features-specific link helpers. Re-exports the common surface and adds
//! the Features-family rels callers reach for repeatedly.

pub use mars_ogc_common::dto::links::Link;
pub use mars_ogc_common::media::{
    MEDIA_CQL2_JSON, MEDIA_CQL2_TEXT, MEDIA_GEOJSON, MEDIA_GML32, MEDIA_HTML, MEDIA_JSON, MEDIA_OPENAPI_JSON,
    MEDIA_PROBLEM_JSON,
};
pub use mars_ogc_common::rels::{
    REL_ALTERNATE, REL_CONFORMANCE, REL_DATA, REL_FEATURES, REL_ITEM, REL_ITEMS, REL_MAP, REL_QUERYABLES, REL_SCHEMA,
    REL_SELF, REL_SERVICE_DESC, REL_STYLESHEET,
};

/// IANA `prev` link relation (paging).
pub const REL_PREV: &str = "prev";
/// IANA `next` link relation (paging).
pub const REL_NEXT: &str = "next";
/// IANA `collection` link relation (Item -> its parent collection).
pub const REL_COLLECTION: &str = "collection";
