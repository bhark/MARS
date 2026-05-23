//! Media-type strings used in OGC API documents. Names match the spec
//! verbatim so clients that grep on `type` find what they expect.

/// `application/json` - default representation for OGC API metadata.
pub const MEDIA_JSON: &str = "application/json";
/// `application/problem+json` - RFC 7807 error responses.
pub const MEDIA_PROBLEM_JSON: &str = "application/problem+json";
/// OpenAPI 3.0 JSON description, served at each protocol's `/api` endpoint.
pub const MEDIA_OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";
