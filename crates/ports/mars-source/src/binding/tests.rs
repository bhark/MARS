#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_types::{BucketProjection, CrsCode, DimensionName, DimensionSpec};

use crate::{SourceBinding, SourceCollectionId, SourceError};

#[test]
fn binding_constructor_accepts_valid() {
    let b = SourceBinding::new(
        SourceCollectionId::new("roads"),
        "public.roads",
        "geom",
        "gid",
        vec!["name".into(), "class".into()],
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();
    assert_eq!(b.collection.as_str(), "roads");
    assert_eq!(b.from, "public.roads");
    assert_eq!(b.geometry_field, "geom");
    assert_eq!(b.id_field, "gid");
    assert_eq!(b.attribute_names().collect::<Vec<_>>(), vec!["name", "class"]);
    assert_eq!(b.crs.as_str(), "EPSG:25832");
}

#[test]
fn binding_rejects_duplicate_attribute() {
    let r = SourceBinding::new(
        SourceCollectionId::new("c"),
        "s.t",
        "g",
        "id",
        vec!["a".into(), "a".into()],
        CrsCode::new("EPSG:4326"),
    );
    assert!(matches!(r, Err(SourceError::InvalidBinding(_))));
}

#[test]
fn binding_rejects_empty_field() {
    let r = SourceBinding::new(
        SourceCollectionId::new("c"),
        "",
        "g",
        "id",
        vec![],
        CrsCode::new("EPSG:4326"),
    );
    assert!(matches!(r, Err(SourceError::InvalidBinding(_))));
}

#[test]
fn binding_carries_dimensions_via_builder() {
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "s.t",
        "g",
        "id",
        vec!["valid_at".into()],
        CrsCode::new("EPSG:4326"),
    )
    .unwrap()
    .with_dimensions(vec![DimensionSpec {
        name: DimensionName::Time,
        field: "valid_at".into(),
        bucket: BucketProjection::TimeBucketSecs(3600),
    }]);
    assert_eq!(b.dimensions.len(), 1);
    assert_eq!(b.dimensions[0].name, DimensionName::Time);
}

#[test]
fn binding_default_dimensions_is_empty() {
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "s.t",
        "g",
        "id",
        vec![],
        CrsCode::new("EPSG:4326"),
    )
    .unwrap();
    assert!(b.dimensions.is_empty());
}
