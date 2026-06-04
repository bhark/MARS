//! Conformance declaration document for OGC API - Maps. The
//! `ConformanceDeclaration` type itself lives in `mars_ogc_common`; the URI
//! list here is the maps surface MARS advertises.

pub use mars_ogc_common::dto::conformance::ConformanceDeclaration;

/// Conformance URIs MARS satisfies for OGC API - Maps. Order matches OGC
/// publishing order so the emitted document reads cleanly from
/// generic-to-specific.
pub const CONFORMANCE_URIS: &[&str] = &[
    // OGC API - Common 1.0
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30",
    "http://www.opengis.net/spec/ogcapi-common-2/1.0/conf/collections",
    // OGC API - Maps 1.0
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/geodata",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/dataset-map",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/scaling",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/background",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/spatial-subsetting",
    // general-subsetting: the `subset=` param plus datetime/elevation/custom
    // dimension axes; always accepted in the get-map parse/prepare path.
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/general-subsetting",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/jpeg",
    // png-8bit + webp are not in the published ogc api maps 1.0 conformance
    // list; mars advertises them under the same uri shape so clients can
    // discover the alternate encodings via the standard `f=` query param.
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png-8bit",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/webp",
    "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/crs",
    // OGC API - Features 3 filter + CQL2
    "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/filter",
    "http://www.opengis.net/spec/cql2/1.0/conf/basic-cql2",
    "http://www.opengis.net/spec/cql2/1.0/conf/cql2-text",
    "http://www.opengis.net/spec/cql2/1.0/conf/cql2-json",
];
