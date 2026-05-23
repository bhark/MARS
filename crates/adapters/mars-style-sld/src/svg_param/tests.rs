#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::ast::{self, ParameterValueSegment, ParameterValueType};

fn pv(name: &str, segments: Vec<ParameterValueSegment>) -> ParameterValueType {
    ParameterValueType {
        name: name.to_owned(),
        value: segments,
    }
}

#[test]
fn empty_body_is_empty_literal() {
    let p = pv("fill", vec![]);
    assert_eq!(parameter_value(&p), ParamValue::Literal(String::new()));
}

#[test]
fn bare_text_is_literal_verbatim() {
    let p = pv("fill", vec![ParameterValueSegment::Text("#ff0000".into())]);
    assert_eq!(parameter_value(&p), ParamValue::Literal("#ff0000".into()));
}

#[test]
fn single_literal_child_is_literal() {
    let p = pv("fill", vec![ParameterValueSegment::Literal("#00ff00".into())]);
    assert_eq!(parameter_value(&p), ParamValue::Literal("#00ff00".into()));
}

#[test]
fn single_property_child_is_property() {
    let p = pv("fill", vec![ParameterValueSegment::PropertyName("colour".into())]);
    assert_eq!(parameter_value(&p), ParamValue::Property("colour".into()));
}

#[test]
fn whitespace_around_single_property_stays_property() {
    let p = pv(
        "fill",
        vec![
            ParameterValueSegment::Text("\n  ".into()),
            ParameterValueSegment::PropertyName("attr".into()),
            ParameterValueSegment::Text("\n".into()),
        ],
    );
    assert_eq!(parameter_value(&p), ParamValue::Property("attr".into()));
}

#[test]
fn whitespace_around_single_literal_stays_literal() {
    let p = pv(
        "fill",
        vec![
            ParameterValueSegment::Text("  ".into()),
            ParameterValueSegment::Literal("#abc".into()),
            ParameterValueSegment::Text("  ".into()),
        ],
    );
    assert_eq!(parameter_value(&p), ParamValue::Literal("#abc".into()));
}

#[test]
fn two_segment_mixed_preserves_order() {
    let p = pv(
        "label",
        vec![
            ParameterValueSegment::Text("hello ".into()),
            ParameterValueSegment::PropertyName("NAME".into()),
        ],
    );
    assert_eq!(
        parameter_value(&p),
        ParamValue::Mixed(vec![Segment::Text("hello ".into()), Segment::Property("NAME".into())]),
    );
}

#[test]
fn three_segment_mixed_preserves_order() {
    let p = pv(
        "label",
        vec![
            ParameterValueSegment::Text("[".into()),
            ParameterValueSegment::PropertyName("k".into()),
            ParameterValueSegment::Text("]".into()),
        ],
    );
    assert_eq!(
        parameter_value(&p),
        ParamValue::Mixed(vec![
            Segment::Text("[".into()),
            Segment::Property("k".into()),
            Segment::Text("]".into()),
        ]),
    );
}

#[test]
fn non_whitespace_text_with_property_is_mixed() {
    // surrounding text isn't pure whitespace -> Mixed, not Property.
    let p = pv(
        "label",
        vec![
            ParameterValueSegment::Text("prefix-".into()),
            ParameterValueSegment::PropertyName("k".into()),
        ],
    );
    assert_eq!(
        parameter_value(&p),
        ParamValue::Mixed(vec![Segment::Text("prefix-".into()), Segment::Property("k".into())]),
    );
}

#[test]
fn multiple_property_children_are_mixed() {
    let p = pv(
        "label",
        vec![
            ParameterValueSegment::PropertyName("a".into()),
            ParameterValueSegment::Text(" ".into()),
            ParameterValueSegment::PropertyName("b".into()),
        ],
    );
    assert_eq!(
        parameter_value(&p),
        ParamValue::Mixed(vec![
            Segment::Property("a".into()),
            Segment::Text(" ".into()),
            Segment::Property("b".into()),
        ]),
    );
}

#[test]
fn unknown_single_child_collapses_to_mixed_other() {
    let p = pv("fill", vec![ParameterValueSegment::Other]);
    assert_eq!(parameter_value(&p), ParamValue::Mixed(vec![Segment::Other]));
}

#[test]
fn as_literal_str_extracts_literal_body() {
    let lit = ParamValue::Literal("#ff0000".into());
    assert_eq!(lit.as_literal_str(), Some("#ff0000"));

    let prop = ParamValue::Property("k".into());
    assert_eq!(prop.as_literal_str(), None);

    let mixed = ParamValue::Mixed(vec![Segment::Text("x".into())]);
    assert_eq!(mixed.as_literal_str(), None);
}

#[test]
fn parses_through_full_ast_path() {
    // end-to-end: real xml -> ast -> svg_param. confirms the AST -> ParamValue
    // pipeline holds for both pure-text and single-element-child shapes.
    let xml = r#"<?xml version="1.0"?>
        <StyledLayerDescriptor version="1.1.0"
            xmlns="http://www.opengis.net/sld"
            xmlns:ogc="http://www.opengis.net/ogc"
            xmlns:se="http://www.opengis.net/se">
          <NamedLayer>
            <UserStyle>
              <FeatureTypeStyle>
                <Rule>
                  <PolygonSymbolizer>
                    <Fill>
                      <se:SvgParameter name="fill">#112233</se:SvgParameter>
                      <se:SvgParameter name="fill-opacity"><ogc:PropertyName>alpha</ogc:PropertyName></se:SvgParameter>
                    </Fill>
                  </PolygonSymbolizer>
                </Rule>
              </FeatureTypeStyle>
            </UserStyle>
          </NamedLayer>
        </StyledLayerDescriptor>"#;
    let ast = ast::parse_ast(xml).unwrap();
    let layer = &ast.layers[0];
    let ast::Layer::NamedLayer(nl) = layer else {
        panic!("expected NamedLayer");
    };
    let ast::LayerStyle::UserStyle(us) = &nl.styles[0] else {
        panic!("expected UserStyle");
    };
    let ast::FeatureTypeStyleKind::FeatureTypeStyle(fts) = &us.feature_type_styles[0] else {
        panic!("expected FeatureTypeStyle");
    };
    let ast::Symbolizer::Polygon(poly) = &fts.rules[0].symbolizers[0] else {
        panic!("expected PolygonSymbolizer");
    };
    let fill = poly.fill.as_ref().unwrap();
    assert_eq!(fill.parameters.len(), 2);

    let p_fill = parameter_value(&fill.parameters[0]);
    assert_eq!(p_fill, ParamValue::Literal("#112233".into()));

    let p_alpha = parameter_value(&fill.parameters[1]);
    assert_eq!(p_alpha, ParamValue::Property("alpha".into()));
}
