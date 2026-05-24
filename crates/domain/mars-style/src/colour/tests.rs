#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn colour_parses_rrggbb() {
    let c: Colour = "#fafafa".parse().unwrap();
    assert_eq!(c, Colour::rgba(0xfa, 0xfa, 0xfa, 0xff));
}

#[test]
fn colour_parses_rrggbbaa() {
    let c: Colour = "#01020380".parse().unwrap();
    assert_eq!(c, Colour::rgba(1, 2, 3, 0x80));
}

#[test]
fn colour_rejects_garbage() {
    assert!("fafafa".parse::<Colour>().is_err());
    assert!("#fafaf".parse::<Colour>().is_err());
    assert!("#zzzzzz".parse::<Colour>().is_err());
}

#[test]
fn colour_round_trip_serde() {
    let c = Colour::rgba(0xfa, 0xfa, 0xfa, 0xff);
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(json, "\"#fafafa\"");
    let back: Colour = serde_json::from_str(&json).unwrap();
    assert_eq!(c, back);
}

#[test]
fn colour_round_trip_with_alpha() {
    let c = Colour::rgba(1, 2, 3, 0x80);
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(json, "\"#01020380\"");
    let back: Colour = serde_json::from_str(&json).unwrap();
    assert_eq!(c, back);
}

#[test]
fn fill_paint_solid_yaml_roundtrip_bare_hex() {
    let yaml = "'#fafafa'\n";
    let fp: FillPaint = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(matches!(fp, FillPaint::Solid(c) if c == Colour::rgba(0xfa, 0xfa, 0xfa, 0xff)));
    let out = serde_yaml_ng::to_string(&fp).unwrap();
    assert_eq!(out.trim(), "'#fafafa'");
}

#[test]
fn fill_paint_solid_tagged_form_also_parses() {
    let yaml = "kind: solid\ncolour: '#010203'\n";
    let fp: FillPaint = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(matches!(fp, FillPaint::Solid(c) if c == Colour::rgba(1, 2, 3, 0xff)));
}

#[test]
fn fill_paint_hatch_yaml_roundtrip_tagged() {
    let yaml = "kind: hatch\nspacing: 4.0\nangle_deg: 45.0\nline_width: 0.5\ncolour: '#404040'\n";
    let fp: FillPaint = serde_yaml_ng::from_str(yaml).unwrap();
    match fp {
        FillPaint::Hatch {
            spacing,
            angle_deg,
            line_width,
            colour,
        } => {
            assert!((spacing - 4.0).abs() < f32::EPSILON);
            assert!((angle_deg - 45.0).abs() < f32::EPSILON);
            assert!((line_width - 0.5).abs() < f32::EPSILON);
            assert_eq!(colour, Colour::rgba(0x40, 0x40, 0x40, 0xff));
        }
        _ => panic!("expected hatch"),
    }
    let out = serde_yaml_ng::to_string(&fp).unwrap();
    assert!(out.contains("kind: hatch"));
    assert!(out.contains("spacing: 4.0"));
    assert!(out.contains("angle_deg: 45.0"));
    assert!(out.contains("line_width: 0.5"));
    assert!(out.contains("colour: '#404040'"));
}

#[test]
fn fill_paint_linear_gradient_yaml_roundtrip_tagged() {
    let yaml = "kind: linear_gradient\n\
                stops:\n  - offset: 0.0\n    colour: '#ff0000'\n  - offset: 1.0\n    colour: '#0000ff'\n\
                start: [0.0, 0.0]\nend: [1.0, 0.0]\n";
    let fp: FillPaint = serde_yaml_ng::from_str(yaml).unwrap();
    let FillPaint::LinearGradient { stops, start, end } = fp.clone() else {
        panic!("expected LinearGradient");
    };
    assert_eq!(stops.len(), 2);
    assert!((stops[0].offset - 0.0).abs() < f32::EPSILON);
    assert_eq!(stops[0].colour, Colour::rgba(0xff, 0, 0, 0xff));
    assert_eq!(stops[1].colour, Colour::rgba(0, 0, 0xff, 0xff));
    assert_eq!(start, [0.0, 0.0]);
    assert_eq!(end, [1.0, 0.0]);

    let out = serde_yaml_ng::to_string(&fp).unwrap();
    let back: FillPaint = serde_yaml_ng::from_str(&out).unwrap();
    assert_eq!(fp, back);
}

#[test]
fn fill_paint_radial_gradient_json_roundtrip_tagged() {
    let json = r##"{
        "kind": "radial_gradient",
        "stops": [
            {"offset": 0.0, "colour": "#ffffff"},
            {"offset": 1.0, "colour": "#000000"}
        ],
        "center": [0.5, 0.5],
        "radius": 0.5
    }"##;
    let fp: FillPaint = serde_json::from_str(json).unwrap();
    let FillPaint::RadialGradient { stops, center, radius } = fp.clone() else {
        panic!("expected RadialGradient");
    };
    assert_eq!(stops.len(), 2);
    assert_eq!(center, [0.5, 0.5]);
    assert!((radius - 0.5).abs() < f32::EPSILON);

    let out = serde_json::to_string(&fp).unwrap();
    let back: FillPaint = serde_json::from_str(&out).unwrap();
    assert_eq!(fp, back);
}

#[test]
fn fill_paint_image_yaml_roundtrip_tagged() {
    let yaml = "kind: image\nname: brick\n";
    let fp: FillPaint = serde_yaml_ng::from_str(yaml).unwrap();
    match &fp {
        FillPaint::Image { name } => assert_eq!(name, "brick"),
        _ => panic!("expected image"),
    }
    let out = serde_yaml_ng::to_string(&fp).unwrap();
    assert!(out.contains("kind: image"));
    assert!(out.contains("name: brick"));
}

#[test]
fn named_basic() {
    let c: Colour = "red".parse().unwrap();
    assert_eq!(c, Colour::rgb(0xff, 0, 0));
    let c: Colour = "steelblue".parse().unwrap();
    assert_eq!(c, Colour::rgb(70, 130, 180));
    let c: Colour = "rebeccapurple".parse().unwrap();
    assert_eq!(c, Colour::rgb(102, 51, 153));
}

#[test]
fn named_case_insensitive() {
    let lc: Colour = "red".parse().unwrap();
    let uc: Colour = "RED".parse().unwrap();
    let mc: Colour = "Red".parse().unwrap();
    let extra: Colour = "STEELBLUE".parse().unwrap();
    assert_eq!(lc, uc);
    assert_eq!(lc, mc);
    assert_eq!(extra, Colour::rgb(70, 130, 180));
}

#[test]
fn named_transparent() {
    let c: Colour = "transparent".parse().unwrap();
    assert_eq!(c, Colour::rgba(0, 0, 0, 0));
}

#[test]
fn named_unknown_rejected() {
    assert!("notacolour".parse::<Colour>().is_err());
    // overly long input still rejects rather than crashing the buffer.
    let long: String = "a".repeat(64);
    assert!(long.parse::<Colour>().is_err());
}

#[test]
fn rgb_integer_components() {
    let c: Colour = "rgb(10, 20, 30)".parse().unwrap();
    assert_eq!(c, Colour::rgba(10, 20, 30, 0xff));
}

#[test]
fn rgb_whitespace_tolerant() {
    let c: Colour = "rgb( 10 , 20 , 30 )".parse().unwrap();
    assert_eq!(c, Colour::rgba(10, 20, 30, 0xff));
    let c: Colour = "  rgb(1,2,3)  ".parse().unwrap();
    assert_eq!(c, Colour::rgba(1, 2, 3, 0xff));
}

#[test]
fn rgb_case_insensitive_fn() {
    let c: Colour = "RGB(255, 0, 0)".parse().unwrap();
    assert_eq!(c, Colour::rgb(0xff, 0, 0));
    let c: Colour = "Rgb(0, 255, 0)".parse().unwrap();
    assert_eq!(c, Colour::rgb(0, 0xff, 0));
}

#[test]
fn rgb_percentages() {
    let c: Colour = "rgb(0%, 50%, 100%)".parse().unwrap();
    assert_eq!(c.r, 0);
    assert_eq!(c.b, 255);
    // 50% -> round(127.5) -> 128
    assert_eq!(c.g, 128);
}

#[test]
fn rgba_with_alpha() {
    let c: Colour = "rgba(10, 20, 30, 0.5)".parse().unwrap();
    assert_eq!(c.r, 10);
    assert_eq!(c.g, 20);
    assert_eq!(c.b, 30);
    // 0.5 * 255 = 127.5 -> 128
    assert_eq!(c.a, 128);

    let c: Colour = "rgba(255, 255, 255, 1)".parse().unwrap();
    assert_eq!(c.a, 0xff);

    let c: Colour = "rgba(0, 0, 0, 0)".parse().unwrap();
    assert_eq!(c.a, 0);
}

#[test]
fn rgb_rejects_out_of_range() {
    assert!("rgb(256, 0, 0)".parse::<Colour>().is_err());
    assert!("rgb(-1, 0, 0)".parse::<Colour>().is_err());
    assert!("rgb(0, 0)".parse::<Colour>().is_err());
    assert!("rgb(0, 0, 0, 0)".parse::<Colour>().is_err());
    assert!("rgba(0, 0, 0)".parse::<Colour>().is_err());
    assert!("rgba(0, 0, 0, 1.5)".parse::<Colour>().is_err());
    assert!("rgb(101%, 0%, 0%)".parse::<Colour>().is_err());
}

#[test]
fn hsl_primaries() {
    // red
    let c: Colour = "hsl(0, 100%, 50%)".parse().unwrap();
    assert_eq!(c, Colour::rgb(255, 0, 0));
    // green
    let c: Colour = "hsl(120, 100%, 50%)".parse().unwrap();
    assert_eq!(c, Colour::rgb(0, 255, 0));
    // blue
    let c: Colour = "hsl(240, 100%, 50%)".parse().unwrap();
    assert_eq!(c, Colour::rgb(0, 0, 255));
}

#[test]
fn hsl_grayscale() {
    // l=0 -> black, l=100 -> white
    let c: Colour = "hsl(0, 0%, 0%)".parse().unwrap();
    assert_eq!(c, Colour::rgb(0, 0, 0));
    let c: Colour = "hsl(0, 0%, 100%)".parse().unwrap();
    assert_eq!(c, Colour::rgb(255, 255, 255));
    // s=0 -> grayscale regardless of hue
    let c: Colour = "hsl(180, 0%, 50%)".parse().unwrap();
    assert!(c.r == c.g && c.g == c.b);
}

#[test]
fn hsla_with_alpha() {
    let c: Colour = "hsla(0, 100%, 50%, 0.5)".parse().unwrap();
    assert_eq!(c.r, 255);
    assert_eq!(c.g, 0);
    assert_eq!(c.b, 0);
    assert_eq!(c.a, 128);
}

#[test]
fn hsl_hue_normalisation() {
    // 360 wraps to 0
    let c0: Colour = "hsl(0, 100%, 50%)".parse().unwrap();
    let c360: Colour = "hsl(360, 100%, 50%)".parse().unwrap();
    let c720: Colour = "hsl(720, 100%, 50%)".parse().unwrap();
    let cneg: Colour = "hsl(-360, 100%, 50%)".parse().unwrap();
    assert_eq!(c0, c360);
    assert_eq!(c0, c720);
    assert_eq!(c0, cneg);
}

#[test]
fn hsl_deg_suffix_tolerated() {
    let a: Colour = "hsl(120, 100%, 50%)".parse().unwrap();
    let b: Colour = "hsl(120deg, 100%, 50%)".parse().unwrap();
    assert_eq!(a, b);
}

#[test]
fn hsl_rejects_bad_input() {
    assert!("hsl(0, 100, 50%)".parse::<Colour>().is_err()); // saturation missing %
    assert!("hsl(0, 101%, 50%)".parse::<Colour>().is_err());
    assert!("hsla(0, 100%, 50%, 2)".parse::<Colour>().is_err());
    assert!("hsl(0, 100%)".parse::<Colour>().is_err());
}

#[test]
fn function_missing_parens_rejected() {
    assert!("rgb 1, 2, 3".parse::<Colour>().is_err());
    assert!("rgb(1, 2, 3".parse::<Colour>().is_err());
    assert!("hsl(".parse::<Colour>().is_err());
}

#[test]
fn unknown_function_rejected() {
    assert!("foo(1, 2, 3)".parse::<Colour>().is_err());
}

#[test]
fn display_round_trip_for_named() {
    let parsed: Colour = "red".parse().unwrap();
    let display = parsed.to_string();
    assert_eq!(display, "#ff0000");
    let back: Colour = display.parse().unwrap();
    assert_eq!(parsed, back);
}

#[test]
fn yaml_accepts_named_and_function_forms() {
    let red: Colour = serde_yaml_ng::from_str("red").unwrap();
    assert_eq!(red, Colour::rgb(255, 0, 0));
    let rgb: Colour = serde_yaml_ng::from_str("'rgb(10, 20, 30)'").unwrap();
    assert_eq!(rgb, Colour::rgba(10, 20, 30, 0xff));
    let hsl: Colour = serde_yaml_ng::from_str("'hsl(0, 100%, 50%)'").unwrap();
    assert_eq!(hsl, Colour::rgb(255, 0, 0));
}
