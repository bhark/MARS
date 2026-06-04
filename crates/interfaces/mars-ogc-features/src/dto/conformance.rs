//! Conformance declaration document for OGC API - Features. The
//! `ConformanceDeclaration` type lives in `mars_ogc_common`; the URI list
//! emitted at runtime is computed by `build::conformance` because the HTML
//! conformance class is conditional on `OgcFeaturesConfig.html`.

pub use mars_ogc_common::dto::conformance::ConformanceDeclaration;

/// Core conformance URIs MARS satisfies for OGC API - Features (Parts 1-3 plus
/// CQL2). Order matches OGC publishing order so the emitted document reads
/// cleanly from generic-to-specific. The HTML class is published from
/// `CONFORMANCE_URI_HTML` separately so it can be suppressed.
pub const CONFORMANCE_URIS_CORE: &[&str] = &[
    // OGC API - Features 1.0 Part 1
    "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/oas30",
    "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson",
    "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/gmlsf2",
    "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/sortby",
    // OGC API - Features 1.0 Part 2: CRS
    "http://www.opengis.net/spec/ogcapi-features-2/1.0/conf/crs",
    // OGC API - Features 1.0 Part 3: Filtering / Queryables
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables",
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables-query-parameters",
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/filter",
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/features-filter",
    // CQL2 1.0
    "http://www.opengis.net/spec/cql2/1.0/conf/cql2-text",
    "http://www.opengis.net/spec/cql2/1.0/conf/cql2-json",
];

/// HTML conformance class. Emitted only when `OgcFeaturesConfig.html` is on.
pub const CONFORMANCE_URI_HTML: &str = "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/html";

/// Part 4 (Create/Replace/Update/Delete) conformance classes. Emitted only
/// when at least one collection permits a write op, so a read-only deployment
/// never advertises transactions. The `features` class is the dependency
/// binding transactions to the Part 1 collection-items endpoint;
/// `create-replace-delete` covers POST/PUT/DELETE and `update` covers PATCH.
/// URIs verbatim from the OGC API - Features Part 4 standard (clause 2,
/// conformance).
pub const CONFORMANCE_URIS_TRANSACTIONS: &[&str] = &[
    "http://www.opengis.net/spec/ogcapi-features-4/1.0/conf/features",
    "http://www.opengis.net/spec/ogcapi-features-4/1.0/conf/create-replace-delete",
    "http://www.opengis.net/spec/ogcapi-features-4/1.0/conf/update",
];
