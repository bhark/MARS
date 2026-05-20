#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use crate::{Change, DefinitionModule, DefinitionSourceError};

fn module_with(entries: &[(&str, &[u8])], entry: &str, revision: &str) -> DefinitionModule {
    let mut files = BTreeMap::new();
    for (k, v) in entries {
        files.insert((*k).to_string(), v.to_vec());
    }
    DefinitionModule {
        files,
        entry: entry.to_string(),
        revision: revision.to_string(),
    }
}

#[test]
fn module_round_trip() {
    let payload = b"layers: []\n";
    let m = module_with(&[("service.cue", payload)], "service.cue", "abc123");
    assert_eq!(m.files.len(), 1);
    assert_eq!(m.entry_bytes().unwrap(), payload);
    assert_eq!(m.revision, "abc123");
}

#[test]
fn entry_bytes_missing_entry_returns_not_found() {
    let m = module_with(&[("tokens.cue", b"x")], "service.cue", "r1");
    match m.entry_bytes() {
        Err(DefinitionSourceError::NotFound { what }) => {
            assert!(what.contains("service.cue"), "{what}");
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn module_preserves_btree_ordering() {
    let m = module_with(
        &[("zeta.cue", b"z"), ("alpha.cue", b"a"), ("middle.cue", b"m")],
        "alpha.cue",
        "r",
    );
    let keys: Vec<&str> = m.files.keys().map(String::as_str).collect();
    assert_eq!(keys, ["alpha.cue", "middle.cue", "zeta.cue"]);
}

#[test]
fn change_equality() {
    let a = Change { revision: "v1".into() };
    let b = Change { revision: "v1".into() };
    let c = Change { revision: "v2".into() };
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn error_display_covers_each_variant() {
    let e = DefinitionSourceError::NotImplemented { what: "watch" };
    assert_eq!(e.to_string(), "not implemented: watch");

    let e = DefinitionSourceError::NotFound {
        what: "configmap/foo".into(),
    };
    assert_eq!(e.to_string(), "not found: configmap/foo");

    let e = DefinitionSourceError::Auth {
        what: "git basic creds rejected".into(),
    };
    assert_eq!(e.to_string(), "auth error: git basic creds rejected");

    let e = DefinitionSourceError::Other { message: "tilt".into() };
    assert_eq!(e.to_string(), "other: tilt");
}

#[test]
fn network_helper_preserves_source_chain() {
    let inner = std::io::Error::other("dns down");
    let e = DefinitionSourceError::network("git fetch", inner);
    assert_eq!(e.to_string(), "network error: git fetch");
    let src = std::error::Error::source(&e).expect("source preserved");
    assert!(src.to_string().contains("dns down"));
}

#[test]
fn decode_helper_preserves_source_chain() {
    let bad: Vec<u8> = vec![0xff, 0xfe];
    let inner = std::str::from_utf8(&bad).unwrap_err();
    let e = DefinitionSourceError::decode("configmap value", inner);
    assert_eq!(e.to_string(), "decode error: configmap value");
    assert!(std::error::Error::source(&e).is_some());
}
