#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::ConfigError;
use crate::model::Observability;
use crate::validate::observability::validate_observability;

fn obs(listen: Option<&str>, allow_non_loopback: bool) -> Observability {
    Observability {
        debug_pprof_listen: listen.map(str::to_owned),
        debug_pprof_allow_non_loopback: allow_non_loopback,
        ..Observability::default()
    }
}

#[test]
fn none_is_accepted() {
    validate_observability(&obs(None, false)).unwrap();
}

#[test]
fn loopback_ipv4_accepted() {
    validate_observability(&obs(Some("127.0.0.1:9095"), false)).unwrap();
}

#[test]
fn loopback_ipv4_in_127_block_accepted() {
    // any address in 127.0.0.0/8 is loopback per std `is_loopback`.
    validate_observability(&obs(Some("127.1.2.3:9095"), false)).unwrap();
}

#[test]
fn loopback_ipv6_accepted() {
    validate_observability(&obs(Some("[::1]:9095"), false)).unwrap();
}

#[test]
fn non_loopback_rejected_by_default() {
    let err = validate_observability(&obs(Some("0.0.0.0:9095"), false)).unwrap_err();
    match err {
        ConfigError::Invalid(msg) => {
            assert!(msg.contains("non-loopback"), "unexpected message: {msg}");
            assert!(
                msg.contains("debug_pprof_allow_non_loopback"),
                "should name the opt-in: {msg}"
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn public_ipv4_rejected_by_default() {
    let err = validate_observability(&obs(Some("10.0.0.1:9095"), false)).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(_)));
}

#[test]
fn unspecified_ipv6_rejected_by_default() {
    let err = validate_observability(&obs(Some("[::]:9095"), false)).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(_)));
}

#[test]
fn non_loopback_accepted_with_opt_in() {
    validate_observability(&obs(Some("0.0.0.0:9095"), true)).unwrap();
}

#[test]
fn unparseable_addr_rejected() {
    let err = validate_observability(&obs(Some("not-a-socket"), false)).unwrap_err();
    match err {
        ConfigError::Invalid(msg) => assert!(msg.contains("not a valid socket address"), "msg: {msg}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}
