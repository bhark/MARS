//! ETag + Cache-Control helpers for the OGC API - Styles surface.
//!
//! All OGC API - Styles endpoints are metadata-only: ETags hash the rendered
//! body bytes (≤10 KB; blake3 is sub-microsecond at that size). No
//! per-config seed is needed because every body already encodes the full
//! configured surface.

pub(crate) use crate::cache_support::{
    apply_validators, body_etag as metadata_etag, if_none_match_hits, not_modified_response,
};
