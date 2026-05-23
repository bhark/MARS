#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::scanner::{block_range, scan};
use crate::translate::translate;

// extract the body slice between the LEGEND opener and its matching END,
// honouring nested block openers (e.g. LABEL inside LEGEND).
fn legend_body(src: &str) -> Vec<Token> {
    let toks = scan(src);
    let open = toks
        .iter()
        .position(|t| t.keyword.eq_ignore_ascii_case("LEGEND"))
        .expect("LEGEND opener present in fixture");
    let range = block_range(&toks, open).expect("matching END present in fixture");
    toks[range.start + 1..range.end - 1].to_vec()
}

#[test]
fn scan_legend_collects_direct_directives_in_order() {
    let body = legend_body(
        r#"
LEGEND
  POSITION LR
  SIZE 200 100
  KEYSIZE 20 10
  OUTLINECOLOR 0 0 0
  IMAGECOLOR 255 255 255
END
"#,
    );
    let seen = scan_legend(&body);
    assert_eq!(seen, vec!["POSITION", "SIZE", "KEYSIZE", "OUTLINECOLOR", "IMAGECOLOR"]);
}

#[test]
fn scan_legend_lists_nested_block_openers_without_descending() {
    let body = legend_body(
        r#"
LEGEND
  STATUS ON
  LABEL
    TYPE TRUETYPE
    FONT "sans"
    SIZE 8
  END
  KEYSIZE 18 12
END
"#,
    );
    let seen = scan_legend(&body);
    // LABEL appears once at the top level; its body (TYPE/FONT/SIZE) is not surfaced.
    assert_eq!(seen, vec!["STATUS", "LABEL", "KEYSIZE"]);
}

#[test]
fn scan_legend_dedupes_repeated_directives() {
    let body = legend_body(
        r#"
LEGEND
  KEYSIZE 18 12
  KEYSIZE 20 10
END
"#,
    );
    assert_eq!(scan_legend(&body), vec!["KEYSIZE"]);
}

#[test]
fn scan_legend_empty_body_returns_empty() {
    let body = legend_body(
        r#"
LEGEND
END
"#,
    );
    assert!(scan_legend(&body).is_empty());
}

#[test]
fn translate_round_trips_legend_without_error() {
    let src = r#"
MAP
  NAME "demo"
  LEGEND
    POSITION LR
    SIZE 200 100
    LABEL
      FONT "sans"
      SIZE 8
    END
  END
  LAYER
    NAME "roads"
    TYPE LINE
  END
END
"#;
    // walks to completion, picks up the layer after the LEGEND block.
    let skel = translate(src);
    assert_eq!(skel.service_name.as_deref(), Some("demo"));
    assert_eq!(skel.layers.len(), 1);
    assert_eq!(skel.layers[0].name, "roads");
}
