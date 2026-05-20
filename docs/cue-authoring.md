# CUE authoring

CUE is the authoring surface for MARS service definitions; JSON is the wire
format produced by the operator and consumed by pods. `mars validate` accepts
both `.cue` files and CUE module directories, evaluates them through the
pinned `cue` CLI, and runs the same semantic validation that pods would. The
sibling `.yaml` path is still supported until Phase E.

## Installing `cue`

Pinned at **v0.16.1** (matches CI and the operator image):

```sh
go install cuelang.org/go/cmd/cue@v0.16.1
export PATH="$HOME/go/bin:$PATH"
cue version   # cue version v0.16.1
```

`mars validate` invokes `cue` as a subprocess and expects it on `PATH`. The
operator container ships the same pinned binary.

## Editor setup

Upstream wiki for the language server:
<https://github.com/cue-lang/cue/wiki/LSP:-Getting-started>.

- **VSCode**: install the official "CUE" extension. It bundles `cue lsp`
  discovery; nothing further is required if `cue` is on `PATH`.
- **Neovim**: the wiki page above has a `nvim-lspconfig` snippet. In short,
  add `lspconfig.cue.setup { cmd = { "cue", "lsp" } }` once `cue` is on
  `PATH`.
- **Helix**: no built-in language entry; add this to `~/.config/helix/languages.toml`:

  ```toml
  [[language]]
  name = "cue"
  scope = "source.cue"
  file-types = ["cue"]
  roots = ["cue.mod"]
  language-servers = ["cue-lsp"]

  [language-server.cue-lsp]
  command = "cue"
  args = ["lsp"]
  ```

## Module layout

A CUE module is any directory containing a `cue.mod/module.cue` file
declaring the module's import path. Cross-module imports resolve under
`cue.mod/pkg/<module-path>/`. In this repo we wire shared modules through
symlinks; see `dev/config/` as the canonical example:

```
dev/config/
  cue.mod/
    module.cue                       # module: "mars.local/dev-config"
    pkg/github.com/forn/
      mars-schema    -> ../../../../../../cue/mars-schema
      mars-style-lib -> ../../../../../../cue/mars-style-lib
  mars.cue                           # package devconfig
```

`module.cue` is two lines:

```cue
module: "mars.local/your-service"
language: { version: "v0.16.1" }
```

A compact end-to-end fixture (single file, schema-only import) lives at
`crates/support/mars-config/tests/fixtures/minimal.cue` with its shared
`cue.mod/` sibling.

## Top-level field convention

The Rust evaluator unwraps a single top-level key per shape:

| Shape | Top-level key | Schema definition |
|---|---|---|
| Service config | `config:` | `mars.#Config` |
| Render-only definition | `render:` | `mars.#RenderDefinition` |
| Operator deployment | `deployment:` | `mars.#Deployment` |

## Snippets

### Minimal `#Config`

Trimmed from `crates/support/mars-config/tests/fixtures/minimal.cue`:

```cue
package minimal

import mars "github.com/forn/mars-schema:mars_schema"

config: mars.#Config & {
    service: {
        name:          "demo"
        title:         "Demo"
        abstract:      "Minimal fixture"
        contact_email: "ops@example.org"
    }
    sources: [{ type: "postgis", id: "pg", dsn: "${PG_DSN}", native_crs: "EPSG:25832", change_feed: { type: "pgoutput", publication: "p", slot: "s" } }]
    artifacts: {
        store: { type: "fs", path: "/var/lib/mars/store" }
        cache: { path: "/var/cache/mars", max_size: "50GiB" }
    }
    scales: bands: [{ name: "hi", max_denom_exclusive: 25000 }]
    layers: [ /* ... */ ]
}
```

### Importing a vetted style verbatim

```cue
import (
    mars "github.com/forn/mars-schema:mars_schema"
    base "github.com/forn/mars-style-lib:mars_style_lib"
)

config: mars.#Config & {
    styles: {
        poly_water:      base.#water_polygon
        line_road_major: base.#road_major
    }
}
```

### Unification-based tweak

Take a library style and override a single field:

```cue
styles: {
    line_road_minor: base.#road_minor & { stroke_width: 0.5 }
}
```

## Common mistakes

1. **Forgetting the `#` on definition references.** `mars.Config` is a
   regular field lookup and will fail with `field not found`. The schema
   exports definitions: write `mars.#Config`, `mars.#StyleEntry`, etc.
2. **Hash-prefixed style ref names.** The library exports definitions
   (`base.#road_minor`), but the `styles:` map and `{type: "ref", name:
   "..."}` selector use plain string keys. Write `styles: { road_minor:
   base.#road_minor }` and reference it as `{type: "ref", name:
   "road_minor"}`, not `"#road_minor"`.
3. **Unification order with closed definitions.** Schema definitions are
   closed. When tweaking, put the base definition on the left and your
   override on the right: `base.#road_minor & { stroke_width: 0.5 }`.
   Reversing the order leaves the base unconstrained on the right side and
   surfaces confusing "incomplete value" errors.

## Migration: operator CRD breaking change (Phase C)

Phase C reshapes `DefinitionSpec` on the `MarsService` CRD (inline becomes a
multi-file map, ConfigMap refs gain an `entry:` field, etc.). The project
policy is a clean cut: no shim, no version bump. Any test cluster running an
older operator must drop and reapply the CRD when upgrading:

```sh
kubectl delete crd marsservices.mars.forn.dk
helm upgrade --install mars-operator charts/mars-operator
```

Existing `MarsService` objects authored against the old shape will not
round-trip; recreate them from the new CUE-flavoured `spec.definition`.
