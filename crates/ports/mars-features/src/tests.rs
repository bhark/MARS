#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_expr::{Expr, Literal};
use mars_types::CrsCode;

use crate::{
    AttrProjection, BboxFilter, FeatureError, FeatureFilter, FeaturePage, FeatureQuery, SortKey, TemporalFilter,
};

#[test]
fn feature_filter_empty_is_truly_empty() {
    let f = FeatureFilter::empty();
    assert!(f.is_empty());
    assert!(f.bbox.is_none());
    assert!(f.datetime.is_none());
    assert!(f.cql2.is_none());
    assert!(f.eq_props.is_empty());
}

#[test]
fn feature_filter_with_bbox_is_not_empty() {
    let f = FeatureFilter {
        bbox: Some(BboxFilter {
            coords: [10.0, 55.0, 12.0, 57.0],
            crs: CrsCode::new("EPSG:4326"),
        }),
        ..FeatureFilter::default()
    };
    assert!(!f.is_empty());
}

#[test]
fn feature_filter_carries_cql2_and_eq_props() {
    let f = FeatureFilter {
        cql2: Some(Expr::Ident("class".into())),
        eq_props: vec![("name".into(), Literal::String("oak".into()))],
        ..FeatureFilter::default()
    };
    assert!(!f.is_empty());
    assert_eq!(f.eq_props.len(), 1);
    assert!(matches!(f.cql2, Some(Expr::Ident(_))));
}

#[test]
fn temporal_filter_variants_construct() {
    let instant = TemporalFilter::Instant("2026-01-01T00:00:00Z".into());
    let interval = TemporalFilter::Interval {
        start: Some("2026-01-01T00:00:00Z".into()),
        end: Some("2026-01-02T00:00:00Z".into()),
    };
    let open = TemporalFilter::Interval { start: None, end: None };
    assert!(matches!(instant, TemporalFilter::Instant(_)));
    assert!(matches!(interval, TemporalFilter::Interval { .. }));
    assert!(matches!(open, TemporalFilter::Interval { start: None, end: None }));
}

#[test]
fn attr_projection_defaults_to_all() {
    let p = AttrProjection::default();
    assert_eq!(p, AttrProjection::All);
}

#[test]
fn sort_key_helpers_set_direction() {
    let a = SortKey::asc("name");
    let d = SortKey::desc("name");
    assert!(!a.descending);
    assert!(d.descending);
    assert_eq!(a.property, "name");
}

#[test]
fn feature_query_builds() {
    let q = FeatureQuery {
        filter: FeatureFilter::empty(),
        sort: vec![SortKey::asc("name")],
        limit: 1000,
        offset: 0,
        crs_out: CrsCode::new("EPSG:4326"),
        attributes: AttrProjection::All,
    };
    assert_eq!(q.limit, 1000);
    assert_eq!(q.sort.len(), 1);
}

#[test]
fn feature_page_new_derives_returned() {
    let page = FeaturePage::new(Vec::new(), Some(42), 100, 0);
    assert_eq!(page.returned, 0);
    assert!(page.is_empty());
    assert_eq!(page.matched_total, Some(42));
    assert_eq!(page.limit, 100);
    assert_eq!(page.offset, 0);
}

#[test]
fn feature_error_display_matches_variants() {
    let ni = FeatureError::NotImplemented { what: "query_items" };
    assert_eq!(ni.to_string(), "not implemented: query_items");

    let ucrs = FeatureError::UnsupportedCrs {
        crs: "EPSG:9999".into(),
    };
    assert_eq!(ucrs.to_string(), "unsupported crs: EPSG:9999");

    let unk = FeatureError::UnknownIdent { name: "ghost".into() };
    assert_eq!(unk.to_string(), "unknown identifier: ghost");

    let too_big = FeatureError::LimitTooLarge {
        requested: 100_000,
        cap: 10_000,
    };
    assert_eq!(too_big.to_string(), "limit 100000 exceeds adapter cap 10000");

    let inv = FeatureError::InvalidBinding("missing geometry column".into());
    assert_eq!(inv.to_string(), "invalid binding: missing geometry column");
}

#[test]
fn feature_error_backend_wraps_inner() {
    let inner = std::io::Error::other("boom");
    let e = FeatureError::backend("query_items", inner);
    assert_eq!(e.to_string(), "backend: query_items");
    // chain preserved
    let src = std::error::Error::source(&e).expect("source chain present");
    assert_eq!(src.to_string(), "boom");
}

#[test]
fn feature_error_backend_msg_wraps_string() {
    let e = FeatureError::backend_msg("count_matched", "planner gave up");
    assert_eq!(e.to_string(), "backend: count_matched");
    let src = std::error::Error::source(&e).expect("source chain present");
    assert_eq!(src.to_string(), "planner gave up");
}
