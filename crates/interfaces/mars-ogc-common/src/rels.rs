//! Link-relation type strings used across OGC API documents. Names match
//! the OGC and IANA specs verbatim so clients that grep on `rel` find what
//! they expect. Protocol-specific rels (tiles, styles, maps) live in their
//! respective interface crates.

/// IANA-registered rel for the document's own URI.
pub const REL_SELF: &str = "self";
/// IANA-registered rel for an alternate representation of the same resource.
pub const REL_ALTERNATE: &str = "alternate";
/// IANA-registered rel pointing to an item / collection entry.
pub const REL_ITEM: &str = "item";
/// IANA-registered rel: link from a collection to its items.
pub const REL_ITEMS: &str = "items";

/// OGC: link to the API service description (OpenAPI doc).
pub const REL_SERVICE_DESC: &str = "service-desc";
/// OGC: link to the human-readable API documentation.
pub const REL_SERVICE_DOC: &str = "service-doc";
/// OGC: link to the conformance declaration.
pub const REL_CONFORMANCE: &str = "http://www.opengis.net/def/rel/ogc/1.0/conformance";
/// OGC: link to the data resource (collections list).
pub const REL_DATA: &str = "http://www.opengis.net/def/rel/ogc/1.0/data";

/// IANA-registered rel: link to a stylesheet document.
pub const REL_STYLESHEET: &str = "stylesheet";
/// OGC: link from a collection to its default-style map resource. Mirrored
/// here so non-Maps crates can cross-link to a Maps endpoint without taking
/// a dep on `mars-ogc-maps`.
pub const REL_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/map";
/// OGC: link from a resource to its map tilesets list. Mirrored here so
/// non-Tiles crates (e.g. Styles) can cross-link to a styled-tileset list
/// without taking a dep on `mars-ogc-tiles`.
pub const REL_TILESETS_MAP: &str = "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map";

/// OGC: link from a collection to its OGC API - Features endpoint.
pub const REL_FEATURES: &str = "http://www.opengis.net/def/rel/ogc/1.0/features";
/// OGC: link to the queryables descriptor for a feature collection.
pub const REL_QUERYABLES: &str = "http://www.opengis.net/def/rel/ogc/1.0/queryables";
/// OGC: link to the schema document for a feature collection.
pub const REL_SCHEMA: &str = "http://www.opengis.net/def/rel/ogc/1.0/schema";
