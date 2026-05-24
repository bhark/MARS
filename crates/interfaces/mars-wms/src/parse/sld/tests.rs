#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;

#[test]
fn named_style_extracted() {
    let xml = r#"<?xml version="1.0"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld" version="1.0.0">
  <NamedLayer>
    <Name>roads</Name>
    <NamedStyle><Name>default</Name></NamedStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].layer.as_deref(), Some("roads"));
    assert_eq!(refs[0].style.as_deref(), Some("default"));
    assert!(!refs[0].has_inline_body);
}

#[test]
fn user_style_with_inline_body_flagged() {
    let xml = r#"<?xml version="1.0"?>
<StyledLayerDescriptor>
  <NamedLayer>
    <Name>roads</Name>
    <UserStyle>
      <Name>inline</Name>
      <FeatureTypeStyle><Rule><LineSymbolizer/></Rule></FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].style.as_deref(), Some("inline"));
    assert!(refs[0].has_inline_body);
}

#[test]
fn self_closing_feature_type_style_flags_inline_body() {
    let xml = r#"<StyledLayerDescriptor>
  <NamedLayer><Name>r</Name>
    <UserStyle><Name>n</Name><FeatureTypeStyle/></UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert!(refs[0].has_inline_body);
}

#[test]
fn user_style_name_only_is_bodyless() {
    let xml = r#"<StyledLayerDescriptor>
  <NamedLayer><Name>r</Name><UserStyle><Name>only</Name></UserStyle></NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].style.as_deref(), Some("only"));
    assert!(!refs[0].has_inline_body);
}

#[test]
fn multiple_layers_preserved_in_document_order() {
    let xml = r#"<StyledLayerDescriptor>
  <NamedLayer><Name>a</Name><NamedStyle><Name>a1</Name></NamedStyle></NamedLayer>
  <NamedLayer><Name>b</Name><NamedStyle><Name>b1</Name></NamedStyle></NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0].layer.as_deref(), Some("a"));
    assert_eq!(refs[0].style.as_deref(), Some("a1"));
    assert_eq!(refs[1].layer.as_deref(), Some("b"));
    assert_eq!(refs[1].style.as_deref(), Some("b1"));
}

#[test]
fn user_layer_recognised() {
    let xml = r#"<StyledLayerDescriptor>
  <UserLayer><Name>adhoc</Name><NamedStyle><Name>x</Name></NamedStyle></UserLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].layer.as_deref(), Some("adhoc"));
    assert_eq!(refs[0].style.as_deref(), Some("x"));
}

#[test]
fn namespace_prefixed_elements_match_local_name() {
    let xml = r#"<sld:StyledLayerDescriptor xmlns:sld="http://www.opengis.net/sld">
  <sld:NamedLayer><sld:Name>r</sld:Name>
    <sld:NamedStyle><sld:Name>d</sld:Name></sld:NamedStyle>
  </sld:NamedLayer>
</sld:StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].layer.as_deref(), Some("r"));
    assert_eq!(refs[0].style.as_deref(), Some("d"));
}

#[test]
fn malformed_xml_errors() {
    assert!(scan_style_refs("not-xml<<<").is_err());
}

#[test]
fn empty_document_yields_no_refs() {
    let xml = r#"<StyledLayerDescriptor/>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert!(refs.is_empty());
}

#[test]
fn layer_without_name_keeps_layer_field_none() {
    let xml = r#"<StyledLayerDescriptor>
  <NamedLayer><NamedStyle><Name>x</Name></NamedStyle></NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].layer, None);
    assert_eq!(refs[0].style.as_deref(), Some("x"));
}

#[test]
fn coverage_style_also_flags_inline_body() {
    let xml = r#"<StyledLayerDescriptor>
  <NamedLayer><Name>r</Name>
    <UserStyle><Name>n</Name><CoverageStyle/></UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let refs = scan_style_refs(xml).unwrap();
    assert!(refs[0].has_inline_body);
}
