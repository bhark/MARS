#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn blend_mode_serializes_kebab_case() {
    let yaml = serde_yaml_ng::to_string(&BlendMode::SourceOver).unwrap();
    assert!(yaml.trim() == "source-over");
    let parsed: BlendMode = serde_yaml_ng::from_str("source-over").unwrap();
    assert_eq!(parsed, BlendMode::SourceOver);
}

#[test]
fn stroke_gap_initial_defaults_to_zero() {
    let g: StrokeGap = serde_yaml_ng::from_str("interval_px: 8.0\n").unwrap();
    assert!((g.interval_px - 8.0).abs() < f32::EPSILON);
    assert!(g.initial_px.abs() < f32::EPSILON);
    // unspecified angle_mode falls back to tangent
    assert_eq!(g.angle_mode, MarkerAngleMode::Tangent);
}

#[test]
fn marker_angle_mode_unit_variants_serialise_as_snake_case() {
    let yaml = serde_yaml_ng::to_string(&MarkerAngleMode::Tangent).unwrap();
    assert_eq!(yaml.trim(), "tangent");
    let yaml = serde_yaml_ng::to_string(&MarkerAngleMode::TangentReverse).unwrap();
    assert_eq!(yaml.trim(), "tangent_reverse");

    let parsed: MarkerAngleMode = serde_yaml_ng::from_str("tangent").unwrap();
    assert_eq!(parsed, MarkerAngleMode::Tangent);
    let parsed: MarkerAngleMode = serde_yaml_ng::from_str("tangent_reverse").unwrap();
    assert_eq!(parsed, MarkerAngleMode::TangentReverse);
}

#[test]
fn marker_angle_mode_static_variant_roundtrips() {
    let yaml = serde_yaml_ng::to_string(&MarkerAngleMode::Static(45.0)).unwrap();
    let parsed: MarkerAngleMode = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(parsed, MarkerAngleMode::Static(45.0));
}

#[test]
fn stroke_gap_with_explicit_angle_mode_roundtrips() {
    let g = StrokeGap {
        interval_px: 10.0,
        initial_px: 0.0,
        angle_mode: MarkerAngleMode::TangentReverse,
    };
    let yaml = serde_yaml_ng::to_string(&g).unwrap();
    let back: StrokeGap = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(back.angle_mode, MarkerAngleMode::TangentReverse);
}

#[test]
fn geom_transform_wire_form_is_snake_case() {
    for (variant, wire) in [
        (GeomTransform::Start, "start"),
        (GeomTransform::End, "end"),
        (GeomTransform::Vertices, "vertices"),
    ] {
        let out = serde_yaml_ng::to_string(&variant).unwrap();
        assert_eq!(out.trim(), wire);
        let back: GeomTransform = serde_yaml_ng::from_str(wire).unwrap();
        assert_eq!(back, variant);
    }
}
