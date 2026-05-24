#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_style_sld::parse_sld;

use crate::cue::{FlattenOptions, flatten_layers, has_unsupported, package_name_from, render, slugify};

const MIN_POLY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
    xmlns="http://www.opengis.net/sld"
    xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>buildings</Name>
    <UserStyle>
      <Name>default</Name>
      <FeatureTypeStyle>
        <Rule>
          <Name>fill_red</Name>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#ff0000</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

const TWO_LAYER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld" xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>roads</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <LineSymbolizer>
            <Stroke>
              <CssParameter name="stroke">#000000</CssParameter>
              <CssParameter name="stroke-width">2</CssParameter>
            </Stroke>
          </LineSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
  <NamedLayer>
    <Name>buildings</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#aaaaaa</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

const WITH_FILTER_AND_SCALE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld" xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>parcels</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <Name>residential_close</Name>
          <Filter>
            <PropertyIsEqualTo>
              <PropertyName>category</PropertyName>
              <Literal>residential</Literal>
            </PropertyIsEqualTo>
          </Filter>
          <MinScaleDenominator>0</MinScaleDenominator>
          <MaxScaleDenominator>50000</MaxScaleDenominator>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#cccccc</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

const UNSUPPORTED_RASTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>dem</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <RasterSymbolizer>
            <ShadedRelief/>
          </RasterSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

#[test]
fn slugify_makes_valid_cue_identifier() {
    assert_eq!(slugify("Hello World"), "hello_world");
    assert_eq!(slugify("foo.bar-baz"), "foo_bar_baz");
    assert_eq!(slugify(""), "");
}

#[test]
fn package_name_from_falls_back_for_empty_or_digit_lead() {
    assert_eq!(package_name_from("buildings"), "buildings");
    assert_eq!(package_name_from(""), "sld");
    assert_eq!(package_name_from("123abc"), "sld");
    assert_eq!(package_name_from("My.Style"), "my_style");
}

#[test]
fn flatten_polygon_yields_one_layer_one_class() {
    let import = parse_sld(MIN_POLY).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    assert_eq!(layers.len(), 1);
    let layer = &layers[0];
    assert_eq!(layer.name.as_str(), "buildings");
    assert_eq!(layer.kind, "polygon");
    assert_eq!(layer.classes.len(), 1);
    assert_eq!(layer.classes[0].name, "fill_red");
}

#[test]
fn flatten_uses_class_style_passes() {
    let import = parse_sld(MIN_POLY).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    let class = &layers[0].classes[0];
    match &class.style {
        mars_config::ClassStyle::Passes { passes } => assert_eq!(passes.len(), 1),
        _ => panic!("expected ClassStyle::Passes"),
    }
}

#[test]
fn flatten_two_layers_kept_in_document_order() {
    let import = parse_sld(TWO_LAYER).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["roads", "buildings"]);
    assert_eq!(layers[0].kind, "line");
    assert_eq!(layers[1].kind, "polygon");
}

#[test]
fn flatten_include_layer_filter_drops_unmatched() {
    let import = parse_sld(TWO_LAYER).unwrap();
    let opts = FlattenOptions {
        include_layers: vec!["BUILDINGS".into()],
    };
    let layers = flatten_layers(&import, &opts);
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].name.as_str(), "buildings");
}

#[test]
fn flatten_filter_and_scale_lower_onto_class() {
    let import = parse_sld(WITH_FILTER_AND_SCALE).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    let class = &layers[0].classes[0];
    assert_eq!(class.name, "residential_close");
    assert_eq!(class.when.as_deref(), Some("category = 'residential'"));
    let scale = class.scale.as_ref().unwrap();
    assert_eq!(scale.min, Some(0));
    assert_eq!(scale.max, Some(50_000));
}

#[test]
fn render_emits_package_header_and_layers_block() {
    let import = parse_sld(MIN_POLY).unwrap();
    let out = render(&import, "test_pkg", &FlattenOptions::default());
    assert!(out.starts_with("// Generated by mars-import-sld\n"), "{out}");
    assert!(out.contains("package test_pkg\n"));
    assert!(out.contains("layers: ["));
    assert!(out.contains("name: \"buildings\""));
    assert!(out.contains("type: \"polygon\""));
}

#[test]
fn render_includes_warnings_as_comments() {
    let import = parse_sld(UNSUPPORTED_RASTER).unwrap();
    let out = render(&import, "test_pkg", &FlattenOptions::default());
    assert!(out.contains("SLD import warnings:"), "{out}");
    assert!(out.contains("raster-shaded-relief-dropped"));
}

#[test]
fn has_unsupported_is_true_for_raster_unsupported_child() {
    let import = parse_sld(UNSUPPORTED_RASTER).unwrap();
    assert!(has_unsupported(&import));
}

#[test]
fn has_unsupported_is_false_for_clean_polygon() {
    let import = parse_sld(MIN_POLY).unwrap();
    assert!(!has_unsupported(&import));
}

#[test]
fn missing_layer_name_synthesises_unnamed_id() {
    const NO_NAME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule>
          <PolygonSymbolizer>
            <Fill><CssParameter name="fill">#000</CssParameter></Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let import = parse_sld(NO_NAME).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    assert_eq!(layers.len(), 1);
    assert!(layers[0].name.as_str().starts_with("unnamed_layer_"));
}

#[test]
fn duplicate_layer_names_merge_into_one_layer() {
    const DUP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>same</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule><Name>a</Name><PolygonSymbolizer><Fill><CssParameter name="fill">#111</CssParameter></Fill></PolygonSymbolizer></Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
  <NamedLayer>
    <Name>same</Name>
    <UserStyle>
      <FeatureTypeStyle>
        <Rule><Name>b</Name><PolygonSymbolizer><Fill><CssParameter name="fill">#222</CssParameter></Fill></PolygonSymbolizer></Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let import = parse_sld(DUP).unwrap();
    let layers = flatten_layers(&import, &FlattenOptions::default());
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].classes.len(), 2);
    let names: Vec<&str> = layers[0].classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
}
