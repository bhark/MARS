//! Media-type strings used in OGC API documents. Names match the spec
//! verbatim so clients that grep on `type` find what they expect.

/// `application/json` - default representation for OGC API metadata.
pub const MEDIA_JSON: &str = "application/json";
/// `application/problem+json` - RFC 7807 error responses.
pub const MEDIA_PROBLEM_JSON: &str = "application/problem+json";
/// OpenAPI 3.0 JSON description, served at each protocol's `/api` endpoint.
pub const MEDIA_OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";

/// `application/geo+json` - GeoJSON FeatureCollection / Feature payloads.
pub const MEDIA_GEOJSON: &str = "application/geo+json";
/// `application/gml+xml;version=3.2` - GML 3.2 (WFS 2.0 default output).
pub const MEDIA_GML32: &str = "application/gml+xml;version=3.2";
/// `text/html` - HTML representation of OGC API resources.
pub const MEDIA_HTML: &str = "text/html";
/// OGC-registered media type for a CQL2 filter expressed in text form.
pub const MEDIA_CQL2_TEXT: &str = "application/query-cql-text";
/// OGC-registered media type for a CQL2 filter expressed as JSON.
pub const MEDIA_CQL2_JSON: &str = "application/query-cql-json";
