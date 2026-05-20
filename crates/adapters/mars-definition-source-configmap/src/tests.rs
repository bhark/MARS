use std::collections::BTreeMap;

use kube::core::Status;

use crate::{map_kube_error, select_entry};
use mars_definition_source::DefinitionSourceError;

fn status(code: u16, reason: &str) -> Status {
    Status::failure(&format!("test {reason}"), reason).with_code(code)
}

#[test]
fn maps_404_to_not_found() {
    let e = map_kube_error(kube::Error::Api(Box::new(status(404, "NotFound"))), "configmap ns/foo");
    match e {
        DefinitionSourceError::NotFound { what } => assert_eq!(what, "configmap ns/foo"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn maps_401_and_403_to_auth() {
    for code in [401_u16, 403] {
        let e = map_kube_error(
            kube::Error::Api(Box::new(status(code, "Forbidden"))),
            "configmap ns/foo",
        );
        match e {
            DefinitionSourceError::Auth { what } => {
                assert!(what.contains("configmap ns/foo"), "{what}");
                assert!(what.contains("Forbidden"), "{what}");
            }
            other => panic!("expected Auth for {code}, got {other:?}"),
        }
    }
}

#[test]
fn maps_other_api_error_to_network() {
    let e = map_kube_error(
        kube::Error::Api(Box::new(status(500, "InternalError"))),
        "configmap ns/foo",
    );
    match e {
        DefinitionSourceError::Network { what, .. } => assert_eq!(what, "configmap get"),
        other => panic!("expected Network, got {other:?}"),
    }
}

fn files(keys: &[&str]) -> BTreeMap<String, Vec<u8>> {
    keys.iter().map(|k| ((*k).to_string(), Vec::new())).collect()
}

#[test]
fn entry_hint_wins_when_present() {
    let f = files(&["service.cue", "tokens.cue"]);
    assert_eq!(select_entry(&f, "tokens.cue").as_deref(), Some("tokens.cue"));
}

#[test]
fn falls_back_to_service_cue_when_hint_empty() {
    let f = files(&["alpha.cue", "service.cue"]);
    assert_eq!(select_entry(&f, "").as_deref(), Some("service.cue"));
}

#[test]
fn falls_back_to_first_key_when_no_service_cue() {
    let f = files(&["beta.cue", "alpha.cue"]);
    assert_eq!(select_entry(&f, "").as_deref(), Some("alpha.cue"));
}

#[test]
fn falls_back_to_default_when_hint_missing() {
    let f = files(&["service.cue", "tokens.cue"]);
    assert_eq!(select_entry(&f, "ghost.cue").as_deref(), Some("service.cue"));
}

#[test]
fn empty_files_returns_none() {
    let f: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    assert!(select_entry(&f, "anything").is_none());
}
