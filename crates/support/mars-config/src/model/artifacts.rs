use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::units;

/// Artifact storage configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Artifacts {
    /// Long-term artifact store.
    pub store: ArtifactStore,
    /// Local on-disk cache.
    pub cache: ArtifactCache,
}

/// Long-term artifact store config.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactStore {
    /// Store kind (`s3`, `fs`, ...).
    #[serde(rename = "type")]
    pub kind: String,
    /// Endpoint URL for object stores.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Bucket name for object stores.
    #[serde(default)]
    pub bucket: Option<String>,
    /// Key prefix for object stores.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Filesystem path for `type: fs`.
    #[serde(default)]
    pub path: Option<String>,
    /// Permit plaintext (non-TLS) `http://` endpoints for object stores. Off
    /// by default; required to allow `http://` so a typo in production cannot
    /// silently drop TLS. Useful for local minio/moto fixtures only.
    #[serde(default)]
    pub allow_http: bool,
    /// When true, fall back to non-atomic manifest publish if the backend
    /// does not support conditional put. Defaults to false (fail loudly).
    #[serde(default)]
    pub allow_non_atomic_publish: bool,
    /// Override conditional-put behaviour in the object_store S3 client.
    /// `etag` (default) uses If-Match / If-None-Match. `disabled` turns
    /// conditional puts off entirely, which is needed for backends such as
    /// Garage that do not enforce these headers.
    #[serde(default)]
    pub conditional_put: Option<String>,
    /// Backend-specific compatibility profile. When set, normalises the
    /// individual flags above to the values the named backend requires
    /// (see `apply_compatibility_profile`). Authoritative on apply: the
    /// profile wins over any value previously deserialised into the
    /// individual flags so the chosen profile is internally consistent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<StoreCompatibility>,
    /// Azure storage-account name. Required for `type: azure` unless
    /// `use_emulator` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Azure container name. Required for `type: azure`. (`bucket` stays
    /// the s3/gcs term; azure keeps its native `container` here so the
    /// schema reads naturally per backend.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Azure-only: target the local Azurite emulator instead of real Azure.
    /// Mutually exclusive with `account` (overrides it when set).
    #[serde(default)]
    pub use_emulator: bool,
    /// GCS service-account JSON key file path. Overrides the default
    /// credential chain (env / ADC / metadata) when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_account_path: Option<String>,
}

/// Named compatibility profile for object-store backends that diverge from
/// strict S3 semantics. Selecting a profile is shorthand for the canonical
/// flag tuple the backend needs (no per-flag fiddling required).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StoreCompatibility {
    /// Garage (<https://garagehq.deuxfleurs.fr/>) does not implement
    /// `If-Match` / `If-None-Match` conditional headers. Requires
    /// `allow_http`, `conditional_put: disabled`, and
    /// `allow_non_atomic_publish` to interoperate.
    Garage,
}

impl ArtifactStore {
    /// Apply the named compatibility profile, overwriting the individual
    /// flags so the live configuration matches the profile's contract.
    /// No-op when `compatibility` is unset.
    ///
    /// Operators that need fine-grained control should leave `compatibility`
    /// unset and configure the individual flags directly.
    pub fn apply_compatibility_profile(&mut self) {
        let Some(profile) = self.compatibility else {
            return;
        };
        match profile {
            StoreCompatibility::Garage => {
                self.allow_http = true;
                self.conditional_put = Some("disabled".into());
                self.allow_non_atomic_publish = true;
            }
        }
    }
}

/// Local artifact cache config.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactCache {
    /// Cache directory.
    pub path: String,
    /// Max disk size as a unit-suffixed literal (`50GiB`).
    pub max_size: String,
    /// When true, the cache treats the content-hashed key path as authority
    /// and verifies each artifact only once per process via BLAKE3. Cuts
    /// hot-path cost on hits at the price of skipping bit-rot detection
    /// after the first verification.
    ///
    /// Default: true. Cache writes are atomic and content-addressed, so a
    /// per-hit rehash is safety theatre against bit-rot. Operators concerned
    /// about silent disk corruption can flip this off.
    #[serde(default = "default_trust_path_hash")]
    pub trust_path_hash: bool,
}

fn default_trust_path_hash() -> bool {
    true
}

impl ArtifactCache {
    /// Resolve `max_size` to bytes.
    pub fn max_size_bytes(&self) -> Result<u64, ConfigError> {
        units::parse_bytes(&self.max_size)
    }
}
