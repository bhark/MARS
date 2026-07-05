#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn parse_source_id_trims_and_rejects_blank() {
    assert_eq!(parse_source_id("  pg_main  ").unwrap().as_str(), "pg_main");
    assert!(parse_source_id("").is_err());
    assert!(parse_source_id("   ").is_err());
}
