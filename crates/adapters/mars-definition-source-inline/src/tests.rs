use std::collections::BTreeMap;

use futures_util::StreamExt;
use mars_definition_source::DefinitionSource;

use crate::{InlineDefinitionSource, REVISION_HEX_LEN};

const PAYLOAD: &[u8] = b"service: { name: dagi }\nlayers: []\n";

#[tokio::test]
async fn fetch_wraps_inline_payload_as_module() {
    let src = InlineDefinitionSource::new(PAYLOAD.to_vec());

    let a = src.fetch().await.unwrap();
    let b = src.fetch().await.unwrap();

    assert_eq!(a.entry, "service.cue");
    assert_eq!(a.files.len(), 1);
    assert_eq!(a.entry_bytes().unwrap(), PAYLOAD);
    assert_eq!(a.revision, b.revision, "fetch must be deterministic");
    assert_eq!(a.revision.len(), REVISION_HEX_LEN);
    assert!(
        a.revision.chars().all(|c| c.is_ascii_hexdigit()),
        "revision must be hex: {:?}",
        a.revision
    );
}

#[tokio::test]
async fn different_inputs_yield_different_revisions() {
    let a = InlineDefinitionSource::new(b"layers: []\n".to_vec());
    let b = InlineDefinitionSource::new(b"layers: [foo]\n".to_vec());

    let ra = a.fetch().await.unwrap().revision;
    let rb = b.fetch().await.unwrap().revision;

    assert_ne!(ra, rb);
}

#[tokio::test]
async fn watch_is_empty() {
    let src = InlineDefinitionSource::new(PAYLOAD.to_vec());
    let collected: Vec<_> = src.watch().collect().await;
    assert!(collected.is_empty());
}

#[tokio::test]
async fn accepts_vec_and_slice() {
    let _ = InlineDefinitionSource::new(b"x".to_vec());
    let _ = InlineDefinitionSource::new(b"y".as_slice().to_vec());
}

#[tokio::test]
async fn from_module_preserves_files_and_entry() {
    let mut files = BTreeMap::new();
    files.insert("service.cue".into(), b"service".to_vec());
    files.insert("tokens.cue".into(), b"tokens".to_vec());

    let src = InlineDefinitionSource::from_module(files, "service.cue");
    let got = src.fetch().await.unwrap();
    assert_eq!(got.entry, "service.cue");
    assert_eq!(got.files.len(), 2);
    assert_eq!(got.entry_bytes().unwrap(), b"service");
}
