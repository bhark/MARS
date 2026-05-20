//! Inline-literal adapter for [`mars_definition_source::DefinitionSource`].
//!
//! Captures a `RenderDefinition` payload at construction (typically the
//! `spec.definition.inline` string from a `MarsService` CR) and serves it back
//! verbatim on every `fetch`. `watch` returns an empty stream: there are no
//! in-band change events for inline payloads because the CR's own
//! `resourceVersion` change drives reconcile via the operator's existing kube
//! watch on `MarsService`.

#![deny(unsafe_code)]
#![deny(missing_docs)]

use std::collections::BTreeMap;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use futures_util::{StreamExt, stream};
use mars_definition_source::{Change, DefinitionModule, DefinitionSource, DefinitionSourceError};

// 16 hex chars = 64 bits of blake3. plenty for an inline payload that doesn't
// churn; collision risk is irrelevant since revisions are only ever compared
// for equality with the prior observed value on the same CR.
const REVISION_HEX_LEN: usize = 16;

// C.1 bridge: the CRD still carries `spec.definition.inline` as a single
// string (the CRD reshape lands in C.3). We wrap it as a one-file module
// keyed by `DEFAULT_ENTRY` so downstream consumers see the same shape they
// will see from the multi-file adapters.
const DEFAULT_ENTRY: &str = "service.cue";

/// Adapter that wraps a fixed payload and serves it without I/O.
#[derive(Debug, Clone)]
pub struct InlineDefinitionSource {
    files: BTreeMap<String, Vec<u8>>,
    entry: String,
    revision: String,
}

impl InlineDefinitionSource {
    /// Build from a single inline literal. C.1 bridge: the literal is stored
    /// under `service.cue`; the CRD multi-file reshape lands in C.3.
    pub fn new(payload: impl Into<Vec<u8>>) -> Self {
        let bytes = payload.into();
        let revision = blake3::hash(&bytes).to_hex()[..REVISION_HEX_LEN].to_string();
        let mut files = BTreeMap::new();
        files.insert(DEFAULT_ENTRY.to_string(), bytes);
        Self {
            files,
            entry: DEFAULT_ENTRY.to_string(),
            revision,
        }
    }

    /// Build from a pre-shaped multi-file module. The revision is the blake3
    /// of `entry`'s bytes (other files contribute to the eval result but not
    /// to identity, mirroring how the configmap adapter keys revision off
    /// the apiserver-stamped `resourceVersion` of the object as a whole).
    pub fn from_module(files: BTreeMap<String, Vec<u8>>, entry: impl Into<String>) -> Self {
        let entry = entry.into();
        let revision = files
            .get(&entry)
            .map(|b| blake3::hash(b).to_hex()[..REVISION_HEX_LEN].to_string())
            .unwrap_or_else(|| blake3::hash(b"").to_hex()[..REVISION_HEX_LEN].to_string());
        Self { files, entry, revision }
    }
}

#[async_trait]
impl DefinitionSource for InlineDefinitionSource {
    async fn fetch(&self) -> Result<DefinitionModule, DefinitionSourceError> {
        Ok(DefinitionModule {
            files: self.files.clone(),
            entry: self.entry.clone(),
            revision: self.revision.clone(),
        })
    }

    fn watch(&self) -> BoxStream<'static, Change> {
        stream::empty().boxed()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
