//! Conformance declaration document for OGC API - Tiles. The
//! `ConformanceDeclaration` type itself lives in `mars_ogc_common`; the URI
//! list here is the tiles surface MARS advertises.

pub use mars_ogc_common::dto::conformance::ConformanceDeclaration;

/// Conformance URIs MARS satisfies for OGC API - Tiles. Order matches OGC
/// publishing order so the emitted document reads cleanly from
/// generic-to-specific.
pub const CONFORMANCE_URIS: &[&str] = &[
    // OGC API - Common 1.0
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30",
    "http://www.opengis.net/spec/ogcapi-common-2/1.0/conf/collections",
    // OGC API - Tiles 1.0
    "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tileset",
    "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tilesets-list",
    "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/geodata-tilesets",
    // styled tilesets are a path variant of geodata-tilesets, not a distinct part-1 class
    // tile feature-info is not a published tiles part-1 conformance class

    // queryables conformance class (OGC API - Features Part 3), shared by the
    // Tiles queryables endpoint so clients introspect filterable attributes
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables",
    // TMS 2.0
    "http://www.opengis.net/spec/tms/2.0/conf/tilematrixset",
    "http://www.opengis.net/spec/tms/2.0/conf/json-tilematrixset",
];
