#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use mars_ows_common::PublicUrl;
use mars_types::{CrsCode, ImageFormat, LayerId};

use super::*;
use crate::{LayerKind, WmsConfig, WmsVersion};

fn cfg() -> WmsConfig {
    let mut layer_kinds = BTreeMap::new();
    layer_kinds.insert(LayerId::new("roads"), LayerKind::Vector);
    layer_kinds.insert(LayerId::new("dtm"), LayerKind::Raster);
    layer_kinds.insert(LayerId::new("buildings"), LayerKind::Vector);
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832")],
        formats: vec![ImageFormat::Png],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        layer_kinds,
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn req(layers: &[&str], sld: SldVersion) -> ResolvedDescribeLayer {
    ResolvedDescribeLayer {
        layers: layers.iter().map(|s| LayerId::new(*s)).collect(),
        sld_version: sld,
    }
}

#[test]
fn v110_vector_layer_emits_wfs_owstype_and_url() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V130,
        &PublicUrl::for_test(),
        &req(&["roads"], SldVersion::V110),
    )
    .unwrap();
    assert!(xml.starts_with("<?xml"));
    assert!(xml.contains("<DescribeLayerResponse"));
    assert!(xml.contains("xmlns=\"http://www.opengis.net/sld\""));
    assert!(xml.contains("<Version>1.1.0</Version>"));
    assert!(xml.contains("<owsType>WFS</owsType>"));
    assert!(xml.contains("<owsURL>http://127.0.0.1:8080/wfs</owsURL>"));
    assert!(xml.contains("<ows:Identifier>roads</ows:Identifier>"));
}

#[test]
fn v110_raster_layer_emits_wcs_owstype() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V130,
        &PublicUrl::for_test(),
        &req(&["dtm"], SldVersion::V110),
    )
    .unwrap();
    assert!(xml.contains("<owsType>WCS</owsType>"));
    // no separate WCS endpoint yet; owsURL falls back to /wms.
    assert!(xml.contains("<owsURL>http://127.0.0.1:8080/wms</owsURL>"));
    assert!(xml.contains("<ows:Identifier>dtm</ows:Identifier>"));
}

#[test]
fn v110_multi_layer_emits_one_layerdescription_per_layer() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V130,
        &PublicUrl::for_test(),
        &req(&["roads", "dtm", "buildings"], SldVersion::V110),
    )
    .unwrap();
    assert_eq!(xml.matches("<LayerDescription>").count(), 3);
    assert_eq!(xml.matches("<owsType>WFS</owsType>").count(), 2);
    assert_eq!(xml.matches("<owsType>WCS</owsType>").count(), 1);
}

#[test]
fn v100_vector_layer_emits_wfs_attribute() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V111,
        &PublicUrl::for_test(),
        &req(&["roads"], SldVersion::V100),
    )
    .unwrap();
    assert!(xml.contains("<WMS_DescribeLayerResponse version=\"1.1.1\""));
    assert!(xml.contains("<LayerDescription name=\"roads\" wfs=\"http://127.0.0.1:8080/wfs\""));
    assert!(xml.contains("<Query typeName=\"roads\""));
}

#[test]
fn v100_raster_layer_emits_wcs_attribute() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V111,
        &PublicUrl::for_test(),
        &req(&["dtm"], SldVersion::V100),
    )
    .unwrap();
    assert!(xml.contains("<LayerDescription name=\"dtm\" wcs=\"http://127.0.0.1:8080/wms\""));
}

#[test]
fn v100_uses_130_version_attribute_when_negotiated() {
    let xml = describe_layer_xml(
        &cfg(),
        WmsVersion::V130,
        &PublicUrl::for_test(),
        &req(&["roads"], SldVersion::V100),
    )
    .unwrap();
    assert!(xml.contains("version=\"1.3.0\""));
}

#[test]
fn parse_dispatch_describe_layer_with_default_sld_version() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer&layers=roads";
    let (version, req) = crate::parse_request(q, &cfg()).unwrap();
    assert_eq!(version, WmsVersion::V130);
    match req {
        crate::WmsRequest::DescribeLayer(d) => {
            assert_eq!(d.layers.len(), 1);
            assert_eq!(d.layers[0].as_str(), "roads");
            assert_eq!(d.sld_version, SldVersion::V110);
        }
        _ => panic!("expected DescribeLayer"),
    }
}

#[test]
fn parse_describe_layer_with_sld_version_100() {
    let q = "service=WMS&version=1.1.1&request=DescribeLayer&layers=roads&sld_version=1.0.0";
    let (_, req) = crate::parse_request(q, &cfg()).unwrap();
    match req {
        crate::WmsRequest::DescribeLayer(d) => assert_eq!(d.sld_version, SldVersion::V100),
        _ => panic!("expected DescribeLayer"),
    }
}

#[test]
fn parse_describe_layer_rejects_unknown_layer() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer&layers=nonexistent";
    let err = crate::parse_request(q, &cfg()).unwrap_err();
    assert!(matches!(err, crate::WmsError::InvalidParam { name: "layers", .. }));
}

#[test]
fn parse_describe_layer_rejects_missing_layers() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer";
    let err = crate::parse_request(q, &cfg()).unwrap_err();
    assert!(matches!(err, crate::WmsError::MissingParam("layers")));
}

#[test]
fn parse_describe_layer_rejects_empty_layers_value() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer&layers=";
    let err = crate::parse_request(q, &cfg()).unwrap_err();
    assert!(matches!(err, crate::WmsError::MissingParam("layers")));
}

#[test]
fn parse_describe_layer_rejects_unsupported_sld_version() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer&layers=roads&sld_version=0.9";
    let err = crate::parse_request(q, &cfg()).unwrap_err();
    assert!(matches!(
        err,
        crate::WmsError::InvalidParam {
            name: "sld_version",
            ..
        }
    ));
}

#[test]
fn parse_describe_layer_multi_layer_csv() {
    let q = "service=WMS&version=1.3.0&request=DescribeLayer&layers=roads,dtm,buildings";
    let (_, req) = crate::parse_request(q, &cfg()).unwrap();
    match req {
        crate::WmsRequest::DescribeLayer(d) => {
            let names: Vec<&str> = d.layers.iter().map(|l| l.as_str()).collect();
            assert_eq!(names, vec!["roads", "dtm", "buildings"]);
        }
        _ => panic!("expected DescribeLayer"),
    }
}
