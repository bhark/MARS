#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::model::{Interfaces, NamespaceConfig, OgcFeaturesConfig, RateLimitConfig, WfsConfig};
use crate::validate::fixtures::minimal_config;

#[test]
fn wfs_config_defaults_are_safe() {
    let cfg = WfsConfig::default();
    assert!(
        !cfg.enabled,
        "default off so adding the field does not auto-mount the endpoint"
    );
    assert_eq!(cfg.versions, vec!["2.0.0"]);
    assert_eq!(
        cfg.formats,
        vec![
            "application/geo+json".to_owned(),
            "application/gml+xml;version=3.2".to_owned(),
        ]
    );
    assert!(cfg.default_format.is_none());
    assert_eq!(cfg.max_features, 10_000);
    assert_eq!(cfg.count_default, 1_000);
    assert!(cfg.declared_crs.is_empty());
    assert!(cfg.default_namespace.is_none());
}

#[test]
fn ogc_features_config_defaults_are_safe() {
    let cfg = OgcFeaturesConfig::default();
    assert!(!cfg.enabled);
    assert_eq!(
        cfg.formats,
        vec![
            "application/geo+json".to_owned(),
            "application/gml+xml;version=3.2".to_owned(),
            "text/html".to_owned(),
        ]
    );
    assert!(cfg.default_format.is_none());
    assert_eq!(cfg.max_features, 10_000);
    assert_eq!(cfg.count_default, 1_000);
    assert!(cfg.declared_crs.is_empty());
    assert_eq!(cfg.metadata_cache_max_age_seconds, 300);
    assert_eq!(cfg.items_cache_max_age_seconds, 60);
    assert!(cfg.html);
    assert!(!cfg.count_matched);
}

#[test]
fn wfs_and_features_present_on_interfaces_default() {
    // additive fields must not break a default Interfaces deserialisation.
    let i = Interfaces::default();
    assert!(!i.wfs.enabled);
    assert!(!i.ogc_features.enabled);
}

#[test]
fn interfaces_yaml_omits_new_blocks_safely() {
    // legacy yaml that predates wfs/ogc_features must keep deserialising.
    let yaml = "wms:\n  enabled: true\n";
    let i: Interfaces = serde_yaml_ng::from_str(yaml).expect("legacy interfaces yaml");
    assert!(i.wms.is_some());
    assert!(!i.wfs.enabled);
    assert!(!i.ogc_features.enabled);
}

#[test]
fn wfs_config_yaml_round_trip() {
    let yaml = concat!(
        "enabled: true\n",
        "versions: ['2.0.0']\n",
        "formats: ['application/geo+json']\n",
        "default_format: 'application/geo+json'\n",
        "max_features: 5000\n",
        "count_default: 200\n",
        "declared_crs: ['EPSG:4326', 'EPSG:25832']\n",
    );
    let cfg: WfsConfig = serde_yaml_ng::from_str(yaml).expect("wfs yaml");
    assert!(cfg.enabled);
    assert_eq!(cfg.default_format.as_deref(), Some("application/geo+json"));
    assert_eq!(cfg.max_features, 5000);
    assert_eq!(cfg.count_default, 200);
    assert_eq!(cfg.declared_crs.len(), 2);
}

#[test]
fn ogc_features_config_yaml_round_trip() {
    let yaml = concat!(
        "enabled: true\n",
        "max_features: 2500\n",
        "count_default: 50\n",
        "metadata_cache_max_age_seconds: 120\n",
        "items_cache_max_age_seconds: 30\n",
        "html: false\n",
    );
    let cfg: OgcFeaturesConfig = serde_yaml_ng::from_str(yaml).expect("ogc-features yaml");
    assert!(cfg.enabled);
    assert!(!cfg.html);
    assert_eq!(cfg.max_features, 2500);
    assert_eq!(cfg.count_default, 50);
    assert_eq!(cfg.metadata_cache_max_age_seconds, 120);
    assert_eq!(cfg.items_cache_max_age_seconds, 30);
    // unset fields keep their defaults
    assert_eq!(cfg.formats.len(), 3);
    assert!(!cfg.count_matched);
}

#[test]
fn ogc_features_config_yaml_count_matched_opt_in() {
    let yaml = concat!("enabled: true\n", "count_matched: true\n");
    let cfg: OgcFeaturesConfig = serde_yaml_ng::from_str(yaml).expect("ogc-features yaml");
    assert!(cfg.enabled);
    assert!(cfg.count_matched);
}

#[test]
fn wfs_from_config_clones_block() {
    let mut cfg = minimal_config();
    cfg.interfaces.wfs.enabled = true;
    cfg.interfaces.wfs.max_features = 7;
    let distilled = WfsConfig::from_config(&cfg);
    assert!(distilled.enabled);
    assert_eq!(distilled.max_features, 7);
}

#[test]
fn ogc_features_from_config_clones_block() {
    let mut cfg = minimal_config();
    cfg.interfaces.ogc_features.enabled = true;
    cfg.interfaces.ogc_features.html = false;
    cfg.interfaces.ogc_features.count_default = 25;
    let distilled = OgcFeaturesConfig::from_config(&cfg);
    assert!(distilled.enabled);
    assert!(!distilled.html);
    assert_eq!(distilled.count_default, 25);
}

#[test]
fn wfs_default_namespace_empty_prefix_rejected() {
    let cfg = WfsConfig {
        default_namespace: Some(NamespaceConfig {
            prefix: String::new(),
            uri: "http://example.com/ex".into(),
        }),
        ..WfsConfig::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn wfs_default_namespace_empty_uri_rejected() {
    let cfg = WfsConfig {
        default_namespace: Some(NamespaceConfig {
            prefix: "ex".into(),
            uri: String::new(),
        }),
        ..WfsConfig::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn wfs_default_namespace_valid_accepted() {
    let cfg = WfsConfig {
        default_namespace: Some(NamespaceConfig {
            prefix: "ex".into(),
            uri: "http://example.com/ex".into(),
        }),
        ..WfsConfig::default()
    };
    cfg.validate().expect("valid namespace should pass");
}

#[test]
fn rate_limit_defaults_are_sensible() {
    let cfg = RateLimitConfig::default();
    assert_eq!(cfg.per_ip_rps, 100);
    assert_eq!(cfg.burst_size, 200);
    cfg.validate().expect("defaults must validate");
}

#[test]
fn rate_limit_zero_rps_rejected() {
    let cfg = RateLimitConfig {
        per_ip_rps: 0,
        burst_size: 10,
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn rate_limit_zero_burst_rejected() {
    let cfg = RateLimitConfig {
        per_ip_rps: 10,
        burst_size: 0,
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn rate_limit_absent_on_interfaces_default() {
    let i = Interfaces::default();
    assert!(i.rate_limit.is_none());
}

#[test]
fn rate_limit_yaml_round_trip() {
    let yaml = concat!("per_ip_rps: 50\n", "burst_size: 75\n");
    let cfg: RateLimitConfig = serde_yaml_ng::from_str(yaml).expect("rate-limit yaml");
    assert_eq!(cfg.per_ip_rps, 50);
    assert_eq!(cfg.burst_size, 75);
}

#[test]
fn rate_limit_yaml_uses_defaults_when_fields_omitted() {
    let yaml = "{}";
    let cfg: RateLimitConfig = serde_yaml_ng::from_str(yaml).expect("empty rate-limit yaml");
    assert_eq!(cfg.per_ip_rps, 100);
    assert_eq!(cfg.burst_size, 200);
}

#[test]
fn wfs_default_namespace_yaml_round_trip() {
    let yaml = concat!(
        "enabled: true\n",
        "default_namespace:\n",
        "  prefix: ex\n",
        "  uri: http://example.com/ex\n",
    );
    let cfg: WfsConfig = serde_yaml_ng::from_str(yaml).expect("wfs yaml");
    let ns = cfg.default_namespace.expect("namespace parsed");
    assert_eq!(ns.prefix, "ex");
    assert_eq!(ns.uri, "http://example.com/ex");
}
