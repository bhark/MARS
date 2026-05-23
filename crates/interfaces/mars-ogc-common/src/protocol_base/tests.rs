use super::ProtocolBase;

#[test]
fn strips_trailing_slash() {
    let b = ProtocolBase::new("https://x/ogc/styles/");
    assert_eq!(b.as_str(), "https://x/ogc/styles");
}

#[test]
fn strips_repeated_trailing_slashes() {
    let b = ProtocolBase::new("https://x/ogc/styles///");
    assert_eq!(b.as_str(), "https://x/ogc/styles");
}

#[test]
fn both_base_shapes_produce_identical_joins() {
    let a = ProtocolBase::new("https://x/ogc/styles");
    let b = ProtocolBase::new("https://x/ogc/styles/");
    assert_eq!(a.join("/styles/foo"), b.join("/styles/foo"));
    assert_eq!(a.join("styles/foo"), b.join("styles/foo"));
}

#[test]
fn join_accepts_leading_slash_or_not() {
    let b = ProtocolBase::new("https://x/ogc/styles");
    assert_eq!(b.join("/styles/foo"), "https://x/ogc/styles/styles/foo");
    assert_eq!(b.join("styles/foo"), "https://x/ogc/styles/styles/foo");
}

#[test]
fn join_collapses_repeated_leading_slashes() {
    let b = ProtocolBase::new("https://x/ogc/styles");
    assert_eq!(b.join("///styles/foo"), "https://x/ogc/styles/styles/foo");
}

#[test]
fn join_empty_or_root_yields_trailing_slash() {
    let b = ProtocolBase::new("https://x/ogc/styles");
    assert_eq!(b.join(""), "https://x/ogc/styles/");
    assert_eq!(b.join("/"), "https://x/ogc/styles/");
}

#[test]
fn relative_base_stays_empty() {
    let b = ProtocolBase::new("");
    assert_eq!(b.as_str(), "");
    assert_eq!(b.join("/styles"), "/styles");
    assert_eq!(b.join("styles"), "/styles");
}

#[test]
fn never_produces_double_slash_in_path() {
    for base in ["https://x/ogc/styles", "https://x/ogc/styles/"] {
        let b = ProtocolBase::new(base);
        for suffix in ["/styles", "styles", "/styles/foo", "//styles", ""] {
            let out = b.join(suffix);
            let after_scheme = out.split_once("://").map_or(out.as_str(), |(_, r)| r);
            assert!(
                !after_scheme.contains("//"),
                "double-slash in {out} for base={base} suffix={suffix}",
            );
        }
    }
}
