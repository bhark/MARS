//! Trust policy for ingress-forwarded headers.
//!
//! `Forwarded` / `X-Forwarded-*` headers are inherently spoofable by any
//! client that can reach the service directly. We only honour them when the
//! immediate transport peer matches a trusted set of CIDRs - by default
//! private-network ranges (loopback, RFC 1918, link-local, ULA) which match
//! the kubelet -> pod and ingress -> pod hop. DMZ / hostNetwork deployments
//! can add their ingress controller subnet via config.

use std::net::IpAddr;

use ipnet::IpNet;

/// Resolved trust policy. Constructed from config once at boot and held
/// behind `Arc<Self>` so the resolver middleware can clone cheaply.
#[derive(Debug, Clone)]
pub struct TrustPolicy {
    /// When false, forwarded headers are ignored unconditionally and the
    /// resolver falls back to request-URI inference. Default: true.
    pub enabled: bool,
    /// CIDRs whose connection peer is trusted to carry accurate forwarded
    /// headers. Default set covers loopback + private-network ranges; ops
    /// can extend it via config.
    pub trusted_cidrs: Vec<IpNet>,
}

impl Default for TrustPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            trusted_cidrs: default_trusted_cidrs(),
        }
    }
}

impl TrustPolicy {
    /// Returns `true` when `peer` is allowed to set forwarded headers.
    /// Always `false` when [`Self::enabled`] is false.
    #[must_use]
    pub fn trusts(&self, peer: IpAddr) -> bool {
        if !self.enabled {
            return false;
        }
        self.trusted_cidrs.iter().any(|net| net.contains(&peer))
    }
}

fn default_trusted_cidrs() -> Vec<IpNet> {
    // literals are hand-verified; any future change is caught by the
    // `default_parses_all_cidrs` unit test rather than at runtime.
    [
        "127.0.0.0/8",
        "::1/128",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "fc00::/7",
        "fe80::/10",
    ]
    .iter()
    .filter_map(|s| s.parse().ok())
    .collect()
}

#[cfg(test)]
mod tests;
