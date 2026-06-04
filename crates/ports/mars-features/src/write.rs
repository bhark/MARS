//! `FeatureWriteSource` trait: the OGC API - Features Part 4 (Create /
//! Replace / Update / Delete) write port.
//!
//! # Freshness contract
//!
//! Writes land in the **source** database, not in the rendered artifacts a
//! runtime replica serves. A successful create / replace / update / delete is
//! durable in the source the moment this port returns `Ok`, but it is **not**
//! visible in WMS / WMTS tiles, OGC API - Maps output, or even the read-side
//! `FeatureSource` query results until the next compiler pass materialises the
//! source change into a fresh artifact and the runtime swaps to it. Callers
//! and user-facing docs must state this plainly: Part 4 is a write-through to
//! the system of record, not a live mutation of the served map. Tile / map
//! freshness is bounded by the compiler's polling cadence, never by the write.

use async_trait::async_trait;
use mars_source::{AttrValue, FeatureId, SourceBinding};

use crate::FeatureError;

/// Decoded write payload for a create / replace / update operation.
///
/// Geometry crosses the port as a **GeoJSON geometry object** in its textual
/// form (RFC 7946, e.g. `{"type":"Point","coordinates":[…]}`), so the port
/// stays free of any WKB / SQL knowledge; the adapter is the only layer that
/// turns it into backend geometry (PostGIS does this with
/// `ST_GeomFromGeoJSON`). `None` geometry means "no geometry supplied" - valid
/// for a PATCH that touches only properties, rejected by create / replace.
///
/// `properties` are decoded attribute values keyed by source column name. The
/// adapter validates every key against the binding's allowlist
/// (`attributes ∪ {id_field}`) exactly as the read path does, so a request can
/// never name a column outside the projection.
#[derive(Debug, Clone)]
pub struct FeatureWrite {
    /// GeoJSON geometry object text. Per RFC 7946 the coordinates are WGS84
    /// (CRS84); the adapter transforms them to the binding's native CRS
    /// (PostGIS via `ST_Transform`). The edge does not reproject the body.
    pub geometry: Option<String>,
    /// Attribute values keyed by source column name.
    pub properties: Vec<(String, AttrValue)>,
}

/// Write port for OGC API - Features Part 4 transactions.
///
/// Kept separate from [`crate::FeatureSource`] (the read port) because write
/// capability is not universal: vector-file, COG, and remote collections are
/// read-only and must never implement this trait, so the read endpoint stays
/// available where transactions are not. The HTTP edge gates on both the
/// per-layer write op (default deny) and the presence of a write adapter
/// before dispatching here.
///
/// See the [module docs](self) for the freshness contract every implementor
/// and caller must honour: a successful write is durable in the source but
/// not visible in rendered output until the next compile.
#[async_trait]
pub trait FeatureWriteSource: Send + Sync + 'static {
    /// Insert a new feature. Returns the server-assigned (or
    /// request-supplied) id of the created row so the edge can emit the
    /// `Location` header and `201 Created`. The adapter rejects a request
    /// whose `write.geometry` is `None` with [`FeatureError::InvalidBinding`].
    async fn create_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        write: &'a FeatureWrite,
    ) -> Result<FeatureId, FeatureError>;

    /// Replace an existing feature in full (HTTP PUT). Every column the
    /// binding projects is overwritten; columns absent from `write.properties`
    /// reset to NULL, matching PUT's full-replacement semantics. Returns
    /// `Ok(false)` when no row carries `feature_id` so the edge can answer
    /// `404`; `Ok(true)` on success.
    async fn replace_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
        write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError>;

    /// Partially update an existing feature (HTTP PATCH). Only the geometry
    /// (when `write.geometry` is `Some`) and the columns present in
    /// `write.properties` are touched; everything else is left untouched.
    /// Returns `Ok(false)` for a missing row so the edge can answer `404`.
    async fn update_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
        write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError>;

    /// Delete a feature by id (HTTP DELETE). Returns `Ok(false)` when no row
    /// matched so the edge can answer `404`; `Ok(true)` on a real delete.
    async fn delete_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
    ) -> Result<bool, FeatureError>;
}
