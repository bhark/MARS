use super::PublicRoot;

#[test]
fn strips_trailing_slash() {
    let r = PublicRoot::new("https://maps.example.com/");
    assert_eq!(r.as_str(), "https://maps.example.com");
}

#[test]
fn strips_repeated_trailing_slashes() {
    let r = PublicRoot::new("https://maps.example.com///");
    assert_eq!(r.as_str(), "https://maps.example.com");
}

#[test]
fn relative_root_stays_empty() {
    let r = PublicRoot::new("");
    assert_eq!(r.as_str(), "");
    assert_eq!(r.tiles(), "/ogc/tiles");
}

#[test]
fn from_protocol_base_strips_known_suffix() {
    let r = PublicRoot::from_protocol_base("https://maps.example.com/ogc/styles", "/ogc/styles");
    assert_eq!(r.as_str(), "https://maps.example.com");
}

#[test]
fn from_protocol_base_handles_trailing_slash_before_strip() {
    let r = PublicRoot::from_protocol_base("https://maps.example.com/ogc/styles/", "/ogc/styles");
    assert_eq!(r.as_str(), "https://maps.example.com");
}

#[test]
fn from_protocol_base_leaves_unrelated_base_intact() {
    let r = PublicRoot::from_protocol_base("https://maps.example.com/other", "/ogc/styles");
    assert_eq!(r.as_str(), "https://maps.example.com/other");
}

#[test]
fn child_accessors_compose_known_protocol_paths() {
    let r = PublicRoot::new("https://maps.example.com");
    assert_eq!(r.tiles(), "https://maps.example.com/ogc/tiles");
    assert_eq!(r.maps(), "https://maps.example.com/ogc/maps");
    assert_eq!(r.styles(), "https://maps.example.com/ogc/styles");
}
