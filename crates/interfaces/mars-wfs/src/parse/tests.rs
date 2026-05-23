#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_config::WfsConfig;

use crate::{OutputFormat, WfsRequest, WfsVersion, parse_request};

fn cfg() -> WfsConfig {
    WfsConfig::default()
}

#[test]
fn rejects_wrong_service() {
    let res = parse_request("service=WCS&request=GetCapabilities", &cfg());
    assert!(res.is_err());
}

#[test]
fn parses_get_capabilities() {
    let (version, req) = parse_request("service=WFS&version=2.0.0&request=GetCapabilities", &cfg()).expect("ok");
    assert_eq!(version, WfsVersion::V200);
    matches!(req, WfsRequest::GetCapabilities(_));
}

#[test]
fn rejects_unsupported_version() {
    let res = parse_request("service=WFS&version=1.1.0&request=GetCapabilities", &cfg());
    assert!(matches!(res, Err(crate::WfsError::UnsupportedVersion { .. })));
}

#[test]
fn parses_describe_feature_type() {
    let (_, req) = parse_request("service=WFS&request=DescribeFeatureType&typeNames=a,b", &cfg()).expect("ok");
    let WfsRequest::DescribeFeatureType(p) = req else {
        panic!("expected DescribeFeatureType");
    };
    assert_eq!(p.type_names, vec!["a", "b"]);
}

#[test]
fn parses_get_feature_with_bbox_and_count() {
    let q = "service=WFS&request=GetFeature&typeNames=poi&count=5&startIndex=10\
             &bbox=10,55,11,56,EPSG:4326&outputFormat=application/geo%2Bjson";
    let (_, req) = parse_request(q, &cfg()).expect("ok");
    let WfsRequest::GetFeature(p) = req else {
        panic!("expected GetFeature");
    };
    assert_eq!(p.type_names, vec!["poi"]);
    assert_eq!(p.count, Some(5));
    assert_eq!(p.start_index, 10);
    assert_eq!(p.output_format, OutputFormat::GeoJson);
    let bbox = p.bbox.expect("bbox");
    assert_eq!(bbox.coords, [10.0, 55.0, 11.0, 56.0]);
    assert_eq!(bbox.crs.as_ref().map(|c| c.as_str()), Some("EPSG:4326"));
}

#[test]
fn get_feature_requires_type_names() {
    let res = parse_request("service=WFS&request=GetFeature", &cfg());
    assert!(matches!(res, Err(crate::WfsError::MissingParam("typeNames"))));
}

#[test]
fn parses_cql2_filter() {
    let q = "service=WFS&request=GetFeature&typeNames=poi\
             &filter=class%20%3D%20%27motorway%27";
    let (_, req) = parse_request(q, &cfg()).expect("ok");
    let WfsRequest::GetFeature(p) = req else {
        panic!("expected GetFeature");
    };
    assert!(matches!(p.filter, Some(mars_expr::Expr::Cmp { .. })));
    assert_eq!(p.filter_source, Some(crate::parse::FilterSource::Cql2Text));
}

#[test]
fn parses_fes_xml_bbox_filter() {
    let xml = "<Filter><BBOX><ValueReference>geom</ValueReference>\
               <Envelope srsName=\"EPSG:4326\">\
               <lowerCorner>10 55</lowerCorner>\
               <upperCorner>11 56</upperCorner>\
               </Envelope></BBOX></Filter>";
    let q = format!("service=WFS&request=GetFeature&typeNames=poi&filter={}", urlencode(xml));
    let (_, req) = parse_request(&q, &cfg()).expect("ok");
    let WfsRequest::GetFeature(p) = req else {
        panic!("expected GetFeature");
    };
    assert!(matches!(p.filter, Some(mars_expr::Expr::SpatialPred { .. })));
    assert_eq!(p.filter_source, Some(crate::parse::FilterSource::FesXml));
}

#[test]
fn parses_sort_by() {
    let q = "service=WFS&request=GetFeature&typeNames=poi&sortBy=name%20D,id";
    let (_, req) = parse_request(q, &cfg()).expect("ok");
    let WfsRequest::GetFeature(p) = req else {
        panic!("expected GetFeature");
    };
    assert_eq!(p.sort_by.len(), 2);
    assert_eq!(p.sort_by[0].property, "name");
    assert!(p.sort_by[0].descending);
    assert_eq!(p.sort_by[1].property, "id");
    assert!(!p.sort_by[1].descending);
}

#[test]
fn parses_list_and_describe_stored_queries() {
    let (_, req) = parse_request("service=WFS&request=ListStoredQueries", &cfg()).expect("ok");
    matches!(req, WfsRequest::ListStoredQueries);
    let (_, req) = parse_request("service=WFS&request=DescribeStoredQueries&storedQueryId=a,b", &cfg()).expect("ok");
    let WfsRequest::DescribeStoredQueries(p) = req else {
        panic!("expected DescribeStoredQueries");
    };
    assert_eq!(p.stored_query_ids, vec!["a", "b"]);
}

fn urlencode(s: &str) -> String {
    // tiny encoder for tests: percent-encode whatever isn't unreserved.
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
