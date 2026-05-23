//! Auth + TLS bundles for the OCI definition-source adapter.
//!
//! Credentials are kept as plain `String` / `Vec<u8>`; we never serialise these
//! types and never log their contents.

use crate::OciConfigError;

/// OCI registry authentication mode.
#[derive(Debug, Clone)]
pub enum OciAuth {
    /// Anonymous (public registry). `plain_http` selects http:// instead of
    /// https:// (intended for in-cluster registries on a trusted network).
    None {
        /// Use plain http instead of https.
        plain_http: bool,
    },
    /// HTTP basic. Sent directly on the first request; if the registry
    /// challenges with a bearer realm, basic auth is forwarded to the token
    /// endpoint and a bearer is cached for subsequent requests.
    Basic {
        /// Username component.
        username: String,
        /// Password / PAT.
        password: String,
        /// Use plain http instead of https.
        plain_http: bool,
    },
    /// Static bearer (e.g. when the caller has already minted a token).
    Bearer {
        /// Pre-fetched bearer token.
        token: String,
        /// Use plain http instead of https.
        plain_http: bool,
    },
}

impl OciAuth {
    pub(crate) fn validate(&self) -> Result<(), OciConfigError> {
        match self {
            Self::None { .. } => Ok(()),
            Self::Basic { username, password, .. } => {
                if username.is_empty() {
                    return Err(OciConfigError::EmptyCredential { what: "username" });
                }
                if password.is_empty() {
                    return Err(OciConfigError::EmptyCredential { what: "password" });
                }
                Ok(())
            }
            Self::Bearer { token, .. } => {
                if token.is_empty() {
                    return Err(OciConfigError::EmptyCredential { what: "bearer token" });
                }
                Ok(())
            }
        }
    }

    pub(crate) fn plain_http(&self) -> bool {
        match self {
            Self::None { plain_http } | Self::Basic { plain_http, .. } | Self::Bearer { plain_http, .. } => *plain_http,
        }
    }
}

/// mTLS / custom-CA bundle. Either field may be absent; `ca_cert` alone
/// enables custom-CA trust without a client certificate.
#[derive(Debug, Clone, Default)]
pub struct TlsBundle {
    /// Client certificate (PEM). Paired with [`Self::client_key`].
    pub client_cert: Option<Vec<u8>>,
    /// Client key (PEM). Paired with [`Self::client_cert`].
    pub client_key: Option<Vec<u8>>,
    /// Custom CA bundle (PEM) for server verification.
    pub ca_cert: Option<Vec<u8>>,
}

impl TlsBundle {
    pub(crate) fn validate(&self) -> Result<(), OciConfigError> {
        match (self.client_cert.is_some(), self.client_key.is_some()) {
            (true, false) => Err(OciConfigError::TlsBundle {
                what: "client_cert set but client_key missing",
            }),
            (false, true) => Err(OciConfigError::TlsBundle {
                what: "client_key set but client_cert missing",
            }),
            _ => Ok(()),
        }?;
        if self.client_cert.is_none() && self.client_key.is_none() && self.ca_cert.is_none() {
            return Err(OciConfigError::TlsBundle {
                what: "bundle present but every field is empty",
            });
        }
        Ok(())
    }
}

/// Parsed `WWW-Authenticate: Bearer realm=..., service=..., scope=...`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BearerChallenge {
    pub realm: String,
    pub service: Option<String>,
    pub scope: Option<String>,
}

pub(crate) fn parse_bearer_challenge(header: &str) -> Option<BearerChallenge> {
    let header = header.trim();
    let body = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))?;
    let mut realm: Option<String> = None;
    let mut service: Option<String> = None;
    let mut scope: Option<String> = None;
    for part in split_top_level(body) {
        let part = part.trim();
        let (k, v) = match part.split_once('=') {
            Some(p) => p,
            None => continue,
        };
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "realm" => realm = Some(v),
            "service" => service = Some(v),
            "scope" => scope = Some(v),
            _ => {}
        }
    }
    Some(BearerChallenge {
        realm: realm?,
        service,
        scope,
    })
}

// split a `k="..", k="..", k=".."` list at top-level commas (commas inside
// quoted values stay attached). primitive but enough for the registry token
// challenge shape.
fn split_top_level(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quote = false;
    let mut start = 0;
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b',' if !in_quote => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}
