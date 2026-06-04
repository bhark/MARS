#![allow(clippy::unwrap_used, clippy::panic)]

use mars_types::{CrsCode, ImageFormat};

use super::*;

fn cfg() -> WmsConfig {
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:4326")],
        formats: vec![ImageFormat::Png],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: std::collections::BTreeMap::new(),
        layer_styles: std::collections::BTreeMap::new(),
        layer_kinds: std::collections::BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

#[test]
fn dispatch_capabilities() {
    let q = "service=WMS&version=1.3.0&request=GetCapabilities";
    let (version, req) = parse_request(q, &cfg()).unwrap();
    assert_eq!(version, WmsVersion::V130);
    assert!(matches!(req, WmsRequest::GetCapabilities(_)));
}

#[test]
fn capabilities_carries_update_sequence() {
    let q = "service=WMS&version=1.3.0&request=GetCapabilities&UPDATESEQUENCE=42";
    let (_, req) = parse_request(q, &cfg()).unwrap();
    match req {
        WmsRequest::GetCapabilities(p) => assert_eq!(p.update_sequence.as_deref(), Some("42")),
        other => panic!("expected GetCapabilities, got {other:?}"),
    }
}

#[test]
fn capabilities_blank_update_sequence_is_none() {
    let q = "service=WMS&version=1.3.0&request=GetCapabilities&UPDATESEQUENCE=";
    let (_, req) = parse_request(q, &cfg()).unwrap();
    match req {
        WmsRequest::GetCapabilities(p) => assert_eq!(p.update_sequence, None),
        other => panic!("expected GetCapabilities, got {other:?}"),
    }
}
