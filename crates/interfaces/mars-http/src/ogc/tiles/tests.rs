//! integration tests for the /ogc/tiles surface. mirrors the WMTS oneshot
//! pattern in `tests.rs`; shared fixtures live in `test_support`.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::http::{StatusCode, header};
use mars_config::{Config, Layer, ServiceOp, StyleEntry};
use mars_observability::Metrics;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::dto::links::{REL_STYLES, REL_TILESET};
use mars_ogc_tiles::{OgcTilesConfig, OgcTilesLayerPolicy};
use mars_style::Style;
use mars_types::{ImageFormat, LayerId};
use serde_json::Value;
use tower::ServiceExt;

use crate::test_support::*;

const TMS_ID: &str = "dk_25832";

fn test_config(layers: Vec<Layer>) -> Config {
    test_config_with(layers, TMS_ID)
}

/// permissive OGC API - Tiles config: endpoint enabled, one TMS, PNG+JPEG
/// formats, no layer denials. callers add denials via [`with_layer_policy`].
fn test_ogc_tiles_cfg_enabled() -> OgcTilesConfig {
    let mut cfg = test_ogc_tiles_cfg_disabled();
    cfg.enabled = true;
    cfg.tile_matrix_sets.insert(TMS_ID.to_owned(), parity_tms());
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Jpeg];
    cfg.default_format = Some(ImageFormat::Png);
    cfg
}

fn with_layer_policy(mut cfg: OgcTilesConfig, layer: &str, policy: OgcTilesLayerPolicy) -> OgcTilesConfig {
    cfg.layer_policies.insert(LayerId::new(layer), policy);
    cfg
}

fn router_loaded(ogc_cfg: OgcTilesConfig, cfg: Config) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg)));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wmts = test_wmts_cfg_with(TMS_ID);
    cfgs.ogc_tiles = ogc_cfg;
    router_from(runtime, cfgs)
}

/// default-loaded router: one permitted "demo" layer + one denied "secret"
/// layer (denied at OgcTilesGetCollection).
fn router_default_loaded() -> Router {
    let cfg = test_config(vec![
        vector_layer("demo", BTreeMap::new()),
        vector_layer("secret", BTreeMap::from([(ServiceOp::OgcTilesGetCollection, false)])),
    ]);
    router_loaded(test_ogc_tiles_cfg_enabled(), cfg)
}

/// like [`router_loaded`] but lets the caller seed the Styles allowlist so the
/// styled-tileset exposure gate can be exercised.
fn router_loaded_with_styles(ogc_cfg: OgcTilesConfig, styles_cfg: OgcStylesConfig, cfg: Config) -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg)));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wmts = test_wmts_cfg_with(TMS_ID);
    cfgs.ogc_tiles = ogc_cfg;
    cfgs.ogc_styles = styles_cfg;
    router_from(runtime, cfgs)
}

/// router carrying a "demo" layer and a single declared "road" style, with
/// `ogc_styles` exposure left permissive (empty allowlist = expose all).
fn router_styled_loaded() -> Router {
    let mut cfg = test_config(vec![vector_layer("demo", BTreeMap::new())]);
    cfg.styles
        .insert("road".to_owned(), StyleEntry::Polygon(Style::default()));
    let mut styles_cfg = test_ogc_styles_cfg_disabled();
    styles_cfg.enabled = true;
    router_loaded_with_styles(test_ogc_tiles_cfg_enabled(), styles_cfg, cfg)
}

// --- 1. landing page ----------------------------------------------------

#[tokio::test]
async fn landing_returns_self_link_and_json() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    let links = body.get("links").and_then(Value::as_array).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.get("rel").and_then(Value::as_str) == Some("self")),
        "missing self link: {body}",
    );
}

// --- 2. conformance -----------------------------------------------------

#[tokio::test]
async fn conformance_advertises_common_core_uri() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let uris: Vec<&str> = body
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        uris.contains(&"http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core"),
        "missing common/core: {uris:?}",
    );
}

// --- 3. collections list filters denied layers --------------------------

#[tokio::test]
async fn collections_lists_permitted_layers_once_and_omits_denied() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let ids: Vec<&str> = body
        .get("collections")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["demo"], "unexpected collection ids: {ids:?}");
}

// --- 4. unknown collection 404 -----------------------------------------

#[tokio::test]
async fn unknown_collection_returns_problem_json_404() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections/nope")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(404));
}

// --- 5. denied collection 404 (existence-leak protection) ---------------

#[tokio::test]
async fn denied_collection_returns_404_not_403() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/collections/secret")).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied collection must not leak existence via 403",
    );
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 6. unknown TMS on visible collection -> distinct title -------------

#[tokio::test]
async fn unknown_tms_on_visible_collection_distinguishes_from_collection_not_found() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/nope"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("title").and_then(Value::as_str),
        Some("Tile matrix set not found"),
        "title must distinguish missing TMS from missing collection",
    );
}

// --- 7. tile fetch -> 200 + image + etag + cache-control ----------------

#[tokio::test]
async fn tile_fetch_returns_image_with_etag_and_cache_control() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(
        ct.to_str().unwrap().starts_with("image/"),
        "expected image content-type, got: {ct:?}",
    );
    assert!(resp.headers().get(header::ETAG).is_some(), "expected ETag header");
    let cc = resp
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(cc, "public, max-age=3600");
}

// --- 8. if-none-match exact -> 304 + same etag + cc + empty body --------

#[tokio::test]
async fn tile_if_none_match_exact_returns_304_with_empty_body() {
    let app = router_default_loaded();
    let first = app
        .clone()
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm(
            "/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0",
            etag.to_str().unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
    assert_eq!(cc, "public, max-age=3600");
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0, "304 body must be empty");
}

// --- 9. if-none-match `*` -> 304 ---------------------------------------

#[tokio::test]
async fn tile_if_none_match_wildcard_returns_304() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get_with_inm(
            "/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0",
            "*",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
}

// --- 10. tile fetch f=jpeg -> image/jpeg --------------------------------

#[tokio::test]
async fn tile_fetch_with_f_jpeg_returns_jpeg() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=jpeg"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "image/jpeg");
}

// --- 11. tile fetch f=tiff -> 400 (parse-stage failure) -----------------

#[tokio::test]
async fn tile_fetch_with_unknown_format_returns_400_problem_json() {
    // `tiff` parses through neither mime nor extension table, so the path
    // parser rejects it before the resolver sees the request. matches the
    // wire contract Team C committed: 400 InvalidParam, not 406.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=tiff"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(400));
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Invalid parameter"));
}

// --- 11b. tile fetch f=webp when webp not in formats -> 406 ------------

#[tokio::test]
async fn tile_fetch_with_disabled_format_returns_406_problem_json() {
    // `webp` parses cleanly but is absent from cfg.formats, so resolve
    // rejects it as UnsupportedMediaType -> 406 + problem+json.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0?f=webp"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(406));
}

// --- 12. tile gating denial (collection visible but tile denied) -------

#[tokio::test]
async fn tile_gating_denial_returns_404_problem_json() {
    // layer "geo" permits OgcTilesGetCollection but denies OgcTilesGetTile;
    // collection metadata is reachable, but tile fetches must collapse to a
    // neutral 404 so denied-vs-absent cannot be distinguished on the wire.
    let ogc_cfg = with_layer_policy(
        test_ogc_tiles_cfg_enabled(),
        "geo",
        OgcTilesLayerPolicy {
            get_tile: false,
            get_collection: true,
            get_feature_info: true,
        },
    );
    let cfg = test_config(vec![vector_layer(
        "geo",
        BTreeMap::from([(ServiceOp::OgcTilesGetTile, false)]),
    )]);
    let app = router_loaded(ogc_cfg, cfg);
    let resp = app
        .oneshot(get("/ogc/tiles/collections/geo/map/tiles/dk_25832/0/0/0"))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied tile op must not leak existence via 403",
    );
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("status").and_then(Value::as_u64), Some(404));
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 13. metadata ETag round-trip on /collections -----------------------

#[tokio::test]
async fn metadata_etag_round_trip_returns_304() {
    let app = router_default_loaded();
    let first = app.clone().oneshot(get("/ogc/tiles/collections")).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(get_with_inm("/ogc/tiles/collections", etag.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).unwrap(), &etag);
    let body = body_bytes(resp).await;
    assert_eq!(body.len(), 0);
}

// --- 14. openapi doc ----------------------------------------------------

#[tokio::test]
async fn openapi_doc_is_parseable_and_lists_collections_path() {
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/api")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    let json: Value = serde_json::from_str(&body).unwrap();
    assert!(json.get("openapi").is_some(), "openapi field missing");
    let paths = json.get("paths").and_then(Value::as_object).unwrap();
    assert!(
        paths.contains_key("/ogc/tiles/collections"),
        "/ogc/tiles/collections path missing from openapi doc",
    );
}

// --- 15. tile feature-info: no-hit -> 200 + empty json envelope ----------

#[tokio::test]
async fn tile_info_no_hit_returns_empty_features_json() {
    // the noop runtime carries an empty manifest, so the hit-test resolves no
    // pages and returns an empty list; the formatter still emits a well-formed
    // json envelope and the response negotiates application/json by default.
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0/info?i=8&j=8"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    let features = body.get("features").and_then(Value::as_array).unwrap();
    assert!(features.is_empty(), "expected no features, got: {body}");
}

// --- 16. tile feature-info: explicit text format negotiated -------------

#[tokio::test]
async fn tile_info_text_plain_format_negotiated() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get(
            "/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0/info?i=8&j=8&f=text",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "text/plain; charset=utf-8");
}

// --- 17. tile feature-info: missing i -> 400 problem+json ---------------

#[tokio::test]
async fn tile_info_missing_point_returns_400() {
    let app = router_default_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/map/tiles/dk_25832/0/0/0/info?j=8"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).cloned().unwrap(),
        "application/problem+json",
    );
}

// --- 18. tile feature-info: denied layer -> neutral 404 -----------------

#[tokio::test]
async fn tile_info_denied_layer_returns_404_not_403() {
    // layer permits tile + collection but denies feature-info; the info
    // sub-resource must collapse to a neutral 404 like a denied tile fetch.
    let ogc_cfg = with_layer_policy(
        test_ogc_tiles_cfg_enabled(),
        "geo",
        OgcTilesLayerPolicy {
            get_tile: true,
            get_collection: true,
            get_feature_info: false,
        },
    );
    let cfg = test_config(vec![vector_layer(
        "geo",
        BTreeMap::from([(ServiceOp::OgcTilesGetFeatureInfo, false)]),
    )]);
    let app = router_loaded(ogc_cfg, cfg);
    let resp = app
        .oneshot(get("/ogc/tiles/collections/geo/map/tiles/dk_25832/0/0/0/info?i=8&j=8"))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "denied feature-info op must not leak existence via 403",
    );
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 19. conformance does not advertise an unpublished info class -------

#[tokio::test]
async fn conformance_omits_unpublished_tiles_info_uri() {
    // tile feature-info is not a published tiles part-1 conformance class.
    let app = router_default_loaded();
    let resp = app.oneshot(get("/ogc/tiles/conformance")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let uris: Vec<&str> = body
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !uris.contains(&"http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/info"),
        "unpublished tiles/info conformance class should not be advertised: {uris:?}",
    );
}

// --- 20. styled tilesets list -> 200 + self link on the styled path -----

#[tokio::test]
async fn styled_tilesets_list_returns_self_under_style_path() {
    let app = router_styled_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/styles/road/map/tiles"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "application/json");
    let body = body_json(resp).await;
    let self_href = body
        .get("links")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some("self"))
        .and_then(|l| l.get("href").and_then(Value::as_str))
        .unwrap();
    assert!(
        self_href.ends_with("/collections/demo/styles/road/map/tiles"),
        "self link must carry the styled path: {self_href}",
    );
    // each summary tileset href is rooted under the styled path too.
    let tileset_href = body
        .get("tilesets")
        .and_then(Value::as_array)
        .unwrap()
        .first()
        .and_then(|t| t.get("links").and_then(Value::as_array))
        .unwrap()
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some(REL_TILESET))
        .and_then(|l| l.get("href").and_then(Value::as_str))
        .unwrap();
    assert!(
        tileset_href.contains("/styles/road/map/tiles/"),
        "tileset summary href must carry the styled path: {tileset_href}",
    );
}

// --- 21. styled single tileset -> 200 + reciprocal styles back-link ------

#[tokio::test]
async fn styled_tileset_metadata_links_back_to_style() {
    let app = router_styled_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/styles/road/map/tiles/dk_25832"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let links = body.get("links").and_then(Value::as_array).unwrap();
    let style_link = links
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some(REL_STYLES))
        .and_then(|l| l.get("href").and_then(Value::as_str))
        .expect("missing reciprocal styles back-link");
    assert!(
        style_link.ends_with("/ogc/styles/styles/road"),
        "styles back-link must target the owning style doc: {style_link}",
    );
    let self_href = links
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some("self"))
        .and_then(|l| l.get("href").and_then(Value::as_str))
        .unwrap();
    assert!(self_href.ends_with("/collections/demo/styles/road/map/tiles/dk_25832"));
}

// --- 22. unexposed style on styled path -> neutral 404 ------------------

#[tokio::test]
async fn styled_tileset_unknown_style_returns_404() {
    let app = router_styled_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/styles/ghost/map/tiles"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/problem+json");
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Style not found"));
}

// --- 23. allowlist hides an unexposed style on styled path -> 404 -------

#[tokio::test]
async fn styled_tileset_allowlist_hides_unexposed_style() {
    let mut cfg = test_config(vec![vector_layer("demo", BTreeMap::new())]);
    cfg.styles
        .insert("road".to_owned(), StyleEntry::Polygon(Style::default()));
    cfg.styles
        .insert("rail".to_owned(), StyleEntry::Polygon(Style::default()));
    let mut styles_cfg = test_ogc_styles_cfg_disabled();
    styles_cfg.enabled = true;
    styles_cfg.exposed_styles.insert("rail".to_owned());
    let app = router_loaded_with_styles(test_ogc_tiles_cfg_enabled(), styles_cfg, cfg);
    // "road" is declared but not in the allowlist, so it must 404 like an absent style.
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/styles/road/map/tiles"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Style not found"));
}

// --- 24. styled tileset on absent collection -> collection 404 ----------

#[tokio::test]
async fn styled_tileset_absent_collection_returns_collection_404() {
    let app = router_styled_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/nope/styles/road/map/tiles/dk_25832"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Collection not found"));
}

// --- 25. styled tileset unknown TMS on visible style -> TMS 404 ---------

#[tokio::test]
async fn styled_tileset_unknown_tms_returns_tms_404() {
    let app = router_styled_loaded();
    let resp = app
        .oneshot(get("/ogc/tiles/collections/demo/styles/road/map/tiles/nope"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("title").and_then(Value::as_str),
        Some("Tile matrix set not found"),
    );
}

// --- 26. openapi doc advertises the styled tileset paths ----------------

#[tokio::test]
async fn openapi_doc_lists_styled_tileset_paths() {
    let app = router_styled_loaded();
    let resp = app.oneshot(get("/ogc/tiles/api")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json: Value = serde_json::from_str(&body_str(resp).await).unwrap();
    let paths = json.get("paths").and_then(Value::as_object).unwrap();
    assert!(
        paths.contains_key("/ogc/tiles/collections/{collectionId}/styles/{styleId}/map/tiles"),
        "styled tilesets-list path missing from openapi doc",
    );
    assert!(
        paths.contains_key("/ogc/tiles/collections/{collectionId}/styles/{styleId}/map/tiles/{tileMatrixSetId}"),
        "styled tileset path missing from openapi doc",
    );
}
