//! Connection configuration for the Azure Blob Storage adapter.

use mars_store::StoreError;
use object_store::azure::MicrosoftAzureBuilder;

/// Azure Blob Storage connection settings. Credentials follow the standard
/// chain (env, managed identity, Azure CLI) when not supplied. An explicit
/// access key takes precedence; `use_emulator=true` short-circuits to
/// Azurite for local development.
#[derive(Debug, Clone, Default)]
pub struct AzureConfig {
    /// Storage-account name (e.g. `mystorageaccount`). Ignored when
    /// `use_emulator` is set.
    pub account: Option<String>,
    /// Container name (Azure's equivalent of a bucket).
    pub container: String,
    /// Key prefix prepended to every blob name. May be empty.
    pub prefix: String,
    /// Optional explicit shared-key. Mutually exclusive with the default
    /// credential chain.
    pub access_key: Option<String>,
    /// Use the local Azurite emulator instead of real Azure. Overrides
    /// `account` and `access_key`.
    pub use_emulator: bool,
    /// Optional explicit endpoint override (e.g. private endpoint). Ignored
    /// when `use_emulator` is set.
    pub endpoint: Option<String>,
}

impl AzureConfig {
    /// Validate required fields without touching the network.
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.container.is_empty() {
            return Err(StoreError::Backend("azure: container is required".into()));
        }
        if !self.use_emulator && self.account.as_deref().is_none_or(str::is_empty) {
            return Err(StoreError::Backend(
                "azure: account is required when use_emulator=false".into(),
            ));
        }
        Ok(())
    }

    /// Build a [`MicrosoftAzureBuilder`] from this config. The builder is
    /// returned unbuilt so callers may layer retry / client settings.
    pub fn builder(&self) -> MicrosoftAzureBuilder {
        let mut b = MicrosoftAzureBuilder::new().with_container_name(&self.container);
        if self.use_emulator {
            b = b.with_use_emulator(true);
            return b;
        }
        if let Some(a) = &self.account {
            b = b.with_account(a);
        }
        if let Some(k) = &self.access_key {
            b = b.with_access_key(k);
        }
        if let Some(ep) = &self.endpoint {
            b = b.with_endpoint(ep.clone());
        }
        b
    }
}
