#![allow(clippy::unwrap_used)]

use super::*;

fn t(kw: &str, args: &[&str]) -> Token {
    Token {
        line: 1,
        keyword: kw.to_string(),
        args: args.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn full_block_lifts_name_and_mimetype() {
    let body = vec![
        t("NAME", &["jpeg"]),
        t("MIMETYPE", &["image/jpeg"]),
        t("DRIVER", &["AGG/JPEG"]),
    ];
    let of = parse_output_format(&body, 1).unwrap();
    assert_eq!(of.name, "jpeg");
    assert_eq!(of.mimetype, "image/jpeg");
}

#[test]
fn missing_name_drops_block() {
    let body = vec![t("MIMETYPE", &["image/png"])];
    assert!(parse_output_format(&body, 1).is_none());
}

#[test]
fn missing_mimetype_drops_block() {
    let body = vec![t("NAME", &["png"])];
    assert!(parse_output_format(&body, 1).is_none());
}

#[test]
fn unsupported_mimetype_still_parses() {
    // structural parser doesn't filter mimetypes; the emitter does.
    let body = vec![t("NAME", &["pdf"]), t("MIMETYPE", &["application/pdf"])];
    let of = parse_output_format(&body, 1).unwrap();
    assert_eq!(of.mimetype, "application/pdf");
}

#[test]
fn formatoption_quality_is_absorbed() {
    let body = vec![
        t("NAME", &["jpeg"]),
        t("MIMETYPE", &["image/jpeg"]),
        t("FORMATOPTION", &["QUALITY=85"]),
    ];
    let of = parse_output_format(&body, 1).unwrap();
    assert_eq!(of.name, "jpeg");
}

#[test]
fn imagemode_extension_transparent_absorbed() {
    let body = vec![
        t("NAME", &["png"]),
        t("MIMETYPE", &["image/png"]),
        t("IMAGEMODE", &["RGBA"]),
        t("EXTENSION", &["png"]),
        t("TRANSPARENT", &["ON"]),
    ];
    let of = parse_output_format(&body, 1).unwrap();
    assert_eq!(of.name, "png");
}

#[test]
fn first_name_and_mimetype_win() {
    let body = vec![
        t("NAME", &["first"]),
        t("NAME", &["second"]),
        t("MIMETYPE", &["image/png"]),
        t("MIMETYPE", &["image/jpeg"]),
    ];
    let of = parse_output_format(&body, 1).unwrap();
    assert_eq!(of.name, "first");
    assert_eq!(of.mimetype, "image/png");
}
