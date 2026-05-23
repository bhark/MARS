#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn empty_document_yields_no_user_styles() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld" version="1.0.0"/>"#;
    let out = parse_sld(xml).unwrap();
    assert!(out.user_styles.is_empty());
    assert!(out.warnings.is_empty());
}

#[test]
fn named_style_reference_warns_and_skips() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld" version="1.0.0">
  <NamedLayer>
    <Name>roads</Name>
    <NamedStyle><Name>default</Name></NamedStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;
    let out = parse_sld(xml).unwrap();
    assert!(out.user_styles.is_empty());
    assert!(out.warnings.iter().any(|w| w.kind == "named-style-reference-dropped"));
}

#[test]
fn malformed_xml_errors() {
    let xml = "<<not xml>>";
    assert!(parse_sld(xml).is_err());
}
