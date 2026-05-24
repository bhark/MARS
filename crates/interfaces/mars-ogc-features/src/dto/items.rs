//! GeoJSON FeatureCollection envelope metadata.
//!
//! The body of the items response is streamed by the encoder
//! (`mars_feature_encode::geojson::write_feature_collection_geojson`). This
//! module exists for the typed metadata fields - `numberMatched`,
//! `numberReturned`, `links` - that callers may need to manipulate
//! independently of the on-wire byte stream (e.g. for paging-link
//! computation in the prepare layer).

use mars_ogc_common::dto::links::Link;
use serde::Serialize;
use utoipa::ToSchema;

/// Sidecar metadata for an items response. The HTTP edge composes the final
/// JSON body by handing this envelope to the encoder; the encoder writes
/// `features`, `numberMatched`, `numberReturned`, and `links` in order.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemsEnvelope {
    /// Paging + self / alternate / collection links.
    pub links: Vec<Link>,
    /// Honoured when populated by the backend; otherwise omitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_matched: Option<u64>,
}
