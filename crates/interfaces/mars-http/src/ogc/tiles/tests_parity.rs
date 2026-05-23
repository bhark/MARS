//! cross-protocol byte-identity parity: WMTS REST GetTile vs OGC API - Tiles
//! GetTile must return identical bodies for the same `(tms, z, row, col, fmt)`
//! tuple because both protocols funnel into the same `Runtime::render` plan
//! after parsing. the deterministic `NoopEncoder` (BLANK + LE(width,height))
//! makes the assertion exact: any divergence indicates a tile-math drift or
//! a routing inconsistency between the two parsers.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use mars_config::{TileMatrixLevel, TileMatrixSet};
use mars_observability::Metrics;
use mars_ogc_tiles::OgcTilesConfig;
use mars_types::{CrsCode, ImageFormat};

use crate::test_support::*;

const TMS_ID: &str = "parity_25832";

/// three-level pyramid sharing the same shape mars-wmts and mars-ogc-tiles
/// route against. each level halves the previous scale denominator so the
/// matrix doubles per zoom. parity at z=2 catches both bbox-math and
/// routing-key drift.
const SD_BASE: f64 = 1.0 / 0.000_28;

fn parity_tms_3() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:25832"),
        top_left: [0.0, 1024.0],
        tile_size: [16, 16],
        levels: vec![
            TileMatrixLevel {
                id: 0,
                scale_denominator: SD_BASE,
                matrix_width: 1,
                matrix_height: 1,
            },
            TileMatrixLevel {
                id: 1,
                scale_denominator: SD_BASE / 2.0,
                matrix_width: 2,
                matrix_height: 2,
            },
            TileMatrixLevel {
                id: 2,
                scale_denominator: SD_BASE / 4.0,
                matrix_width: 4,
                matrix_height: 4,
            },
        ],
    }
}

fn ogc_tiles_cfg() -> OgcTilesConfig {
    let mut cfg = test_ogc_tiles_cfg_disabled();
    cfg.enabled = true;
    cfg.tile_matrix_sets.insert(TMS_ID.to_owned(), parity_tms_3());
    cfg.default_format = Some(ImageFormat::Png);
    cfg
}

fn wmts_cfg() -> mars_wmts::WmtsConfig {
    let mut sets = BTreeMap::new();
    sets.insert(TMS_ID.to_owned(), parity_tms_3());
    mars_wmts::WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_config() -> mars_config::Config {
    let mut cfg = test_config_with(vec![vector_layer("demo", Default::default())], TMS_ID);
    cfg.tile_matrix_sets.insert(TMS_ID.to_owned(), parity_tms_3());
    cfg
}

/// router with both WMTS and OGC API surfaces mounted against the same
/// runtime so a single render path serves both protocols; this is what
/// makes the parity assertion meaningful.
fn parity_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(test_config())));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wmts = wmts_cfg();
    cfgs.ogc_tiles = ogc_tiles_cfg();
    router_from(runtime, cfgs)
}

/// matrix of `(tms, level, row, col, extension)`. each tuple is exercised
/// against both protocols and asserted byte-identical.
const PARITY_MATRIX: &[(&str, &str, u32, u32, &str)] =
    &[("parity_25832", "0", 0, 0, "png"), ("parity_25832", "2", 1, 2, "png")];

#[tokio::test]
async fn wmts_rest_and_ogc_tiles_produce_byte_identical_bodies() {
    let app = parity_router();
    for &(tms, z, row, col, ext) in PARITY_MATRIX {
        let wmts_uri = format!("/wmts/demo/default/{tms}/{z}/{row}/{col}.{ext}");
        let ogc_uri = format!("/ogc/tiles/collections/demo/map/tiles/{tms}/{z}/{row}/{col}?f={ext}");
        let wmts_body = fetch_ok(&app, &wmts_uri).await;
        let ogc_body = fetch_ok(&app, &ogc_uri).await;
        assert_eq!(
            wmts_body, ogc_body,
            "byte-identity broken at ({tms}, z={z}, row={row}, col={col}, fmt={ext})",
        );
        // sanity: both bodies must reflect the canvas dimensions, not be empty.
        assert!(!wmts_body.is_empty(), "empty body at ({tms}, z={z}, {row}/{col})");
    }
}

/// dimension parity: WMS GetMap with TIME= and OGC API - Tiles with datetime=
/// must funnel into the same `RenderPlan` and therefore the same rendered
/// bytes. the Noop renderer/encoder does not consult dimensions, so this
/// test asserts that the wire-level acceptance + plumbing are aligned (both
/// requests succeed and both emit the canonical BLANK + (w, h) marker for
/// the same canvas size). a real renderer would surface per-bucket pixel
/// differences instead.
#[tokio::test]
async fn wms_time_and_ogc_tiles_datetime_render_identical_bodies() {
    let app = parity_router();
    // tile (z=0, row=0, col=0) on parity_25832 spans the full 1024x1024 base
    // tile in EPSG:25832 with top_left at [0, 1024]. compute the matching
    // bbox for the WMS GetMap call so both protocols target the same canvas.
    let bbox = "0,0,1024,1024"; // minX,minY,maxX,maxY in EPSG:25832
    let ts = "2026-01-01T00:00:00Z";
    let ogc_uri = format!("/ogc/tiles/collections/demo/map/tiles/parity_25832/0/0/0?f=png&datetime={ts}");
    let wms_uri = format!(
        "/wms?service=WMS&version=1.3.0&request=GetMap&layers=demo&styles=&crs=EPSG:25832&bbox={bbox}&width=16&height=16&format=image/png&TIME={ts}",
    );
    let ogc_body = fetch_ok(&app, &ogc_uri).await;
    let wms_body = fetch_ok(&app, &wms_uri).await;
    assert_eq!(
        ogc_body, wms_body,
        "WMS TIME= and OGC Tiles datetime= must produce byte-identical bodies for the same tile",
    );
    assert!(!ogc_body.is_empty(), "empty body");
}
