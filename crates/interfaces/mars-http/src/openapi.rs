//! utoipa-generated OpenAPI 3.0 document for `/ogc/tiles/api`. DTOs come
//! from `mars-ogc-tiles`; handler-side `#[utoipa::path]` annotations live
//! next to the handlers themselves so route paths and response schemas
//! stay co-located with the wire surface they document.

use mars_ogc_maps::dto::map_query::GetMapQuery;
use mars_ogc_styles::dto::style_metadata::{StyleLayerRef, StyleMetadata};
use mars_ogc_styles::dto::styles_list::{StyleSummary, StylesList};
use mars_ogc_tiles::dto::collections::{Collection, Collections, Extent, SpatialExtent};
use mars_ogc_tiles::dto::conformance::ConformanceDeclaration;
use mars_ogc_tiles::dto::landing::LandingPage;
use mars_ogc_tiles::dto::links::Link;
use mars_ogc_tiles::dto::queryables::Queryables;
use mars_ogc_tiles::dto::tilematrixsets::{TileMatrixDoc, TileMatrixSetDoc};
use mars_ogc_tiles::dto::tilesets::{TileMatrixLimits, Tileset, TilesetSummary, TilesetsList};
use utoipa::OpenApi;

use crate::ogc::maps::handlers::{
    __path_handle_ogc_maps_collection, __path_handle_ogc_maps_collections, __path_handle_ogc_maps_conformance,
    __path_handle_ogc_maps_dataset_get_map, __path_handle_ogc_maps_dataset_get_map_styled,
    __path_handle_ogc_maps_get_map, __path_handle_ogc_maps_get_map_styled, __path_handle_ogc_maps_landing,
    __path_handle_ogc_maps_openapi,
};
use crate::ogc::styles::handlers::{
    __path_handle_ogc_styles_conformance, __path_handle_ogc_styles_landing, __path_handle_ogc_styles_list,
    __path_handle_ogc_styles_openapi, __path_handle_ogc_styles_style_doc, __path_handle_ogc_styles_style_metadata,
};
use crate::ogc::tiles::errors::ProblemDetails;
use crate::ogc::tiles::handlers::{
    __path_handle_ogc_tiles_collection, __path_handle_ogc_tiles_collections, __path_handle_ogc_tiles_conformance,
    __path_handle_ogc_tiles_get_feature_info, __path_handle_ogc_tiles_get_tile, __path_handle_ogc_tiles_landing,
    __path_handle_ogc_tiles_openapi, __path_handle_ogc_tiles_queryables, __path_handle_ogc_tiles_styled_tileset,
    __path_handle_ogc_tiles_styled_tilesets, __path_handle_ogc_tiles_tilematrixset,
    __path_handle_ogc_tiles_tilematrixsets, __path_handle_ogc_tiles_tileset, __path_handle_ogc_tiles_tilesets,
};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "MARS OGC API - Tiles",
        version = env!("CARGO_PKG_VERSION"),
        description = "OGC API - Tiles 1.0 (Map Tiles) + OGC API - Common 1.0",
    ),
    paths(
        handle_ogc_tiles_landing,
        handle_ogc_tiles_conformance,
        handle_ogc_tiles_openapi,
        handle_ogc_tiles_collections,
        handle_ogc_tiles_collection,
        handle_ogc_tiles_queryables,
        handle_ogc_tiles_tilesets,
        handle_ogc_tiles_tileset,
        handle_ogc_tiles_styled_tilesets,
        handle_ogc_tiles_styled_tileset,
        handle_ogc_tiles_tilematrixsets,
        handle_ogc_tiles_tilematrixset,
        handle_ogc_tiles_get_tile,
        handle_ogc_tiles_get_feature_info,
    ),
    components(schemas(
        LandingPage,
        ConformanceDeclaration,
        Collection,
        Collections,
        Extent,
        SpatialExtent,
        Tileset,
        TilesetSummary,
        TilesetsList,
        TileMatrixLimits,
        TileMatrixSetDoc,
        TileMatrixDoc,
        Link,
        Queryables,
        ProblemDetails,
    )),
    tags(
        (name = "tiles", description = "OGC API - Tiles endpoints"),
    ),
)]
pub(crate) struct OgcTilesApiDoc;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "MARS OGC API - Styles",
        version = env!("CARGO_PKG_VERSION"),
        description = "OGC API - Styles 1.0 (metadata-only)",
    ),
    paths(
        handle_ogc_styles_landing,
        handle_ogc_styles_conformance,
        handle_ogc_styles_openapi,
        handle_ogc_styles_list,
        handle_ogc_styles_style_doc,
        handle_ogc_styles_style_metadata,
    ),
    components(schemas(
        LandingPage,
        ConformanceDeclaration,
        StylesList,
        StyleSummary,
        StyleMetadata,
        StyleLayerRef,
        Link,
        crate::ogc::styles::errors::ProblemDetails,
    )),
    tags(
        (name = "styles", description = "OGC API - Styles endpoints"),
    ),
)]
pub(crate) struct OgcStylesApiDoc;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "MARS OGC API - Maps",
        version = env!("CARGO_PKG_VERSION"),
        description = "OGC API - Maps 1.0 (Map Render) + OGC API - Common 1.0",
    ),
    paths(
        handle_ogc_maps_landing,
        handle_ogc_maps_conformance,
        handle_ogc_maps_openapi,
        handle_ogc_maps_collections,
        handle_ogc_maps_collection,
        handle_ogc_maps_get_map,
        handle_ogc_maps_get_map_styled,
        handle_ogc_maps_dataset_get_map,
        handle_ogc_maps_dataset_get_map_styled,
    ),
    components(schemas(
        LandingPage,
        ConformanceDeclaration,
        Collection,
        Collections,
        Extent,
        SpatialExtent,
        GetMapQuery,
        Link,
        crate::ogc::maps::errors::ProblemDetails,
    )),
    tags(
        (name = "maps", description = "OGC API - Maps endpoints"),
    ),
)]
pub(crate) struct OgcMapsApiDoc;
