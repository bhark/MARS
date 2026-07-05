#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::emitter::SymbolDef;
use crate::scanner::scan;

use super::*;

#[test]
fn resolve_symbols_reads_wrapped_symbolset_blocks() {
    // mirrors the real symbolset shape: an outer SYMBOLSET ... END wrapper
    // (not a scanner block opener) around several typed SYMBOL blocks.
    let src = r#"SYMBOLSET
  SYMBOL
    NAME "T"
    TYPE truetype
    FONT "arial-bold"
    CHARACTER "T"
  END
  SYMBOL
    NAME "circle_empty"
    TYPE ellipse
    FILLED false
    POINTS
      1 1
    END
  END
  SYMBOL
    NAME "trekant"
    TYPE vector
    POINTS
      0 4
      2 0
      4 4
      0 4
    END
  END
END
"#;
    let syms = resolve_symbols(&scan(src));
    let by_name = |n: &str| syms.iter().find(|s| s.name == n).map(|s| &s.def);

    match by_name("T") {
        Some(SymbolDef::Glyph { font_family, character }) => {
            assert_eq!(font_family, "arial-bold");
            assert_eq!(character, "T");
        }
        other => panic!("expected glyph for T, got {other:?}"),
    }
    assert!(matches!(by_name("circle_empty"), Some(SymbolDef::Circle)));
    match by_name("trekant") {
        Some(SymbolDef::VectorShape { points, .. }) => assert_eq!(points.len(), 4),
        other => panic!("expected vector shape for trekant, got {other:?}"),
    }
    // the outer SYMBOLSET/END wrapper contributes no phantom symbols.
    assert_eq!(syms.len(), 3);
}

#[test]
fn load_reads_symbolset_from_disk() {
    let tmp = std::env::temp_dir().join("mars_import_symbolset_load_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let path = tmp.join("symbols.sym");
    std::fs::write(
        &path,
        "SYMBOLSET\n SYMBOL\n  NAME \"square\"\n  TYPE vector\n  FILLED true\n  POINTS\n   0 0\n   0 1\n   1 1\n   1 0\n   0 0\n  END\n END\nEND\n",
    )
    .unwrap();
    let syms = load(&path);
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].name, "square");
    assert!(matches!(syms[0].def, SymbolDef::VectorShape { filled: true, .. }));
}

#[test]
fn load_missing_file_warns_and_yields_nothing() {
    let syms = load(std::path::Path::new("/nonexistent/does-not-exist.sym"));
    assert!(syms.is_empty());
}
