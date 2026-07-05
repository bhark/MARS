# mars-import-mapfile

Translates a MapServer mapfile to a MARS CUE service config. The emitted file
imports `github.com/forn/mars-schema` and wraps the body in
`render: mars.#RenderDefinition & { ... }`; evaluate it under a `cue.mod/` that
exposes the schema package (see `docs/cue-authoring.md`).

The translator is **opinionated** and covers the subset of mapfile
constructs the parity harness fixture exercises. Anything outside that
subset is logged as a warning and either skipped or emitted as a
`# TODO: hand-translate` placeholder.

Pure synchronous binary; no `tokio`, no DB.

## Usage

```sh
cargo run -p mars-import-mapfile --locked -- \
  [--include-layer NAME ...] \
  [--postgis-source-id ID] \
  [--vectorfile-source-id ID] \
  [--package NAME] \
  [--output PATH] \
  [--strict] \
  <mapfile>
```

### Flags

- `--include-layer NAME` (repeatable): keep only LAYERs whose `NAME`
  matches one of these values (case-insensitive). Defaults to all
  layers. Use this to narrow a large upstream mapfile down to the
  subset under harness coverage.
- `--postgis-source-id ID` / `--vectorfile-source-id ID`: override the
  default `pg` / `ogr` source ids the emitter binds layers to. Must
  match the operator's `MarsServiceCluster.sourcesCatalog[].id`.
- `--package NAME`: cue package name to emit. Defaults to the slugified
  input file stem, falling back to `service` when the stem is empty or
  starts with a digit.
- `--output PATH`: write to `PATH` (recommended `.cue`) instead of stdout.
- `--strict`: exit with code 2 if any warning was emitted. Useful for
  CI gating; the still-unsupported constructs are `LEGEND`, `FEATURE`,
  `JOIN`, `CLUSTER`, `GRID`, `VALIDATION`.

### Coverage

| Mapfile construct | Behaviour |
|---|---|
| `MAP { ... }` | scanned recursively |
| `INCLUDE` | resolved during scan; cycles detected |
| `MAP NAME / TITLE / MAXSIZE / RESOLUTION` | lifted to `service.*` and `interfaces.wms.max_image_dimension` / `service.scale_dpi` |
| `MAP PROJECTION { init=epsg:NNNN }` | source CRS fallback for OGR layers without a layer-scope PROJECTION |
| `MAP METADATA { ows_* / wms_* }` | lifted into `service.{title, abstract, ows.*, wms.*, contact.*}`; full authority and identifier pair handling |
| `MAP FONTSET "path"` | alias table loaded; LABEL `FONT` / SYMBOL `FONT` references rewritten to resolved family names via `fontdb` |
| `MAP SYMBOLSET "path"` | external `SYMBOL` definitions loaded into the symbol registry up front, so `STYLE.SYMBOL` references resolve against them (mirrors `FONTSET`) |
| `OUTPUTFORMAT { NAME MIMETYPE ... }` | declared MIMETYPEs filtered through `mars_types::ImageFormat::from_mime`; unrenderable mimetypes warned and dropped. Survivors flow into both `interfaces.wms.formats` (served list) and `service.wms.formats.get_map` (OWS-advertised list, unioned with any `wms_getmap_formatlist` METADATA). `FORMATOPTION QUALITY=...` warned and ignored (jpeg quality is a runtime knob in MARS) |
| `IMAGETYPE <name>` | captured and validated against the served list; warns if it doesn't resolve. Currently informational only |
| `LAYER NAME / TITLE / TYPE / DATA / STATUS / TEMPLATE` | mapped to MARS layer fields |
| `LAYER MINSCALEDENOM / MAXSCALEDENOM` | mapped to source `max_denom_exclusive` |
| `LAYER CONNECTION / CONNECTIONTYPE` | POSTGIS lifted to `source.dsn`; OGR / FLATGEOBUF lifted to a vectorfile binding (`uri:` / `format:` / `source_crs:`). FLATGEOBUF is OGR with an implied `.fgb` driver and carries its `/vsi*` path in `DATA` rather than `CONNECTION` |
| `LAYER PROJECTION { init=epsg:NNNN }` | per-layer source CRS (falls back to MAP PROJECTION) |
| `LAYER GROUP "X" / METADATA { wms_layer_group "A/B" }` | lifted to `Layer.group` (slash-prefixed). The hierarchical METADATA form wins over the flat directive. Drives the WMS capabilities `<Layer>` nesting via `mars-wms::capabilities::build_layer_tree` |
| `LAYER METADATA { ows_* / wms_* }` | per-layer title, abstract, keywords, opaque, advertised CRS, metadata URLs, authorities, identifiers, attribution, include items, and request gating (`wms_enable_request`, `wmts_enable_request`) |
| `LAYER PROCESSING "ITEMS=..."` | source `id_column` (heuristic: `ogc_fid` / `id` / `*_fid`) and projected attributes |
| `LAYER COMPOSITE { OPACITY n }` | layer-wide opacity multiplier; composes with per-style `STYLE.OPACITY`. `COMPOP` and other inner directives ignored (renderer work) |
| `SCALETOKEN VALUES { ... }` | expanded to denom-keyed sources, one per bucket |
| `CLASS NAME / TITLE / EXPRESSION / MINSCALEDENOM / MAXSCALEDENOM / STYLE / LABEL` | mapped to MARS class with `when:` and `style: ref` or inline multi-pass |
| `STYLE COLOR / OUTLINECOLOR / WIDTH / OUTLINEWIDTH / PATTERN / SYMBOL / ANGLE / SIZE / OPACITY / OFFSET / GAP / INITIALGAP / LINEJOIN / LINECAP / GEOMTRANSFORM / MINFEATURESIZE` | mapped to MARS Style |
| `SYMBOL { ... }` | parsed; vector / glyph / image variants emitted as MARS `SymbolDef` |
| `LABEL { ... }` | mapped (font/colour/size/halo/priority/distance/position/angle/partials/force subset) |
| `LEGEND / FEATURE / JOIN / CLUSTER / GRID / VALIDATION` | warned, skipped |

### Expression operators

`mars-expr` AST target. The lexer accepts:

- comparison: `=`, `!=`, `<>`, `<`, `<=`, `>`, `>=` and the MapServer
  keyword aliases `EQ`, `NE`, `LT`, `LE`, `GT`, `GE`
- logic: `AND`, `OR`, `NOT` and the C-style aliases `&&`, `||`, `!`
- set membership: `IN (...)`, `NOT IN (...)`
- pattern: `LIKE 'pat'`
- null: `IS NULL`, `IS NOT NULL`
- attribute quoting: `[name]`
- literals: single- and double-quoted strings, integer / float numbers,
  `TRUE` / `FALSE`

CLASSITEM-relative expression shorthand (where the CLASS matches against
the layer's CLASSITEM column rather than a self-contained predicate):

- bareword / quoted literal: lifted to `<classitem> = <literal>`
- `{v1, v2, ...}` set form: lifted to `<classitem> IN (v1, v2, ...)`
- `/pat/` and `/pat/i` regex: lifted to `<classitem> ~ 'pat'` and
  `<classitem> ~* 'pat'`
- `lo-hi` and `lo-` numeric range shorthand: lifted to
  `(<classitem> >= lo AND <classitem> <= hi)` and `<classitem> >= lo`

CLASS NAME without EXPRESSION still picks up the legacy CLASSITEM-equality
expansion (`<classitem> = '<name>'`).

Anything else (math, function calls, exotic operators) emits a typed
`Unsupported` error and a `when: "false"` placeholder; the human-readable
signal is the stderr `warn!` (counted by `--strict`).

## Architecture

- `scanner.rs` - line-based tokeniser; honours quoted strings, strips
  comments outside strings, recursively resolves INCLUDE. Packed-directive
  splitter uses per-block keyword registries.
- `expression/` - mapfile EXPRESSION lexer/parser, lowering to
  `mars-expr` AST.
- `translate/` - per-block parsers; each block kind owns a parser and a
  resolver that defaults/composes into the IR. `output_format.rs`,
  `map_metadata.rs`, `layer_metadata.rs`, `fontset.rs`, `class.rs`,
  `layer.rs`, `symbol.rs`, `label.rs`, `style_block.rs`.
- `emitter/` - data-only IR (`Skeleton` and friends) and `render.rs` that
  walks the skeleton into a `mars_config::RenderDefinition`. Bands are
  derived from the union of source `max_denom_exclusive` breakpoints
  across all kept layers.
- `main.rs` - CLI, walk, and per-construct mapping.

This binary is a composition root and may freely depend on adapter and
support crates; it does not link `tokio` or any I/O port.
