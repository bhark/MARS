#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::data_lift::{LiftedBinding, lift_inline_subquery, parse_data, unwrap_subquery};
use super::*;
use crate::emitter::MarkerKind;

#[test]
fn translate_extracts_name_title_and_layers() {
    let src = r#"
MAP
  NAME "demo"
  TITLE "Demo Service"
  LAYER
    NAME "roads"
    TYPE LINE
  END
  LAYER
    NAME "buildings"
    TYPE POLYGON
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.service_name.as_deref(), Some("demo"));
    assert_eq!(skel.service_title.as_deref(), Some("Demo Service"));
    let names: Vec<&str> = skel.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["roads", "buildings"]);
}

#[test]
fn translate_extracts_classes_and_sources() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "roads"
    TYPE LINE
    DATA "geometri FROM roads_table"
    CLASS
      NAME "main"
      EXPRESSION ([type] = 'main')
      STYLE
        COLOR 190 190 190
        WIDTH 1.6
      END
    END
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers.len(), 1);
    let layer = &skel.layers[0];
    assert_eq!(layer.name, "roads");
    assert_eq!(layer.geom_kind.as_deref(), Some("line"));
    assert_eq!(layer.sources.len(), 1);
    assert_eq!(layer.sources[0].source_table(), "roads_table");
    assert_eq!(layer.sources[0].geometry_column, "geometri");
    assert_eq!(layer.classes.len(), 1);
    assert_eq!(layer.classes[0].name, "main");
    assert_eq!(layer.classes[0].when.as_deref(), Some("type = 'main'"));
    assert!(!skel.styles.is_empty());
}

#[test]
fn translate_expands_scaletoken() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "buildings"
    TYPE POLYGON
    DATA "geometri FROM buildings_table"
    SCALETOKEN
      NAME "scale"
      VALUES
        "0" "buildings_0"
        "1000" "buildings_1"
      END
    END
    CLASS
      NAME "default"
      EXPRESSION ("1" = "1")
      STYLE
        COLOR 250 250 250
        OUTLINECOLOR 180 180 180
        WIDTH 0.6
      END
    END
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers.len(), 1);
    let layer = &skel.layers[0];
    assert_eq!(layer.sources.len(), 2);
    assert_eq!(layer.sources[0].source_table(), "buildings_0");
    assert_eq!(layer.sources[0].min_denom_inclusive, None);
    assert_eq!(layer.sources[0].max_denom_exclusive, Some(1000));
    assert_eq!(layer.sources[1].source_table(), "buildings_1");
    assert_eq!(layer.sources[1].min_denom_inclusive, Some(1000));
    assert_eq!(layer.sources[1].max_denom_exclusive, None);
}

#[test]
fn translate_scaletoken_strips_geom_prefix() {
    // buckets carrying a full `<geom> FROM <ref>` DATA expression get the geom
    // column stripped before lifting; a bare table and a liftable subquery
    // both land as clean single-table `from:` references.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "streams"
    TYPE LINE
    SCALETOKEN
      NAME "lvl"
      VALUES
        "0" "geometri from geodanmark.streams using unique ogc_fid using srid=25832"
        "25000" "geometri FROM (SELECT * FROM simplified.streams_20m WHERE midtebredde in ('12-','2.5-12')) as foo USING UNIQUE id"
      END
    END
    DATA "%lvl%"
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    assert_eq!(layer.sources.len(), 2);
    assert_eq!(layer.sources[0].source_table(), "geodanmark.streams");
    assert_eq!(layer.sources[0].geometry_column, "geometri");
    assert_eq!(layer.sources[1].source_table(), "simplified.streams_20m");
    assert_eq!(layer.sources[1].geometry_column, "geometri");
    let f = layer.sources[1].filter.as_deref().expect("subquery filter lifted");
    assert!(f.contains("midtebredde"), "filter carries the inline WHERE: {f}");
    // each bucket carries its own `using unique <col>`; it wins per-tier.
    assert_eq!(layer.sources[0].id_column.as_deref(), Some("ogc_fid"));
    assert_eq!(layer.sources[1].id_column.as_deref(), Some("id"));
}

#[test]
fn scaletoken_substitutes_bucket_into_schema_qualified_template() {
    // mapfile embeds the scaletoken placeholder in a schema-qualified table with
    // an alias; each bucket expands in place (schema prefix kept, alias dropped)
    // and inherits the DATA-line `using unique` id.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "land"
    TYPE POLYGON
    SCALETOKEN
      NAME "%lvl%"
      VALUES
        "0" "landpolygon10"
        "25000" "landpolygon25"
      END
    END
    DATA "geometri FROM topo.%lvl% AS foo USING UNIQUE ogc_fid USING srid=25832"
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    assert_eq!(layer.sources.len(), 2);
    assert_eq!(layer.sources[0].source_table(), "topo.landpolygon10");
    assert_eq!(layer.sources[1].source_table(), "topo.landpolygon25");
    assert_eq!(layer.sources[0].geometry_column, "geometri");
    assert_eq!(layer.sources[0].id_column.as_deref(), Some("ogc_fid"));
    assert_eq!(layer.sources[1].id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn translate_disambiguates_duplicate_layer_names() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "dup"
    TYPE LINE
  END
  LAYER
    NAME "dup"
    TYPE POLYGON
  END
  LAYER
    NAME "dup"
    TYPE POINT
  END
END
"#;
    let skel = translate(src);
    let names: Vec<&str> = skel.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["dup", "dup-2", "dup-3"]);
}

#[test]
fn canonicalizes_divergent_id_column_prefers_ogc_fid() {
    // two layers share one table with different `using unique` keys; the shared
    // page set needs one identity - ogc_fid wins even when objectid is seen first.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "a"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique objectid using srid=25832"
  END
  LAYER
    NAME "b"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique ogc_fid using srid=25832"
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers[0].sources[0].id_column.as_deref(), Some("ogc_fid"));
    assert_eq!(skel.layers[1].sources[0].id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn canonicalize_leaves_distinct_filters_independent() {
    // same table under different filters = distinct page sets; each keeps its own id.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "a"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique objectid using srid=25832"
    FILTER ([kind] = 'x')
  END
  LAYER
    NAME "b"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique ogc_fid using srid=25832"
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers[0].sources[0].id_column.as_deref(), Some("objectid"));
    assert_eq!(skel.layers[1].sources[0].id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn unions_divergent_attributes_for_shared_binding() {
    // two layers share one (table, no-filter) page set but each class predicate
    // projects a different column; the shared binding must carry the union.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "a"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique ogc_fid using srid=25832"
    CLASS
      EXPRESSION ([kind] = 'x')
      STYLE
        COLOR 0 0 0
      END
    END
  END
  LAYER
    NAME "b"
    TYPE POLYGON
    DATA "geometri from shared.tbl using unique ogc_fid using srid=25832"
    CLASS
      EXPRESSION ([type] = 'y')
      STYLE
        COLOR 0 0 0
      END
    END
  END
END
"#;
    let skel = translate(src);
    let a: Vec<&str> = skel.layers[0].sources[0]
        .attributes
        .iter()
        .map(String::as_str)
        .collect();
    let b: Vec<&str> = skel.layers[1].sources[0]
        .attributes
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(a, vec!["kind", "type"]);
    assert_eq!(b, vec!["kind", "type"]);
}

#[test]
fn translate_empty_map_name_treated_as_absent() {
    let src = r#"
MAP
  NAME ""
  LAYER
    NAME "l1"
    TYPE LINE
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.service_name, None);
}

#[test]
fn translate_skips_raster_layer_with_warning() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "ortho"
    TYPE RASTER
    DATA "ortho.tif"
  END
  LAYER
    NAME "roads"
    TYPE LINE
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers.len(), 1);
    assert!(
        skel.layers.iter().all(|l| l.name != "ortho"),
        "RASTER layer should be skipped"
    );
    let roads = skel.layers.iter().find(|l| l.name == "roads").expect("roads layer");
    assert_eq!(roads.geom_kind.as_deref(), Some("line"));
}

#[test]
fn translate_still_skips_query_layer() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "phantom"
    TYPE QUERY
  END
  LAYER
    NAME "roads"
    TYPE LINE
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.layers.len(), 1);
    assert_eq!(skel.layers[0].name, "roads");
}

#[test]
fn unsupported_construct_does_not_break_translation() {
    let src = r#"
MAP
  NAME "x"
  SYMBOL
    NAME "dot"
    TYPE ELLIPSE
    POINTS 1 1 END
    FILLED TRUE
  END
  LAYER
    NAME "l1"
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.service_name.as_deref(), Some("x"));
    assert_eq!(skel.layers.len(), 1);
    assert_eq!(skel.layers[0].name, "l1");
}

#[test]
fn lift_inline_subquery_extracts_table_and_where() {
    match lift_inline_subquery("(SELECT * FROM simplified.streams WHERE midtebredde IN ('12-', '2.5-12'))") {
        LiftedBinding::Table { table, filter } => {
            assert_eq!(table, "simplified.streams");
            let f = filter.expect("filter lifted");
            assert!(f.contains("midtebredde"));
            assert!(f.contains("12-"));
        }
        other => panic!("expected table binding, got {other:?}"),
    }
}

#[test]
fn lift_inline_subquery_passes_through_bare_table() {
    match lift_inline_subquery("simplified.streams") {
        LiftedBinding::Table { table, filter } => {
            assert_eq!(table, "simplified.streams");
            assert!(filter.is_none());
        }
        other => panic!("expected table binding, got {other:?}"),
    }
}

#[test]
fn lift_inline_subquery_emits_sql_for_join() {
    let raw = "(SELECT * FROM a JOIN b ON a.id = b.id WHERE x = 1)";
    match lift_inline_subquery(raw) {
        LiftedBinding::Sql { sql } => assert_eq!(sql, raw),
        other => panic!("expected sql binding, got {other:?}"),
    }
}

#[test]
fn lift_inline_subquery_emits_sql_for_subselect_in_from() {
    let raw = "(SELECT a.id, a.geom FROM (SELECT id, geom FROM t WHERE z > 0) AS a WHERE a.id > 0)";
    match lift_inline_subquery(raw) {
        LiftedBinding::Sql { sql } => assert_eq!(sql, raw),
        other => panic!("expected sql binding, got {other:?}"),
    }
}

#[test]
fn lift_inline_subquery_emits_sql_for_unparseable_where() {
    // BETWEEN is outside the mars-expr DSL; rather than fabricate an invalid
    // filter the whole subquery stays a sql: binding.
    let raw = "(SELECT * FROM t WHERE areal BETWEEN 1 AND 2)";
    match lift_inline_subquery(raw) {
        LiftedBinding::Sql { sql } => assert_eq!(sql, raw),
        other => panic!("expected sql binding, got {other:?}"),
    }
}

#[test]
fn lift_inline_subquery_emits_sql_for_projected_columns() {
    // a non-`*` projection carries derived columns a table binding would drop;
    // keep the whole subquery so the computed column survives.
    let raw = "(SELECT *, upper(skrivemaade) AS skrivemaade_upper2 FROM t WHERE areal < 40000000)";
    match lift_inline_subquery(raw) {
        LiftedBinding::Sql { sql } => assert_eq!(sql, raw),
        other => panic!("expected sql binding, got {other:?}"),
    }
    // an explicit column list is likewise non-`*` and must not lift.
    match lift_inline_subquery("(SELECT id, geom FROM t)") {
        LiftedBinding::Sql { .. } => {}
        other => panic!("expected sql binding, got {other:?}"),
    }
}

#[test]
fn parse_data_extracts_using_unique_bare_col() {
    let p = parse_data(Some(
        "geometri from geodanmark.parkering using unique ogc_fid using srid=25832",
    ));
    assert_eq!(p.geom_column.as_deref(), Some("geometri"));
    assert_eq!(p.table.as_deref(), Some("geodanmark.parkering"));
    assert_eq!(p.id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn parse_data_using_unique_is_case_insensitive_and_srid_first() {
    let p = parse_data(Some("geometri FROM t USING srid=25832 USING UNIQUE ogc_fid"));
    assert_eq!(p.table.as_deref(), Some("t"));
    assert_eq!(p.id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn parse_data_using_unique_accepts_quoted_col() {
    let p = parse_data(Some("geometri from t using unique \"ogc_fid\""));
    assert_eq!(p.table.as_deref(), Some("t"));
    assert_eq!(p.id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn parse_data_bare_table_with_using_unique() {
    // scaletoken buckets are often a bare `<table> using unique <col>`.
    let p = parse_data(Some("geodanmark.skov using unique ogc_fid"));
    assert_eq!(p.geom_column, None);
    assert_eq!(p.table.as_deref(), Some("geodanmark.skov"));
    assert_eq!(p.id_column.as_deref(), Some("ogc_fid"));
}

#[test]
fn parse_data_without_using_unique_has_no_id() {
    let p = parse_data(Some("geom from roads using srid=25832"));
    assert_eq!(p.table.as_deref(), Some("roads"));
    assert_eq!(p.id_column, None);
}

#[test]
fn unwrap_subquery_strips_outer_parens_and_alias() {
    // the compiler re-wraps a sql binding as `(<sql>)`; the emitted text must be
    // the bare SELECT so the wrap doesn't become `((...) AS foo)` (a syntax error).
    assert_eq!(
        unwrap_subquery("(SELECT *, upper(x) AS y FROM t WHERE a < 1) AS foo"),
        "SELECT *, upper(x) AS y FROM t WHERE a < 1"
    );
    assert_eq!(unwrap_subquery("(select * from t) as foo"), "select * from t");
}

#[test]
fn unwrap_subquery_matches_nested_parens_depth_aware() {
    // the outer close paren is NOT the last `)`; depth matching must find it.
    assert_eq!(
        unwrap_subquery("(SELECT * FROM t WHERE x IN (1, 2)) AS foo"),
        "SELECT * FROM t WHERE x IN (1, 2)"
    );
    // a `)` inside a string literal must not be treated as structural.
    assert_eq!(
        unwrap_subquery("(SELECT * FROM t WHERE s IN ('a)b')) AS foo"),
        "SELECT * FROM t WHERE s IN ('a)b')"
    );
}

#[test]
fn unwrap_subquery_passthrough_bare_and_no_alias() {
    assert_eq!(unwrap_subquery("SELECT * FROM t"), "SELECT * FROM t");
    assert_eq!(unwrap_subquery("(SELECT * FROM t)"), "SELECT * FROM t");
}

#[test]
fn normalize_n_plus_one_handles_round_bases() {
    assert_eq!(normalize_n_plus_one(0), 0);
    assert_eq!(normalize_n_plus_one(1), 1);
    assert_eq!(normalize_n_plus_one(101), 100);
    assert_eq!(normalize_n_plus_one(2_501), 2_500);
    assert_eq!(normalize_n_plus_one(25_001), 25_000);
    assert_eq!(normalize_n_plus_one(100_001), 100_000);
    // not on a round base - left alone.
    assert_eq!(normalize_n_plus_one(2_502), 2_502);
    assert_eq!(normalize_n_plus_one(123), 123);
}

#[test]
fn parse_scale_token_normalizes_n_plus_one() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "buildings"
    TYPE POLYGON
    DATA "geometri FROM buildings_table"
    SCALETOKEN
      NAME "scale"
      VALUES
        "0" "buildings_0"
        "25001" "buildings_1"
      END
    END
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    assert_eq!(layer.sources[0].max_denom_exclusive, Some(25_000));
}

#[test]
fn translate_symbol_circle_then_class_emits_marker() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "circle"
    TYPE ELLIPSE
    POINTS 1 1 END
    FILLED TRUE
  END
  LAYER
    NAME "stops"
    TYPE POINT
    DATA "geom FROM stops"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "circle"
        SIZE 8
        COLOR 30 30 30
      END
    END
  END
END
"#;
    let skel = translate(src);
    assert!(skel.symbols.contains_key("circle"));
    // the style emitted for `stops` class default should carry a marker.
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_stops_"))
        .expect("point style emitted");
    let m = style.marker.as_ref().expect("marker resolved from SYMBOL");
    match m {
        crate::emitter::EmitMarker::Builtin { kind, size, .. } => {
            assert_eq!(*kind, MarkerKind::Circle);
            assert!((size - 8.0).abs() < f32::EPSILON);
        }
        other => panic!("expected builtin marker, got {other:?}"),
    }
}

#[test]
fn translate_symbol_hatch_then_class_emits_fill_kind_hatch() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "lines"
    TYPE HATCH
    ANGLE 45
    SIZE 4
  END
  LAYER
    NAME "wetlands"
    TYPE POLYGON
    DATA "geom FROM wetlands"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "lines"
        WIDTH 0.5
        COLOR 100 110 120
      END
    END
  END
END
"#;
    let skel = translate(src);
    let def = skel.symbols.get("lines").expect("hatch symbol parsed");
    assert!(matches!(def, crate::emitter::SymbolDef::Hatch { .. }));
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("poly_wetlands_"))
        .expect("polygon style emitted");
    match &style.fill {
        Some(crate::emitter::EmitFill::Hatch {
            spacing,
            angle_deg,
            line_width,
            colour,
        }) => {
            assert!((spacing - 4.0).abs() < f32::EPSILON);
            assert!((angle_deg - 45.0).abs() < f32::EPSILON);
            assert!((line_width - 0.5).abs() < f32::EPSILON);
            assert_eq!(*colour, mars_style::Colour::rgb(100, 110, 120));
        }
        other => panic!("expected hatch fill, got {other:?}"),
    }
}

#[test]
fn translate_unknown_symbol_reference_warns_and_no_marker_emitted() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "x"
    TYPE POINT
    DATA "geom FROM t"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "missing"
        SIZE 6
      END
    END
  END
END
"#;
    let skel = translate(src);
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_x_"))
        .expect("style emitted");
    // unknown SYMBOL reference: marker stays None, fill stays None
    // (the STYLE block had no COLOR). config-validation will accept
    // this as a no-op style; operator can hand-edit.
    assert!(style.marker.is_none());
    assert!(style.fill.is_none());
}

#[test]
fn classitem_expands_named_classes_into_implicit_predicates() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "roads"
    TYPE LINE
    DATA "geom FROM r"
    CLASSITEM "type"
    CLASS
      NAME "main"
      STYLE
        COLOR 0 0 0
      END
    END
    CLASS
      NAME "side"
      STYLE
        COLOR 200 200 200
      END
    END
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    assert_eq!(layer.classes[0].when.as_deref(), Some("type = 'main'"));
    assert_eq!(layer.classes[1].when.as_deref(), Some("type = 'side'"));
}

#[test]
fn labelitem_fills_text_when_label_has_no_text() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "places"
    TYPE POINT
    DATA "geom FROM p"
    LABELITEM "name"
    LABEL
      FONT "Sans"
      SIZE 10
      COLOR 0 0 0
    END
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    let lbl = layer.label.as_ref().expect("label emitted");
    assert_eq!(lbl.text, "{name}");
}

#[test]
fn label_angle_follow_sets_line_placement() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "roads"
    TYPE LINE
    DATA "geom FROM r"
    LABEL
      TEXT "{name}"
      ANGLE FOLLOW
      REPEATDISTANCE 250
    END
  END
END
"#;
    let skel = translate(src);
    let lbl = skel.layers[0].label.as_ref().expect("label emitted");
    let p = lbl.placement_line.expect("line placement");
    assert!((p.repeat_m.unwrap() - 250.0).abs() < 1e-3);
}

#[test]
fn symbol_pixmap_type_translates_to_image_fill() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "brick"
    TYPE PIXMAP
    IMAGE "/abs/path/brick.png"
  END
  LAYER
    NAME "walls"
    TYPE POLYGON
    DATA "geom FROM w"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "brick"
      END
    END
  END
END
"#;
    let skel = translate(src);
    match skel.symbols.get("brick") {
        Some(crate::emitter::SymbolDef::Pixmap { source_image }) => {
            assert_eq!(source_image.as_deref(), Some("/abs/path/brick.png"));
        }
        other => panic!("expected SymbolDef::Pixmap, got {other:?}"),
    }
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("poly_walls_"))
        .expect("polygon style emitted");
    match &style.fill {
        Some(crate::emitter::EmitFill::Image { name }) => assert_eq!(name, "brick"),
        other => panic!("expected EmitFill::Image, got {other:?}"),
    }
}

#[test]
fn symbol_truly_unknown_type_lands_as_typed_not_implemented() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "weird"
    TYPE CARTOLINE
  END
  LAYER
    NAME "stations"
    TYPE POINT
    DATA "geom FROM s"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "weird"
        SIZE 8
      END
    END
  END
END
"#;
    let skel = translate(src);
    match skel.symbols.get("weird") {
        Some(crate::emitter::SymbolDef::NotImplemented { raw_type }) => {
            assert_eq!(raw_type, "CARTOLINE");
        }
        other => panic!("expected NotImplemented variant, got {other:?}"),
    }
}

#[test]
fn symbol_truetype_resolves_to_glyph_marker() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "letter_t"
    TYPE TRUETYPE
    FONT "sans"
    CHARACTER "T"
  END
  LAYER
    NAME "stations"
    TYPE POINT
    DATA "geom FROM s"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "letter_t"
        SIZE 14
      END
    END
  END
END
"#;
    let skel = translate(src);
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_stations_"))
        .expect("point style emitted");
    let m = style.marker.as_ref().expect("glyph marker");
    match m {
        crate::emitter::EmitMarker::Glyph {
            font_family,
            character,
            size,
            ..
        } => {
            assert_eq!(font_family, "sans");
            assert_eq!(character, "T");
            assert!((size - 14.0).abs() < f32::EPSILON);
        }
        other => panic!("expected glyph marker, got {other:?}"),
    }
}

#[test]
fn multi_style_class_emits_passes_in_declared_order() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "boundaries"
    TYPE POLYGON
    DATA "geom FROM b"
    CLASS
      NAME "default"
      STYLE
        COLOR 240 240 230
      END
      STYLE
        OUTLINECOLOR 40 40 60
        WIDTH 4
      END
      STYLE
        OUTLINECOLOR 220 220 240
        WIDTH 1.5
      END
    END
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    let cls = &layer.classes[0];
    match &cls.style {
        crate::emitter::ClassStyleAttach::Passes(passes) => {
            assert_eq!(passes.len(), 3, "three STYLE blocks should yield three passes");
            // pass 0: solid fill, no stroke
            assert!(matches!(passes[0].fill, Some(crate::emitter::EmitFill::Hex(_))));
            assert!(passes[0].stroke.is_none());
            // pass 1: thick dark stroke, no fill
            assert!(passes[1].fill.is_none());
            assert_eq!(passes[1].stroke, Some(mars_style::Colour::rgb(40, 40, 60)));
            assert_eq!(passes[1].stroke_width, Some(4.0));
            // pass 2: thin light stroke, no fill
            assert!(passes[2].fill.is_none());
            assert_eq!(passes[2].stroke, Some(mars_style::Colour::rgb(220, 220, 240)));
            assert_eq!(passes[2].stroke_width, Some(1.5));
        }
        other => panic!("expected ClassStyleAttach::Passes, got {other:?}"),
    }
    // multi-pass classes do not register named entries in the styles
    // registry; this layer's class should not appear by its style_name.
    assert!(skel.styles.iter().all(|s| !s.name.starts_with("poly_boundaries_")));
}

#[test]
fn single_style_class_still_emits_ref_attachment() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "x"
    TYPE LINE
    DATA "geom FROM x"
    CLASS
      NAME "default"
      STYLE
        COLOR 0 0 0
        WIDTH 1
      END
    END
  END
END
"#;
    let skel = translate(src);
    let cls = &skel.layers[0].classes[0];
    match &cls.style {
        crate::emitter::ClassStyleAttach::Ref(name) => {
            assert!(skel.styles.iter().any(|s| &s.name == name));
        }
        other => panic!("expected ClassStyleAttach::Ref, got {other:?}"),
    }
}

#[test]
fn symbol_vector_with_points_resolves_to_vector_shape() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "trekant"
    TYPE VECTOR
    FILLED TRUE
    POINTS
      0 0
      1 0
      0.5 1
    END
  END
  LAYER
    NAME "x"
    TYPE POINT
    DATA "geom FROM t"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "trekant"
        SIZE 8
      END
    END
  END
END
"#;
    let skel = translate(src);
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_x_"))
        .expect("point style emitted");
    let m = style.marker.as_ref().expect("vector marker");
    match m {
        crate::emitter::EmitMarker::Vector {
            points, filled, size, ..
        } => {
            assert_eq!(points.len(), 3);
            assert!(*filled);
            assert!((size - 8.0).abs() < f32::EPSILON);
        }
        other => panic!("expected vector marker, got {other:?}"),
    }
}

#[test]
fn complex_data_inline_select_falls_back_to_sql_binding() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "joined"
    TYPE LINE
    DATA "geom FROM (SELECT a.geom FROM a JOIN b USING (id) WHERE x = 1) AS r"
    CLASS
      NAME "default"
      STYLE
        COLOR 0 0 0
      END
    END
  END
END
"#;
    let skel = translate(src);
    let layer = &skel.layers[0];
    assert_eq!(layer.sources.len(), 1);
    match &layer.sources[0].source {
        crate::emitter::BindingSource::Sql(_) => {}
        other => panic!("expected sql binding, got {other:?}"),
    }
}

#[test]
fn map_resolution_lifts_to_service_scale_dpi() {
    let src = r#"
MAP
  NAME "demo"
  RESOLUTION 96
  LAYER
    NAME "x"
    TYPE LINE
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.scale_dpi, Some(96.0));
    let cue = crate::emitter::render(&skel, &crate::emitter::SourceIds::default(), "demo");
    assert!(
        cue.contains("scale_dpi: 96"),
        "rendered cue missing scale_dpi field; got:\n{cue}"
    );
}

#[test]
fn map_maxsize_lifts_to_wms_max_image_dimension() {
    let src = r#"
MAP
  NAME "demo"
  MAXSIZE 8192
  LAYER
    NAME "x"
    TYPE LINE
  END
END
"#;
    let skel = translate(src);
    assert_eq!(skel.wms_max_image_dimension, Some(8192));
    let cue = crate::emitter::render(&skel, &crate::emitter::SourceIds::default(), "demo");
    assert!(
        cue.contains("max_image_dimension: 8192"),
        "rendered cue missing max_image_dimension field; got:\n{cue}"
    );
}

#[test]
fn composite_opacity_lowers_to_style_opacity_multiplier() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "roads"
    TYPE LINE
    DATA "geom FROM r"
    COMPOSITE
      OPACITY 50
    END
    CLASS
      NAME "default"
      STYLE
        COLOR 0 0 0
        WIDTH 1.0
      END
    END
  END
END
"#;
    let skel = translate(src);
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("line_roads_"))
        .expect("line style emitted");
    let op = style.opacity.expect("opacity set from COMPOSITE OPACITY");
    assert!((op - 0.5).abs() < f32::EPSILON);
}

#[test]
fn composite_opacity_composes_with_style_opacity() {
    // mapfile permits both COMPOSITE.OPACITY (layer-wide) and STYLE.OPACITY
    // (per-pass) - mars-style composes multiplicatively at draw time, so
    // we pre-compose at translate time too.
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "x"
    TYPE LINE
    DATA "geom FROM t"
    COMPOSITE
      OPACITY 50
    END
    CLASS
      NAME "default"
      STYLE
        COLOR 0 0 0
        OPACITY 40
      END
    END
  END
END
"#;
    let skel = translate(src);
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("line_x_"))
        .expect("line style emitted");
    let op = style.opacity.expect("opacity set");
    // 0.5 * 0.4 = 0.2
    assert!((op - 0.2).abs() < 1e-5);
}

#[test]
fn comments_and_case_are_handled() {
    let src = r#"
map # top-level
  name "abc"   # service name
  layer
    name "only"
  end
end
"#;
    let skel = translate(src);
    assert_eq!(skel.service_name.as_deref(), Some("abc"));
    assert_eq!(skel.layers.len(), 1);
    assert_eq!(skel.layers[0].name, "only");
}

#[test]
fn apply_font_aliases_rewrites_label_and_symbol_references() {
    let src = r#"
MAP
  NAME "demo"
  SYMBOL
    NAME "letter_t"
    TYPE TRUETYPE
    FONT "sans"
    CHARACTER "T"
  END
  LAYER
    NAME "places"
    TYPE POINT
    DATA "geom FROM p"
    LABEL
      TEXT "{name}"
      FONT "sans"
      SIZE 10
      COLOR 0 0 0
    END
    CLASS
      NAME "default"
      STYLE
        SYMBOL "letter_t"
        SIZE 12
      END
    END
  END
END
"#;
    let tokens = scan(src);
    let mut skel = translate_tokens(&tokens, None, None, false);
    // sanity: pre-rewrite the family is still the alias.
    let label_style = skel
        .styles
        .iter()
        .find(|s| s.style_type == "label")
        .expect("label style emitted");
    assert_eq!(label_style.font_family.as_deref(), Some("sans"));

    let aliases = fontset::from_pairs([("sans", "DejaVu Sans")]);
    apply_font_aliases(&mut skel, &aliases);

    let label_style = skel
        .styles
        .iter()
        .find(|s| s.style_type == "label")
        .expect("label style emitted");
    assert_eq!(label_style.font_family.as_deref(), Some("DejaVu Sans"));

    // glyph marker on the point style: alias also rewritten.
    let point_style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_places_"))
        .expect("point style emitted");
    match point_style.marker.as_ref().expect("glyph marker") {
        crate::emitter::EmitMarker::Glyph { font_family, .. } => {
            assert_eq!(font_family, "DejaVu Sans");
        }
        other => panic!("expected glyph marker, got {other:?}"),
    }

    // symbol-table entry mirrors the style marker rewrite.
    match skel.symbols.get("letter_t").expect("symbol kept") {
        crate::emitter::SymbolDef::Glyph { font_family, .. } => {
            assert_eq!(font_family, "DejaVu Sans");
        }
        other => panic!("expected glyph symbol def, got {other:?}"),
    }
}

#[test]
fn apply_font_aliases_passes_through_unknown_aliases() {
    let src = r#"
MAP
  NAME "demo"
  LAYER
    NAME "places"
    TYPE POINT
    DATA "geom FROM p"
    CLASS
      NAME "default"
      LABEL
        TEXT "{name}"
        FONT "mystery"
        SIZE 10
        COLOR 0 0 0
      END
    END
  END
END
"#;
    let tokens = scan(src);
    let mut skel = translate_tokens(&tokens, None, None, false);
    let aliases = fontset::from_pairs([("sans", "DejaVu Sans")]);
    apply_font_aliases(&mut skel, &aliases);
    let label_style = skel
        .styles
        .iter()
        .find(|s| s.style_type == "label")
        .expect("label style emitted");
    assert_eq!(label_style.font_family.as_deref(), Some("mystery"));
}

#[test]
fn symbolset_directive_loaded_from_disk_resolves_style_symbol() {
    // build a tmp mapfile that points at an external symbolset next to it; a
    // layer referencing one of its symbols must emit the resolved marker
    // rather than dropping it as undefined.
    let tmp = std::env::temp_dir().join("mars_import_symbolset_e2e_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("symbols.sym"),
        r#"SYMBOLSET
  SYMBOL
    NAME "circle_empty"
    TYPE ellipse
    FILLED false
    POINTS
      1 1
    END
  END
END
"#,
    )
    .unwrap();
    let map_path = tmp.join("demo.map");
    std::fs::write(
        &map_path,
        r#"MAP
  NAME "demo"
  SYMBOLSET "symbols.sym"
  LAYER
    NAME "stations"
    TYPE POINT
    DATA "geom FROM s"
    CLASS
      NAME "default"
      STYLE
        SYMBOL "circle_empty"
        SIZE 8
      END
    END
  END
END
"#,
    )
    .unwrap();

    let tokens = crate::scanner::scan_file(&map_path).unwrap();
    let skel = translate_tokens(&tokens, None, map_path.parent(), false);
    assert!(skel.symbols.contains_key("circle_empty"), "symbolset symbol registered");
    let style = skel
        .styles
        .iter()
        .find(|s| s.name.starts_with("point_stations_"))
        .expect("point style emitted");
    match style.marker.as_ref().expect("marker resolved from symbolset symbol") {
        crate::emitter::EmitMarker::Builtin { kind, size, .. } => {
            assert_eq!(*kind, MarkerKind::Circle);
            assert!((size - 8.0).abs() < f32::EPSILON);
        }
        other => panic!("expected builtin marker, got {other:?}"),
    }
}

#[test]
fn fontset_directive_loaded_from_disk_resolves_alias() {
    // build a tmp mapfile that points at a fontset.txt next to it; the
    // fontset references the bundled DejaVu Sans from mars-text so the
    // resolution path is deterministic across hosts.
    let tmp = std::env::temp_dir().join("mars_import_fontset_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let font_src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/support/mars-text/test_fonts/DejaVuSans.ttf");
    if !font_src.exists() {
        // sibling crate not available in this build matrix; skip.
        return;
    }
    let font_dst = tmp.join("DejaVuSans.ttf");
    std::fs::copy(&font_src, &font_dst).unwrap();
    let fontset_path = tmp.join("fonts.list");
    std::fs::write(&fontset_path, "sans DejaVuSans.ttf\n").unwrap();
    let map_path = tmp.join("demo.map");
    std::fs::write(
        &map_path,
        r#"MAP
  NAME "demo"
  FONTSET "fonts.list"
  LAYER
    NAME "places"
    TYPE POINT
    DATA "geom FROM p"
    CLASS
      NAME "default"
      LABEL
        TEXT "{name}"
        FONT "sans"
        SIZE 10
        COLOR 0 0 0
      END
    END
  END
END
"#,
    )
    .unwrap();

    let tokens = crate::scanner::scan_file(&map_path).unwrap();
    let skel = translate_tokens(&tokens, None, map_path.parent(), false);
    let label_style = skel
        .styles
        .iter()
        .find(|s| s.style_type == "label")
        .expect("label style emitted");
    let family = label_style.font_family.as_deref().unwrap();
    assert!(
        family.to_ascii_lowercase().contains("dejavu"),
        "expected dejavu family from alias rewrite, got {family:?}",
    );
}
