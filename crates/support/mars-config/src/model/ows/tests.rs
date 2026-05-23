#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::model::ServiceOp;

#[test]
fn new_wfs_variants_as_str_round_trip() {
    assert_eq!(ServiceOp::WfsGetCapabilities.as_str(), "wfs_get_capabilities");
    assert_eq!(ServiceOp::WfsDescribeFeatureType.as_str(), "wfs_describe_feature_type");
    assert_eq!(ServiceOp::WfsGetFeature.as_str(), "wfs_get_feature");
    assert_eq!(ServiceOp::WfsGetPropertyValue.as_str(), "wfs_get_property_value");
    assert_eq!(ServiceOp::WfsListStoredQueries.as_str(), "wfs_list_stored_queries");
    assert_eq!(
        ServiceOp::WfsDescribeStoredQueries.as_str(),
        "wfs_describe_stored_queries"
    );
}

#[test]
fn new_ogc_features_variants_as_str_round_trip() {
    assert_eq!(ServiceOp::OgcFeaturesGetLanding.as_str(), "ogc_features_get_landing");
    assert_eq!(
        ServiceOp::OgcFeaturesGetCollections.as_str(),
        "ogc_features_get_collections"
    );
    assert_eq!(
        ServiceOp::OgcFeaturesGetCollection.as_str(),
        "ogc_features_get_collection"
    );
    assert_eq!(ServiceOp::OgcFeaturesGetItems.as_str(), "ogc_features_get_items");
    assert_eq!(ServiceOp::OgcFeaturesGetItem.as_str(), "ogc_features_get_item");
    assert_eq!(
        ServiceOp::OgcFeaturesGetQueryables.as_str(),
        "ogc_features_get_queryables"
    );
    assert_eq!(ServiceOp::OgcFeaturesGetSchema.as_str(), "ogc_features_get_schema");
}

#[test]
fn service_op_serde_snake_case_round_trip_new_variants() {
    let cases = [
        (ServiceOp::WfsGetCapabilities, "wfs_get_capabilities"),
        (ServiceOp::WfsDescribeFeatureType, "wfs_describe_feature_type"),
        (ServiceOp::WfsGetFeature, "wfs_get_feature"),
        (ServiceOp::WfsGetPropertyValue, "wfs_get_property_value"),
        (ServiceOp::WfsListStoredQueries, "wfs_list_stored_queries"),
        (ServiceOp::WfsDescribeStoredQueries, "wfs_describe_stored_queries"),
        (ServiceOp::OgcFeaturesGetLanding, "ogc_features_get_landing"),
        (ServiceOp::OgcFeaturesGetCollections, "ogc_features_get_collections"),
        (ServiceOp::OgcFeaturesGetCollection, "ogc_features_get_collection"),
        (ServiceOp::OgcFeaturesGetItems, "ogc_features_get_items"),
        (ServiceOp::OgcFeaturesGetItem, "ogc_features_get_item"),
        (ServiceOp::OgcFeaturesGetQueryables, "ogc_features_get_queryables"),
        (ServiceOp::OgcFeaturesGetSchema, "ogc_features_get_schema"),
    ];
    for (op, wire) in cases {
        let yaml = format!("\"{wire}\"\n");
        let parsed: ServiceOp = serde_yaml_ng::from_str(&yaml).expect("parse snake_case wire form");
        assert_eq!(parsed, op, "deserialise {wire}");
        let emitted = serde_yaml_ng::to_string(&op).expect("emit snake_case wire form");
        assert_eq!(emitted.trim(), wire, "serialise {op:?}");
    }
}

#[test]
fn as_str_matches_serde_wire_form_for_new_variants() {
    // contract: as_str() and the serde wire form must agree so error messages
    // and yaml keys stay in lockstep.
    let all = [
        ServiceOp::WfsGetCapabilities,
        ServiceOp::WfsDescribeFeatureType,
        ServiceOp::WfsGetFeature,
        ServiceOp::WfsGetPropertyValue,
        ServiceOp::WfsListStoredQueries,
        ServiceOp::WfsDescribeStoredQueries,
        ServiceOp::OgcFeaturesGetLanding,
        ServiceOp::OgcFeaturesGetCollections,
        ServiceOp::OgcFeaturesGetCollection,
        ServiceOp::OgcFeaturesGetItems,
        ServiceOp::OgcFeaturesGetItem,
        ServiceOp::OgcFeaturesGetQueryables,
        ServiceOp::OgcFeaturesGetSchema,
    ];
    for op in all {
        let emitted = serde_yaml_ng::to_string(&op).expect("emit");
        assert_eq!(emitted.trim().trim_matches('"'), op.as_str(), "{op:?}");
    }
}
