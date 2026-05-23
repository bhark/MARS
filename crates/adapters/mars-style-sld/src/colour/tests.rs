#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn canonical_hex_round_trips() {
    assert_eq!(parse_colour("#ff0000").unwrap(), Colour::rgb(0xff, 0x00, 0x00));
    assert_eq!(parse_colour("#00ff00aa").unwrap(), Colour::rgba(0x00, 0xff, 0x00, 0xaa),);
}

#[test]
fn shorthand_hex_expands() {
    assert_eq!(parse_colour("#f00").unwrap(), Colour::rgb(0xff, 0x00, 0x00));
    assert_eq!(parse_colour("#abc").unwrap(), Colour::rgb(0xaa, 0xbb, 0xcc));
    assert_eq!(parse_colour("#f00a").unwrap(), Colour::rgba(0xff, 0x00, 0x00, 0xaa),);
}

#[test]
fn named_colour_red() {
    assert_eq!(parse_colour("red").unwrap(), Colour::rgb(0xff, 0, 0));
}

#[test]
fn named_colour_lightblue() {
    assert_eq!(parse_colour("lightblue").unwrap(), Colour::rgb(0xad, 0xd8, 0xe6),);
}

#[test]
fn named_colour_case_insensitive() {
    let expected = Colour::rgb(0xff, 0, 0);
    assert_eq!(parse_colour("red").unwrap(), expected);
    assert_eq!(parse_colour("Red").unwrap(), expected);
    assert_eq!(parse_colour("RED").unwrap(), expected);
}

#[test]
fn transparent_named() {
    let c = parse_colour("transparent").unwrap();
    assert_eq!(c.a, 0);
    assert_eq!(c, Colour::rgba(0, 0, 0, 0));
}

#[test]
fn whitespace_tolerated() {
    assert_eq!(parse_colour("  #ff0000  ").unwrap(), Colour::rgb(0xff, 0x00, 0x00),);
}

#[test]
fn invalid_returns_error() {
    // `#ff000` is 5 hex chars - not 3/4/6/8, so neither shorthand nor canonical.
    for raw in ["not-a-colour", "", "#zzzzzz", "#ff000"] {
        match parse_colour(raw) {
            Err(SldError::InvalidColour(got)) => assert_eq!(got, raw),
            other => panic!("expected InvalidColour for {raw:?}, got {other:?}"),
        }
    }
}

#[test]
fn apply_opacity_halves_alpha() {
    let opaque = Colour::rgb(0xff, 0, 0);
    let halved = apply_opacity(opaque, 0.5);
    assert_eq!(halved.r, 0xff);
    assert_eq!(halved.g, 0x00);
    assert_eq!(halved.b, 0x00);
    let diff = (i32::from(halved.a) - 0x80).abs();
    assert!(diff <= 1, "alpha {:#x} not within 1 of 0x80", halved.a);
}

#[test]
fn apply_opacity_clamps_above_one() {
    let c = Colour::rgba(0xff, 0, 0, 0x80);
    assert_eq!(apply_opacity(c, 2.0), c);
}

#[test]
fn apply_opacity_clamps_below_zero() {
    let c = Colour::rgba(0xff, 0, 0, 0x80);
    assert_eq!(apply_opacity(c, -1.0).a, 0);
}

#[test]
fn apply_opacity_nan_passthrough() {
    let c = Colour::rgba(0xff, 0, 0, 0x80);
    assert_eq!(apply_opacity(c, f32::NAN), c);
}
