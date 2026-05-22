#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn default_trusts_loopback_v4() {
    let p = TrustPolicy::default();
    assert!(p.trusts("127.0.0.1".parse().unwrap()));
    assert!(p.trusts("127.255.255.254".parse().unwrap()));
}

#[test]
fn default_trusts_loopback_v6() {
    let p = TrustPolicy::default();
    assert!(p.trusts("::1".parse().unwrap()));
}

#[test]
fn default_trusts_rfc1918_v4() {
    let p = TrustPolicy::default();
    assert!(p.trusts("10.0.0.1".parse().unwrap()));
    assert!(p.trusts("172.16.0.1".parse().unwrap()));
    assert!(p.trusts("192.168.1.1".parse().unwrap()));
}

#[test]
fn default_trusts_link_local_and_ula() {
    let p = TrustPolicy::default();
    assert!(p.trusts("169.254.1.1".parse().unwrap()));
    assert!(p.trusts("fc00::1".parse().unwrap()));
    assert!(p.trusts("fe80::1".parse().unwrap()));
}

#[test]
fn default_rejects_public_addresses() {
    let p = TrustPolicy::default();
    assert!(!p.trusts("8.8.8.8".parse().unwrap()));
    assert!(!p.trusts("2606:4700:4700::1111".parse().unwrap()));
}

#[test]
fn disabled_rejects_everything() {
    let p = TrustPolicy {
        enabled: false,
        trusted_cidrs: vec!["0.0.0.0/0".parse().unwrap()],
    };
    assert!(!p.trusts("127.0.0.1".parse().unwrap()));
    assert!(!p.trusts("10.0.0.1".parse().unwrap()));
}

#[test]
fn empty_cidrs_rejects_everything_even_when_enabled() {
    let p = TrustPolicy {
        enabled: true,
        trusted_cidrs: vec![],
    };
    assert!(!p.trusts("127.0.0.1".parse().unwrap()));
}

/// All baked-in default cidr literals must parse so the default policy
/// covers what its name advertises. Runs at every `cargo test` so a
/// fat-fingered edit to `default_trusted_cidrs` fails the build.
#[test]
fn default_parses_all_cidrs() {
    let raw = [
        "127.0.0.0/8",
        "::1/128",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "fc00::/7",
        "fe80::/10",
    ];
    let parsed = TrustPolicy::default().trusted_cidrs;
    assert_eq!(parsed.len(), raw.len(), "every default cidr must parse");
}
