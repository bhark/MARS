use super::parse_stderr;
use crate::error::CuePosition;

#[test]
fn parses_message_with_indented_position() {
    let stderr = "config: reference \"undefined_name\" not found:\n    ./service.cue:2:9\n";
    let diags = parse_stderr(stderr);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "config: reference \"undefined_name\" not found");
    assert_eq!(
        diags[0].position,
        Some(CuePosition {
            file: "./service.cue".into(),
            line: 2,
            column: 9
        })
    );
}

#[test]
fn parses_multiple_positions_under_one_message() {
    let stderr = "a: conflicting values int and \"string\" (mismatched types int and string):\n    ./t1.cue:2:4\n    ./t1.cue:3:4\n";
    let diags = parse_stderr(stderr);
    assert_eq!(diags.len(), 2);
    assert_eq!(diags[0].position.as_ref().unwrap().line, 2);
    // second position survives as its own diagnostic with empty message
    assert_eq!(diags[1].position.as_ref().unwrap().line, 3);
}

#[test]
fn parses_inline_position_shape() {
    let stderr = "./foo.cue:5:13: reference \"x\" not found\n";
    let diags = parse_stderr(stderr);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "reference \"x\" not found");
    assert_eq!(diags[0].position.as_ref().unwrap().line, 5);
}

#[test]
fn message_without_position_survives() {
    let stderr = "some unstructured error text\n";
    let diags = parse_stderr(stderr);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "some unstructured error text");
    assert!(diags[0].position.is_none());
}

#[test]
fn empty_stderr_yields_no_diagnostics() {
    assert!(parse_stderr("").is_empty());
    assert!(parse_stderr("\n\n").is_empty());
}
