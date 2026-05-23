#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

const MINIMAL_1_0: &str = include_str!("fixtures/minimal_1_0.sld");
const MINIMAL_1_1: &str = include_str!("fixtures/minimal_1_1.sld");

fn first_polygon_fill_param(ast: &SldAst) -> &ParameterValueType {
    let layer = ast.layers.first().unwrap();
    let Layer::NamedLayer(nl) = layer else {
        panic!("expected NamedLayer");
    };
    let LayerStyle::UserStyle(us) = nl.styles.first().unwrap() else {
        panic!("expected UserStyle");
    };
    let FeatureTypeStyleKind::FeatureTypeStyle(fts) = us.feature_type_styles.first().unwrap() else {
        panic!("expected FeatureTypeStyle");
    };
    let rule = fts.rules.first().unwrap();
    let Symbolizer::Polygon(poly) = rule.symbolizers.first().unwrap() else {
        panic!("expected PolygonSymbolizer");
    };
    poly.fill.as_ref().unwrap().parameters.first().unwrap()
}

fn first_text_segment(p: &ParameterValueType) -> &str {
    for seg in &p.value {
        if let ParameterValueSegment::Text(t) = seg {
            return t.as_str();
        }
    }
    panic!("no text segment in parameter value");
}

#[test]
fn parses_minimal_1_0() {
    let ast = parse_ast(MINIMAL_1_0).unwrap();
    assert_eq!(ast.version.as_deref(), Some("1.0.0"));
    let p = first_polygon_fill_param(&ast);
    assert_eq!(p.name, "fill");
    assert!(first_text_segment(p).contains("#ff0000"));
}

#[test]
fn parses_minimal_1_1() {
    let ast = parse_ast(MINIMAL_1_1).unwrap();
    assert_eq!(ast.version.as_deref(), Some("1.1.0"));
    let p = first_polygon_fill_param(&ast);
    assert_eq!(p.name, "fill");
    assert!(first_text_segment(p).contains("#ff0000"));
}

#[test]
fn parses_property_is_equal_to_filter() {
    let xml = r#"<Filter xmlns="http://www.opengis.net/ogc">
        <PropertyIsEqualTo>
            <PropertyName>k</PropertyName>
            <Literal>v</Literal>
        </PropertyIsEqualTo>
    </Filter>"#;
    let normalised = strip_prefixes(xml).unwrap();
    let f: Filter = quick_xml::de::from_str(&normalised).unwrap();
    let FilterExpr::PropertyIsEqualTo(cmp) = f.expr else {
        panic!("expected PropertyIsEqualTo");
    };
    assert_eq!(cmp.operands.len(), 2);
    let FilterOperand::PropertyName(name) = &cmp.operands[0] else {
        panic!("expected PropertyName operand");
    };
    assert_eq!(name, "k");
    let FilterOperand::Literal(lit) = &cmp.operands[1] else {
        panic!("expected Literal operand");
    };
    assert_eq!(lit, "v");
}

#[test]
fn parses_mixed_label() {
    let xml = r#"<?xml version="1.0"?>
        <StyledLayerDescriptor version="1.1.0"
            xmlns="http://www.opengis.net/sld"
            xmlns:ogc="http://www.opengis.net/ogc">
          <NamedLayer>
            <UserStyle>
              <FeatureTypeStyle>
                <Rule>
                  <TextSymbolizer>
                    <Label><ogc:Literal>foo </ogc:Literal><ogc:PropertyName>NAME</ogc:PropertyName></Label>
                  </TextSymbolizer>
                </Rule>
              </FeatureTypeStyle>
            </UserStyle>
          </NamedLayer>
        </StyledLayerDescriptor>"#;
    let ast = parse_ast(xml).unwrap();
    let Layer::NamedLayer(nl) = &ast.layers[0] else {
        panic!("expected NamedLayer");
    };
    let LayerStyle::UserStyle(us) = &nl.styles[0] else {
        panic!("expected UserStyle");
    };
    let FeatureTypeStyleKind::FeatureTypeStyle(fts) = &us.feature_type_styles[0] else {
        panic!("expected FeatureTypeStyle");
    };
    let Symbolizer::Text(text) = &fts.rules[0].symbolizers[0] else {
        panic!("expected TextSymbolizer");
    };
    let segs = &text.label.as_ref().unwrap().segments;
    assert_eq!(segs.len(), 2);
    let LabelSegment::Literal(lit) = &segs[0] else {
        panic!("expected Literal segment");
    };
    assert_eq!(lit, "foo ");
    let LabelSegment::PropertyName(pn) = &segs[1] else {
        panic!("expected PropertyName segment");
    };
    assert_eq!(pn, "NAME");
}

#[test]
fn parses_external_graphic_href() {
    let xml = r#"<ExternalGraphic xmlns="http://www.opengis.net/sld"
        xmlns:xlink="http://www.w3.org/1999/xlink">
        <OnlineResource xlink:type="simple" xlink:href="ttf://Sans#65"/>
        <Format>image/svg+xml</Format>
    </ExternalGraphic>"#;
    let normalised = strip_prefixes(xml).unwrap();
    let eg: ExternalGraphic = quick_xml::de::from_str(&normalised).unwrap();
    let res = eg.online_resource.unwrap();
    assert_eq!(res.href.as_deref(), Some("ttf://Sans#65"));
    assert_eq!(eg.format.as_deref(), Some("image/svg+xml"));
}

#[test]
fn parses_min_max_scale_denom() {
    let xml = r#"<Rule xmlns="http://www.opengis.net/sld">
        <MinScaleDenominator>1000</MinScaleDenominator>
        <MaxScaleDenominator>50000</MaxScaleDenominator>
        <PointSymbolizer/>
    </Rule>"#;
    let normalised = strip_prefixes(xml).unwrap();
    let r: Rule = quick_xml::de::from_str(&normalised).unwrap();
    assert_eq!(r.min_scale_denominator.as_deref(), Some("1000"));
    assert_eq!(r.max_scale_denominator.as_deref(), Some("50000"));
}

#[test]
fn version_attribute_captured() {
    let ast = parse_ast(MINIMAL_1_1).unwrap();
    assert_eq!(ast.version.as_deref(), Some("1.1.0"));
}
