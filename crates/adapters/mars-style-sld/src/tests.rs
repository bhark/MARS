#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::fs;
use std::path::{Path, PathBuf};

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

#[test]
fn user_layer_carries_layer_name() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor xmlns="http://www.opengis.net/sld" version="1.0.0">
  <UserLayer>
    <Name>adhoc</Name>
    <UserStyle>
      <Name>x</Name>
      <FeatureTypeStyle>
        <Rule>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#000000</CssParameter>
            </Fill>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </UserLayer>
</StyledLayerDescriptor>"#;
    let out = parse_sld(xml).unwrap();
    assert_eq!(out.user_styles[0].layer_name.as_deref(), Some("adhoc"));
}

#[test]
fn raster_symbolizer_lowers_to_raster_symbol() {
    let xml = include_str!("../tests/fixtures/raster_color_ramp.sld");
    let out = parse_sld(xml).unwrap();
    assert!(
        !out.warnings
            .iter()
            .any(|w| w.kind.starts_with("raster-") && w.kind.ends_with("-dropped")),
        "no raster child should be dropped: {:?}",
        out.warnings
    );
    let user_style = &out.user_styles[0];
    let rule = &user_style.feature_type_styles[0].rules[0];
    assert!(rule.passes.is_empty(), "raster rule has no geometry passes");
    assert!(rule.label.is_none());
    let raster = rule.raster.as_ref().expect("raster lowered");
    assert!((raster.opacity.unwrap() - 0.85).abs() < 1e-6);
    let cm = raster.color_map.as_ref().expect("color map present");
    assert_eq!(cm.stops.len(), 3);
    assert_eq!(cm.stops[0].value, 0.0);
    assert_eq!(cm.stops[2].value, 3000.0);
}

#[test]
fn unsupported_function_in_filter_errors_at_rule_level() {
    // function-in-filter is a strict-mode error per A4 contract; the rule
    // dispatcher propagates it. lenient demotion lives at the bin layer
    // (A10), not the library.
    let xml = include_str!("../tests/fixtures/unsupported_function.sld");
    let err = parse_sld(xml).unwrap_err();
    assert!(matches!(err, SldError::UnsupportedFunction { .. }));
}

// integration snapshot harness. each `*.sld` in tests/fixtures/ parses with
// `parse_sld`, serialises to pretty JSON, and compares against the paired
// `*.expected.json`. `MARS_SLD_UPDATE_FIXTURES=1` regenerates the snapshots
// instead of asserting; commit the resulting JSON.
#[test]
fn fixture_snapshots() {
    let fixtures_dir = fixtures_dir();
    let update = std::env::var("MARS_SLD_UPDATE_FIXTURES").is_ok();
    let mut failures: Vec<String> = Vec::new();
    let mut checked = 0usize;

    for entry in fs::read_dir(&fixtures_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("sld") {
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap().to_string();
        // raster + function fixtures don't snapshot a successful parse - they
        // assert behaviour in dedicated tests above.
        if name == "unsupported_function" {
            continue;
        }
        let xml = fs::read_to_string(&path).unwrap();
        let import = match parse_sld(&xml) {
            Ok(i) => i,
            Err(e) => {
                failures.push(format!("{name}: parse failed: {e}"));
                continue;
            }
        };
        let actual = serde_json::to_string_pretty(&import).unwrap() + "\n";
        let expected_path = path.with_extension("expected.json");

        checked += 1;
        if update {
            fs::write(&expected_path, &actual).unwrap();
            continue;
        }
        let expected = match fs::read_to_string(&expected_path) {
            Ok(s) => s,
            Err(_) => {
                failures.push(format!(
                    "{name}: missing {} - rerun with MARS_SLD_UPDATE_FIXTURES=1",
                    expected_path.display()
                ));
                continue;
            }
        };
        if expected != actual {
            failures.push(format!(
                "{name}: snapshot mismatch. rerun with MARS_SLD_UPDATE_FIXTURES=1 to refresh.\n--- expected\n{expected}\n--- actual\n{actual}"
            ));
        }
    }

    assert!(checked > 0, "no .sld fixtures found under {}", fixtures_dir.display());
    if !failures.is_empty() {
        panic!("snapshot failures:\n{}", failures.join("\n\n"));
    }
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}
