//! Tiles-specific link relations, plus re-exports of OGC API - Common
//! `Link` and shared rel/media constants. The common surface lives in
//! `mars_ogc_common`; this module collects everything an OGC API - Tiles
//! document references in one import path.

pub use mars_ogc_common::dto::links::Link;
pub use mars_ogc_common::media::{MEDIA_JSON, MEDIA_OPENAPI_JSON, MEDIA_PROBLEM_JSON};
pub use mars_ogc_common::rels::{
    REL_ALTERNATE, REL_CONFORMANCE, REL_DATA, REL_ITEM, REL_MAP, REL_QUERYABLES, REL_SELF, REL_SERVICE_DESC,
    REL_SERVICE_DOC, REL_STYLESHEET,
};

/// TileMatrixSet 2.0 JSON encoding. Identical bytes to `MEDIA_JSON`; kept
/// distinct so the wire annotation tracks the spec.
pub const MEDIA_TMS_JSON: &str = "application/json";
/// OGC: link from a collection to its tilesets list.
pub const REL_TILESETS_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map";
/// OGC: link to a single tileset descriptor.
pub const REL_TILESET: &str = "http://www.opengis.net/def/rel/ogc/1.0/tileset";
/// OGC: link to a TileMatrixSet definition document.
pub const REL_TILING_SCHEME: &str = "http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme";
/// OGC API - Tiles back-link from a tileset descriptor to the geodata
/// resource it tiles (i.e. the owning collection). Spec: OGC API - Tiles 1.0
/// §7.13.4 - "the tileset resource [...] shall contain a link to the
/// geo-spatial data resource".
pub const REL_GEODATA: &str = "http://www.opengis.net/def/rel/ogc/1.0/geodata";
