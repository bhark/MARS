//! Feature-encoding re-exports. Both the GeoJSON and GML 3.2 writers live in
//! `mars_wfs::encode`; this crate ships no duplicate encoder. The HTTP edge
//! reaches the writer through `mars_ogc_features::encode::geojson::*` /
//! `::gml32::*` for symmetry with the rest of the protocol crates.

pub use mars_wfs::encode::EncodeError;

pub mod geojson {
    //! GeoJSON FeatureCollection / Feature writer (re-export).
    pub use mars_wfs::encode::geojson::{write_feature, write_feature_collection_geojson};
}

pub mod gml32 {
    //! GML 3.2 FeatureCollection writer (re-export).
    pub use mars_wfs::encode::gml32::write_feature_collection_gml32;
}
