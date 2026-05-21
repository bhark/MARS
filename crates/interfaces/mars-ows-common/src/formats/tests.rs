use super::*;

#[test]
fn empty_input_returns_fallback() {
    let out = configured_formats(&[], ImageFormat::Png);
    assert_eq!(out, vec![ImageFormat::Png]);
}

#[test]
fn only_unknown_mimes_returns_fallback() {
    let out = configured_formats(&["application/xyz".into()], ImageFormat::Png);
    assert_eq!(out, vec![ImageFormat::Png]);
}

#[test]
fn parses_known_mimes_in_order() {
    let out = configured_formats(
        &["image/jpeg".into(), "image/png".into(), "unknown".into()],
        ImageFormat::Png,
    );
    assert_eq!(out, vec![ImageFormat::Jpeg, ImageFormat::Png]);
}

#[test]
fn negotiate_prefers_webp_when_accepted_and_enabled() {
    let out = negotiate_default_format(
        Some("image/webp,image/png;q=0.9,*/*;q=0.5"),
        &[ImageFormat::Png, ImageFormat::Webp],
        Some(ImageFormat::Png),
        true,
    );
    assert_eq!(out, Some(ImageFormat::Webp));
}

#[test]
fn negotiate_falls_back_to_pinned_default_when_accept_lacks_webp() {
    let out = negotiate_default_format(
        Some("image/png,*/*;q=0.5"),
        &[ImageFormat::Png, ImageFormat::Webp],
        Some(ImageFormat::Png),
        true,
    );
    assert_eq!(out, Some(ImageFormat::Png));
}

#[test]
fn negotiate_returns_none_when_strict() {
    let out = negotiate_default_format(Some("image/webp"), &[ImageFormat::Png, ImageFormat::Webp], None, false);
    assert_eq!(out, None);
}

#[test]
fn negotiate_skips_webp_when_not_enabled() {
    let out = negotiate_default_format(Some("image/webp"), &[ImageFormat::Png], Some(ImageFormat::Png), true);
    assert_eq!(out, Some(ImageFormat::Png));
}

#[test]
fn negotiate_drops_pinned_default_not_in_enabled_list() {
    let out = negotiate_default_format(None, &[ImageFormat::Png], Some(ImageFormat::Webp), false);
    assert_eq!(out, None);
}

#[test]
fn inject_default_format_appends_when_missing() {
    let out = inject_default_format("request=GetMap&layers=a", Some(ImageFormat::Webp));
    assert_eq!(out, "request=GetMap&layers=a&format=image/webp");
}

#[test]
fn inject_default_format_writes_into_empty_query() {
    let out = inject_default_format("", Some(ImageFormat::Webp));
    assert_eq!(out, "format=image/webp");
}

#[test]
fn inject_default_format_respects_explicit_format() {
    let out = inject_default_format("format=image/png&request=GetMap", Some(ImageFormat::Webp));
    assert_eq!(out, "format=image/png&request=GetMap");
}

#[test]
fn inject_default_format_respects_uppercase_explicit_format() {
    let out = inject_default_format("FORMAT=image/png&request=GetMap", Some(ImageFormat::Webp));
    assert_eq!(out, "FORMAT=image/png&request=GetMap");
}

#[test]
fn inject_default_format_treats_empty_value_as_missing() {
    // `format=` with no value is not "explicit"; inject the negotiated default.
    let out = inject_default_format("format=&request=GetMap", Some(ImageFormat::Webp));
    assert_eq!(out, "format=&request=GetMap&format=image/webp");
}

#[test]
fn inject_default_format_noop_when_default_none() {
    let out = inject_default_format("request=GetMap", None);
    assert_eq!(out, "request=GetMap");
}
