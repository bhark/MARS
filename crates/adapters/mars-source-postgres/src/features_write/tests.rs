#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_features::FeatureWrite;
use mars_source::{AttrValue, FeatureId, SourceBinding, SourceCollectionId};
use mars_types::CrsCode;

use super::{UpdateMode, build_delete, build_insert, build_update};
use crate::SqlParam;

fn binding(attrs: &[&str], id: &str) -> SourceBinding {
    binding_crs(attrs, id, "EPSG:25832")
}

fn binding_crs(attrs: &[&str], id: &str, crs: &str) -> SourceBinding {
    SourceBinding::new(
        SourceCollectionId::new("c"),
        "public.t",
        "geom",
        id,
        attrs.iter().map(|s| (*s).to_string()).collect(),
        CrsCode::new(crs),
    )
    .unwrap()
}

fn point_geojson() -> String {
    r#"{"type":"Point","coordinates":[1.0,2.0]}"#.to_owned()
}

#[test]
fn insert_shape_geom_then_props() {
    let b = binding(&["name", "kind"], "gid");
    let write = FeatureWrite {
        geometry: Some(point_geojson()),
        properties: vec![
            ("name".to_owned(), AttrValue::String("a".to_owned())),
            ("kind".to_owned(), AttrValue::Int(3)),
        ],
    };
    let (sql, params) = build_insert(&b, &write).unwrap();
    assert_eq!(
        sql,
        "INSERT INTO \"public\".\"t\" (\"geom\", \"name\", \"kind\") \
         VALUES (ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON($1::text), 4326), 25832), $2::text, $3::bigint) \
         RETURNING \"gid\""
    );
    assert_eq!(params.len(), 3);
    assert_eq!(params[0], SqlParam::Text(point_geojson()));
}

#[test]
fn insert_native_4326_skips_transform() {
    let b = binding_crs(&["name"], "gid", "EPSG:4326");
    let write = FeatureWrite {
        geometry: Some(point_geojson()),
        properties: vec![("name".to_owned(), AttrValue::String("a".to_owned()))],
    };
    let (sql, _params) = build_insert(&b, &write).unwrap();
    assert!(sql.contains("VALUES (ST_SetSRID(ST_GeomFromGeoJSON($1::text), 4326)"));
    assert!(!sql.contains("ST_Transform"));
}

#[test]
fn insert_without_geometry_is_rejected() {
    let b = binding(&["name"], "gid");
    let write = FeatureWrite {
        geometry: None,
        properties: vec![("name".to_owned(), AttrValue::String("a".to_owned()))],
    };
    assert!(build_insert(&b, &write).is_err());
}

#[test]
fn insert_unknown_property_rejected() {
    let b = binding(&["name"], "gid");
    let write = FeatureWrite {
        geometry: Some(point_geojson()),
        properties: vec![("ghost".to_owned(), AttrValue::Int(1))],
    };
    assert!(build_insert(&b, &write).is_err());
}

#[test]
fn replace_overwrites_all_columns_absent_to_null() {
    let b = binding(&["name", "kind"], "gid");
    // PUT supplies name, omits kind -> kind resets to NULL.
    let write = FeatureWrite {
        geometry: Some(point_geojson()),
        properties: vec![("name".to_owned(), AttrValue::String("a".to_owned()))],
    };
    let (sql, params) = build_update(&b, &write, &FeatureId::I64(7), UpdateMode::Replace).unwrap();
    assert_eq!(
        sql,
        "UPDATE \"public\".\"t\" SET \
         \"geom\" = ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON($1::text), 4326), 25832), \
         \"name\" = $2::text, \"kind\" = NULL \
         WHERE \"gid\" = $3::bigint"
    );
    assert_eq!(params.len(), 3);
}

#[test]
fn patch_touches_only_supplied_columns() {
    let b = binding(&["name", "kind"], "gid");
    // PATCH with only a property, no geometry.
    let write = FeatureWrite {
        geometry: None,
        properties: vec![("kind".to_owned(), AttrValue::Int(9))],
    };
    let (sql, params) = build_update(&b, &write, &FeatureId::I64(7), UpdateMode::Patch).unwrap();
    assert_eq!(
        sql,
        "UPDATE \"public\".\"t\" SET \"kind\" = $1::bigint WHERE \"gid\" = $2::bigint"
    );
    assert_eq!(params.len(), 2);
}

#[test]
fn patch_with_geometry_and_property() {
    let b = binding(&["name"], "gid");
    let write = FeatureWrite {
        geometry: Some(point_geojson()),
        properties: vec![("name".to_owned(), AttrValue::String("z".to_owned()))],
    };
    let (sql, _params) = build_update(&b, &write, &FeatureId::I64(1), UpdateMode::Patch).unwrap();
    assert!(sql.starts_with("UPDATE \"public\".\"t\" SET \"geom\" = ST_Transform(ST_SetSRID"));
    assert!(sql.contains("\"name\" = $2::text"));
}

#[test]
fn delete_shape_by_id() {
    let b = binding(&["name"], "gid");
    let (sql, params) = build_delete(&b, &FeatureId::I64(42)).unwrap();
    assert_eq!(sql, "DELETE FROM \"public\".\"t\" WHERE \"gid\" = $1::bigint");
    assert_eq!(params, vec![SqlParam::Int(42)]);
}

#[test]
fn string_id_predicate_casts_text() {
    let b = binding(&["name"], "code");
    let (sql, params) = build_delete(&b, &FeatureId::String("abc".to_owned())).unwrap();
    assert_eq!(sql, "DELETE FROM \"public\".\"t\" WHERE \"code\" = $1::text");
    assert_eq!(params, vec![SqlParam::Text("abc".to_owned())]);
}

#[test]
fn inline_select_binding_not_writable() {
    let b = SourceBinding::new(
        SourceCollectionId::new("c"),
        "(SELECT id, geom FROM v)",
        "geom",
        "id",
        Vec::new(),
        CrsCode::new("EPSG:25832"),
    )
    .unwrap();
    assert!(build_delete(&b, &FeatureId::I64(1)).is_err());
}
