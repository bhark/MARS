//! OGC API - Common collections list + single collection descriptor.
//! Re-exported from `mars_ogc_common::dto::collections`. MARS layers are
//! projected as `itemType = "map"` (tileable through `/map/tiles`).

pub use mars_ogc_common::dto::collections::{
    Collection, Collections, DimensionExtent, Extent, SpatialExtent, TemporalExtent,
};
