use super::*;

#[test]
fn validate_key_accepts_normal() {
    validate_key("a/b/c.bin").unwrap();
    validate_key("k").unwrap();
}

#[test]
fn validate_key_rejects_bad() {
    for bad in ["", "/a", "a/../b", "a\\b", "a\0b", ".", "a//b"] {
        let err = validate_key(bad).unwrap_err();
        assert!(
            matches!(err, StoreError::Backend(_)),
            "{bad:?} should be rejected, got {err:?}"
        );
    }
}

#[test]
fn normalise_prefix_strips_slashes() {
    assert_eq!(normalise_prefix(""), "");
    assert_eq!(normalise_prefix("/a/b/"), "a/b");
    assert_eq!(normalise_prefix("a/b"), "a/b");
}

#[test]
fn join_prefix_handles_empty() {
    assert_eq!(join_prefix("", "k").as_ref(), "k");
    assert_eq!(join_prefix("p", "k").as_ref(), "p/k");
}

#[test]
fn strip_prefix_handles_empty() {
    assert_eq!(strip_prefix("", "a/b"), "a/b");
    assert_eq!(strip_prefix("p", "p/a/b"), "a/b");
    assert_eq!(strip_prefix("p", "other/x"), "other/x");
}
