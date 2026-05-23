#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

// helper: a literal solid fill, the common shape across the existing tests.
fn solid(c: Colour) -> FillSpec {
    FillSpec::Literal(FillPaint::Solid(c))
}

fn solid_literal(s: &Style) -> &FillPaint {
    s.fill
        .as_ref()
        .and_then(FillSpec::as_literal)
        .expect("style.fill is a literal FillPaint")
}

#[test]
fn default_style_is_empty() {
    let s = Style::default();
    assert!(s.fill.is_none());
    assert!(s.stroke.is_none());
}

#[test]
fn polygon_style_from_spec_example_round_trips() {
    // bare-hex fill must deserialise as Solid (wire-format symmetry).
    let yaml = "fill: '#fafafa'\nstroke: '#b4b4b4'\nstroke_width: 0.6\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(matches!(solid_literal(&s), FillPaint::Solid(c) if *c == Colour::rgba(0xfa, 0xfa, 0xfa, 0xff)));
    assert_eq!(s.stroke.unwrap(), Colour::rgba(0xb4, 0xb4, 0xb4, 0xff));
    // bare f32 wire form lands in ScaledSize::from_px.
    assert_eq!(s.stroke_width.unwrap(), ScaledSize::from_px(0.6));
}

#[test]
fn style_with_marker_roundtrip() {
    let yaml = "stroke: '#000000'\nstroke_width: 1.0\nfill: '#ff0000'\nmarker:\n  kind: pin\n  size: 10.0\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(matches!(solid_literal(&s), FillPaint::Solid(c) if *c == Colour::rgba(0xff, 0, 0, 0xff)));
    let m = s.marker.expect("marker present");
    assert_eq!(m.shape, MarkerShape::Pin);
    assert!((m.size.base_px - 10.0).abs() < f32::EPSILON);
}

#[test]
fn style_opacity_offset_gap_default_to_none() {
    let s = Style::default();
    assert!(s.opacity.is_none());
    assert!(s.stroke_offset_px.is_none());
    assert!(s.stroke_gap.is_none());
}

#[test]
fn style_opacity_offset_gap_roundtrip_yaml() {
    let yaml = "stroke: '#000000'\nstroke_width: 1.0\nopacity: 0.5\nstroke_offset_px: 2.0\nstroke_gap:\n  interval_px: 12.0\n  initial_px: 3.0\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert!((s.opacity.unwrap() - 0.5).abs() < f32::EPSILON);
    assert!((s.stroke_offset_px.unwrap() - 2.0).abs() < f32::EPSILON);
    let g = s.stroke_gap.unwrap();
    assert!((g.interval_px - 12.0).abs() < f32::EPSILON);
    assert!((g.initial_px - 3.0).abs() < f32::EPSILON);
}

#[test]
fn style_dashoffset_and_dash_colors_default_to_none() {
    let s = Style::default();
    assert!(s.stroke_dashoffset_px.is_none());
    assert!(s.stroke_dash_colors.is_none());
    let r = s.resolve(0);
    assert!(r.stroke_dashoffset_px.is_none());
    assert!(r.stroke_dash_colors.is_none());
}

#[test]
fn style_dashoffset_round_trips_and_resolves_through() {
    let yaml = "stroke: '#000000'\nstroke_width: 1.0\nstroke_dasharray: [4, 4]\nstroke_dashoffset_px: 2.0\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert!((s.stroke_dashoffset_px.unwrap() - 2.0).abs() < f32::EPSILON);
    let r = s.resolve(0);
    assert!((r.stroke_dashoffset_px.unwrap() - 2.0).abs() < f32::EPSILON);
}

#[test]
fn style_dash_colors_round_trips_and_resolves_through() {
    let yaml =
        "stroke: '#000000'\nstroke_width: 1.0\nstroke_dasharray: [8, 8]\nstroke_dash_colors: ['#ff0000', '#0000ff']\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    let cs = s.stroke_dash_colors.as_ref().unwrap();
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0], Colour::rgba(0xff, 0, 0, 0xff));
    assert_eq!(cs[1], Colour::rgba(0, 0, 0xff, 0xff));
    let r = s.resolve(0);
    assert_eq!(r.stroke_dash_colors.unwrap().len(), 2);
}

#[test]
fn style_blend_mode_defaults_to_none_and_round_trips() {
    let s = Style::default();
    assert!(s.blend_mode.is_none());

    let yaml = "blend_mode: multiply\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(s.blend_mode, Some(BlendMode::Multiply));

    // resolve passes blend_mode through unchanged.
    let r = s.resolve(1000);
    assert_eq!(r.blend_mode, Some(BlendMode::Multiply));
}

#[test]
fn style_geom_transform_defaults_to_none() {
    let s: Style = serde_yaml_ng::from_str("stroke: '#000000'\n").unwrap();
    assert!(s.geom_transform.is_none());
}

#[test]
fn style_with_geom_transform_round_trips() {
    let yaml = "stroke: '#000000'\ngeom_transform: vertices\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(s.geom_transform, Some(GeomTransform::Vertices));
    let out = serde_yaml_ng::to_string(&s).unwrap();
    assert!(out.contains("geom_transform: vertices"));
}

#[test]
fn style_resolve_collapses_stroke_width_against_denom() {
    let s = Style {
        stroke: Some(Colour::rgba(0, 0, 0, 0xff)),
        stroke_width: Some(ScaledSize {
            base_px: 10.0,
            min_px: Some(2.0),
            max_px: Some(20.0),
            ref_denom: Some(50_000),
            attribute: None,
        }),
        ..Default::default()
    };
    // at half the ref denom: 2x scaling, clamped at max_px=20.
    let r = s.resolve(25_000);
    assert!((r.stroke_width.unwrap() - 20.0).abs() < f32::EPSILON);
    // at 2x: half size, no clamp (5.0).
    let r = s.resolve(100_000);
    assert!((r.stroke_width.unwrap() - 5.0).abs() < f32::EPSILON);
    // far out: clamped to min_px=2.
    let r = s.resolve(2_000_000);
    assert!((r.stroke_width.unwrap() - 2.0).abs() < f32::EPSILON);
}

#[test]
fn style_resolve_passes_through_non_size_fields_unchanged() {
    let s = Style {
        fill: Some(solid(Colour::rgba(0xff, 0, 0, 0xff))),
        stroke: Some(Colour::rgba(0, 0xff, 0, 0xff)),
        stroke_width: Some(ScaledSize::from_px(1.5)),
        stroke_dasharray: Some(vec![4.0, 2.0]),
        opacity: Some(0.5),
        ..Default::default()
    };
    let r = s.resolve(50_000);
    let lit = r.fill.as_ref().and_then(FillSpec::as_literal).expect("literal fill");
    assert!(matches!(lit, FillPaint::Solid(c) if *c == Colour::rgba(0xff, 0, 0, 0xff)));
    assert_eq!(r.stroke.unwrap(), Colour::rgba(0, 0xff, 0, 0xff));
    assert_eq!(r.stroke_dasharray.as_deref(), Some(&[4.0, 2.0][..]));
    assert!((r.opacity.unwrap() - 0.5).abs() < f32::EPSILON);
    assert!((r.stroke_width.unwrap() - 1.5).abs() < f32::EPSILON);
}

#[test]
fn style_resolve_marker_size_collapses() {
    let s = Style {
        fill: Some(solid(Colour::rgba(0, 0, 0, 0xff))),
        marker: Some(MarkerSymbol {
            shape: MarkerShape::Circle,
            size: ScaledSize {
                base_px: 8.0,
                min_px: None,
                max_px: None,
                ref_denom: Some(50_000),
                attribute: None,
            },
            angle: None,
        }),
        ..Default::default()
    };
    let r = s.resolve(25_000);
    let m = r.marker.expect("marker resolved");
    assert!((m.size - 16.0).abs() < f32::EPSILON);
    assert_eq!(m.shape, MarkerShape::Circle);
}

#[test]
fn fill_spec_literal_solid_round_trips_as_bare_hex() {
    // untagged FillSpec must serialise the literal arm using the inner
    // FillPaint shape, so existing wire form (a bare hex string) stays
    // byte-identical now that Style.fill is Option<FillSpec>.
    let red = Colour::rgba(0xff, 0, 0, 0xff);
    let lit = FillSpec::Literal(FillPaint::Solid(red));
    let json = serde_json::to_string(&lit).unwrap();
    assert_eq!(json, serde_json::to_string(&FillPaint::Solid(red)).unwrap());
    assert_eq!(json, "\"#ff0000\"");
    let back: FillSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, lit);
}

#[test]
fn fill_spec_literal_hatch_round_trips_as_tagged_map() {
    let hatch = FillPaint::Hatch {
        spacing: 4.0,
        angle_deg: 45.0,
        line_width: 0.5,
        colour: Colour::rgb(0, 0, 0),
    };
    let lit = FillSpec::Literal(hatch.clone());
    let json = serde_json::to_string(&lit).unwrap();
    assert_eq!(json, serde_json::to_string(&hatch).unwrap());
    let back: FillSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, lit);
}

#[test]
fn fill_spec_computed_round_trips_as_value_expr() {
    use mars_expr::{Literal as ExprLiteral, ValueExpr};
    // untagged round-trip: a ValueExpr serialises with its own tag and
    // deserialises straight back into FillSpec::Computed.
    let expr = ValueExpr::Literal(ExprLiteral::String("#abcdef".into()));
    let spec = FillSpec::Computed(expr.clone());
    let json = serde_json::to_string(&spec).unwrap();
    assert_eq!(json, serde_json::to_string(&expr).unwrap());
    let back: FillSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, spec);
}

#[test]
fn style_with_computed_fill_round_trips() {
    use mars_expr::{Literal as ExprLiteral, ValueExpr};
    // yaml authoring path: fill is a ValueExpr map. style deserialises with
    // Computed and serialising back emits the same shape.
    let yaml = "fill:\n  Ident: pop\n";
    let s: Style = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(matches!(
        &s.fill,
        Some(FillSpec::Computed(ValueExpr::Ident(name))) if name == "pop"
    ));
    let json = serde_json::to_string(&s.fill.clone().unwrap()).unwrap();
    assert_eq!(json, serde_json::to_string(&ValueExpr::Ident("pop".into())).unwrap());
    // literal solid still wins the untagged race for `fill: '#ff0000'`.
    let s: Style = serde_yaml_ng::from_str("fill: '#ff0000'\n").unwrap();
    assert!(matches!(
        &s.fill,
        Some(FillSpec::Literal(FillPaint::Solid(c))) if *c == Colour::rgba(0xff, 0, 0, 0xff)
    ));
    let _ = ExprLiteral::Null;
}
