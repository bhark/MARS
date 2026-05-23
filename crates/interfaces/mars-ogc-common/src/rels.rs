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
