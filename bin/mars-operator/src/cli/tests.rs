#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn watch_namespace_defaults_to_none_for_cluster_scope() {
    let cli = Cli::try_parse_from(["mars-operator"]).unwrap();
    assert!(cli.watch_namespace.is_none());
}

#[test]
fn watch_namespace_set_via_flag() {
    let cli = Cli::try_parse_from(["mars-operator", "--watch-namespace", "tenant-a"]).unwrap();
    assert_eq!(cli.watch_namespace.as_deref(), Some("tenant-a"));
}

#[test]
fn print_role_subcommand_parses() {
    let cli = Cli::try_parse_from(["mars-operator", "print-role"]).unwrap();
    assert!(matches!(cli.command, Some(Command::PrintRole)));
}
