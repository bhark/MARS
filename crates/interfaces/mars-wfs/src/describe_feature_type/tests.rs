#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_config::Config;
use mars_types::{AttrSchema, AttrTypeHint, Bbox, BindingId, BindingMetadata, CrsCode, Manifest};

use super::{describe_feature_type_xsd, xsd_type_for};

fn cfg() -> Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces:
  wfs:
    enabled: true
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - { kind: postgis_table, from: poi, geometry_column: geom, attributes: [name, kind] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn binding_with_schemas(layer: &str, schemas: Vec<AttrSchema>) -> BindingMetadata {
    BindingMetadata {
        binding_id: BindingId::try_new(layer).unwrap(),
        source_table: layer.to_owned(),
        native_crs: CrsCode::new("EPSG:25832"),
        feature_count_total: 0,
        combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        levels: vec![],
        page_membership_sidecar: None,
        cycles_since_reconcile: 0,
        last_reconcile_at: None,
        attribute_schemas: schemas,
        feature_id_kind: mars_types::FeatureIdKind::I64,
    }
}

fn manifest_for(layer: &str, schemas: Vec<AttrSchema>) -> Manifest {
    let mut m = Manifest::empty(1, "t");
    m.bindings.push(binding_with_schemas(layer, schemas));
    m
}

#[test]
fn emits_schema_for_named_layer() {
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &["poi".to_string()]).unwrap();
    assert!(xsd.contains("xs:schema"));
    assert!(xsd.contains("name=\"poi\""));
    assert!(xsd.contains("name=\"poiType\""));
    assert!(xsd.contains("name=\"geometry\""));
    assert!(xsd.contains("name=\"name\""));
    assert!(xsd.contains("name=\"kind\""));
    // default config: no targetNamespace, no xmlns:ex on root, type stays bare.
    assert!(!xsd.contains("targetNamespace"));
    assert!(!xsd.contains("xmlns:ex"));
    assert!(xsd.contains(r#"type="poiType""#));
}

#[test]
fn configured_namespace_qualifies_element_type_and_root() {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces:
  wfs:
    enabled: true
    default_namespace:
      prefix: ex
      uri: "http://example.com/ex"
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: poi
    title: "POI"
    type: point
    sources:
      - { kind: postgis_table, from: poi, geometry_column: geom, attributes: [name, kind] }
"#;
    let cfg: Config = serde_yaml_ng::from_str(yaml).unwrap();
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg, &manifest, &["poi".to_string()]).unwrap();
    assert!(xsd.contains(r#"xmlns:ex="http://example.com/ex""#));
    assert!(xsd.contains(r#"targetNamespace="http://example.com/ex""#));
    // element type qualified; element name + complexType name stay bare locals.
    assert!(xsd.contains(r#"name="poi" type="ex:poiType""#));
    assert!(xsd.contains(r#"name="poiType""#));
}

#[test]
fn empty_list_describes_all_vector_layers() {
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &[]).unwrap();
    assert!(xsd.contains("name=\"poi\""));
}

#[test]
fn unknown_type_rejects() {
    let manifest = Manifest::empty(1, "t");
    let err = describe_feature_type_xsd(&cfg(), &manifest, &["nope".to_string()]).unwrap_err();
    assert!(matches!(err, crate::WfsError::UnknownTypeName { .. }));
}

#[test]
fn xsd_type_for_covers_every_hint() {
    assert_eq!(xsd_type_for(AttrTypeHint::Bool), "xs:boolean");
    assert_eq!(xsd_type_for(AttrTypeHint::Int), "xs:long");
    assert_eq!(xsd_type_for(AttrTypeHint::Float), "xs:double");
    assert_eq!(xsd_type_for(AttrTypeHint::String), "xs:string");
    assert_eq!(xsd_type_for(AttrTypeHint::Bytes), "xs:base64Binary");
    assert_eq!(xsd_type_for(AttrTypeHint::Timestamp), "xs:dateTime");
    assert_eq!(xsd_type_for(AttrTypeHint::Date), "xs:date");
    assert_eq!(xsd_type_for(AttrTypeHint::Uuid), "xs:string");
    assert_eq!(xsd_type_for(AttrTypeHint::Unknown), "xs:anyType");
}

#[test]
fn missing_manifest_metadata_falls_back_to_anytype_nullable() {
    // empty manifest -> every attr lacks a hint and renders as unknown.
    let manifest = Manifest::empty(1, "t");
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &["poi".to_string()]).unwrap();
    // `name` and `kind` both fall back; assert the typed shape.
    assert!(xsd.contains(r#"name="name" type="xs:anyType" minOccurs="0" nillable="true""#));
    assert!(xsd.contains(r#"name="kind" type="xs:anyType" minOccurs="0" nillable="true""#));
}

#[test]
fn typed_hints_flow_through_to_xsd() {
    let manifest = manifest_for(
        "poi",
        vec![
            AttrSchema {
                name: "name".to_owned(),
                type_hint: AttrTypeHint::String,
                nullable: false,
            },
            AttrSchema {
                name: "kind".to_owned(),
                type_hint: AttrTypeHint::Int,
                nullable: true,
            },
        ],
    );
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &["poi".to_string()]).unwrap();
    // non-null string: no minOccurs="0" / nillable.
    assert!(xsd.contains(r#"name="name" type="xs:string" maxOccurs="1""#));
    assert!(!xsd.contains(r#"name="name" type="xs:string" minOccurs="0""#));
    // nullable int: minOccurs + nillable present.
    assert!(xsd.contains(r#"name="kind" type="xs:long" minOccurs="0" nillable="true" maxOccurs="1""#));
}

#[test]
fn every_type_hint_renders_when_present() {
    // cover the full hint matrix with one synthetic layer per attribute name.
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces:
  wfs:
    enabled: true
reprojection:
  allowlist: [EPSG:25832]
layers:
  - name: all_types
    title: "All"
    type: point
    sources:
      - kind: postgis_table
        from: all_types
        geometry_column: geom
        attributes: [b, i, f, s, by, ts, d, u]
"#;
    let cfg: Config = serde_yaml_ng::from_str(yaml).unwrap();
    let manifest = manifest_for(
        "all_types",
        vec![
            AttrSchema {
                name: "b".into(),
                type_hint: AttrTypeHint::Bool,
                nullable: false,
            },
            AttrSchema {
                name: "i".into(),
                type_hint: AttrTypeHint::Int,
                nullable: false,
            },
            AttrSchema {
                name: "f".into(),
                type_hint: AttrTypeHint::Float,
                nullable: false,
            },
            AttrSchema {
                name: "s".into(),
                type_hint: AttrTypeHint::String,
                nullable: false,
            },
            AttrSchema {
                name: "by".into(),
                type_hint: AttrTypeHint::Bytes,
                nullable: false,
            },
            AttrSchema {
                name: "ts".into(),
                type_hint: AttrTypeHint::Timestamp,
                nullable: false,
            },
            AttrSchema {
                name: "d".into(),
                type_hint: AttrTypeHint::Date,
                nullable: false,
            },
            AttrSchema {
                name: "u".into(),
                type_hint: AttrTypeHint::Uuid,
                nullable: false,
            },
        ],
    );
    let xsd = describe_feature_type_xsd(&cfg, &manifest, &["all_types".to_string()]).unwrap();
    assert!(xsd.contains(r#"name="b" type="xs:boolean""#));
    assert!(xsd.contains(r#"name="i" type="xs:long""#));
    assert!(xsd.contains(r#"name="f" type="xs:double""#));
    assert!(xsd.contains(r#"name="s" type="xs:string""#));
    assert!(xsd.contains(r#"name="by" type="xs:base64Binary""#));
    assert!(xsd.contains(r#"name="ts" type="xs:dateTime""#));
    assert!(xsd.contains(r#"name="d" type="xs:date""#));
    assert!(xsd.contains(r#"name="u" type="xs:string""#));
}

#[test]
fn binding_dotted_id_is_recognised_for_layer() {
    // mirror the `<layer>.<idx>` naming that the v200 capabilities heuristic
    // accepts; ensures the lookup keeps working even when the compiler
    // appends a binding index.
    let manifest = {
        let mut m = Manifest::empty(1, "t");
        m.bindings.push(BindingMetadata {
            binding_id: BindingId::try_new("poi.0").unwrap(),
            source_table: "poi".to_owned(),
            native_crs: CrsCode::new("EPSG:25832"),
            feature_count_total: 0,
            combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
            levels: vec![],
            page_membership_sidecar: None,
            cycles_since_reconcile: 0,
            last_reconcile_at: None,
            attribute_schemas: vec![AttrSchema {
                name: "name".into(),
                type_hint: AttrTypeHint::String,
                nullable: false,
            }],
            feature_id_kind: mars_types::FeatureIdKind::I64,
        });
        m
    };
    let xsd = describe_feature_type_xsd(&cfg(), &manifest, &["poi".to_string()]).unwrap();
    assert!(xsd.contains(r#"name="name" type="xs:string""#));
}
