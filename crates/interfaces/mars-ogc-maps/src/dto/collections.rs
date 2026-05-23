//! OGC API - Common collections list + single collection descriptor.
//! Re-exported from `mars_ogc_common::dto::collections`. MARS layers project
//! as `itemType = "map"` (renderable through `/map` and the styled variant).

pub use mars_ogc_common::dto::collections::{
    Collection, Collections, DimensionExtent, Extent, SpatialExtent, TemporalExtent,
};
