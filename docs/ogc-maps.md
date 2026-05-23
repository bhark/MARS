# OGC API - Maps

MARS serves rendered raster maps over both WMS 1.3.0 (`GetMap`) and OGC API -
Maps 1.0 (Map Render conformance class). Both surfaces share the same render
pipeline; only the wire shape differs. A `GET` to either route with equivalent
inputs returns byte-identical bytes - pinned by the parity test in
`crates/interfaces/mars-http/src/tests_ogc_maps_parity.rs`.

WMS and OGC API - Maps coexist indefinitely. Operators can expose either or
both.

## Enabling

Add an `interfaces.ogc_maps` block to the service config. Fields and defaults
match the schema in `mars-config`
(`crates/support/mars-config/src/model/interfaces.rs`, `OgcMapsConfig`).

```yaml
interfaces:
  ogc_maps:
    enabled: true
    # MIME formats offered. order is not significant; clients select via `f=`.
    formats:
      - image/png
      - image/jpeg
      - image/webp
    # format used when a request omits `f=`. must also appear in `formats`.
    default_format: image/png
    # when true and `f=` is omitted, negotiate image/webp if the Accept header
    # advertises it and webp is in `formats`. honours `default_format` as the
    # fallback.
    prefer_webp_when_accepted: true
    # safety caps per request. defaults match WMS.
    max_image_dimension: 8192
    max_pixels: 16000000
    # Cache-Control max-age on map image responses. seconds.
    map_cache_max_age_seconds: 3600
    # Cache-Control max-age on metadata responses. seconds.
    metadata_cache_max_age_seconds: 300
```

Omit the block (or set `enabled: false`) and every `/ogc/maps/` route returns
`503 Service unavailable`.

## Endpoints

All metadata paths are JSON; map paths are images.

| Method | Path | Returns |
|---|---|---|
| GET | `/ogc/maps` | 308 redirect to `/ogc/maps/` |
| GET | `/ogc/maps/` | Landing page with link relations |
| GET | `/ogc/maps/conformance` | Conformance declaration |
| GET | `/ogc/maps/api` | OpenAPI 3.0 document (`application/vnd.oai.openapi+json;version=3.0`) |
| GET | `/ogc/maps/collections` | Collections list (one per permitted layer) |
| GET | `/ogc/maps/collections/{collectionId}` | Collection metadata |
| GET | `/ogc/maps/collections/{collectionId}/map` | Rendered map - default style |
| GET | `/ogc/maps/collections/{collectionId}/styles/{styleId}/map` | Rendered map - explicit style |
| GET | `/ogc/maps/map?collections=a,b,c` | Dataset-level map - default style per collection |
| GET | `/ogc/maps/styles/{styleId}/map?collections=a,b,c` | Dataset-level map - single style applied to every collection |

## Query parameters

Both image endpoints accept the same query string:

| Name | Required | Description |
|---|---|---|
| `bbox` | yes | `minx,miny,maxx,maxy` (axis order per `bbox-crs` or `crs`) |
| `bbox-crs` | no | CRS the `bbox` coordinates are in. Defaults to `crs`. Reprojection is deferred; today must equal `crs`. |
| `crs` | no | Output CRS. Defaults to OGC CRS84 (`http://www.opengis.net/def/crs/OGC/1.3/CRS84`). |
| `width` | yes | Output image width in pixels |
| `height` | yes | Output image height in pixels |
| `f` | no | Output format. Extension (`png`, `jpeg`, `webp`) or wire MIME (`image/png`). Falls back to `default_format`. |
| `transparent` | no | `true` / `false`. Default false. |
| `bgcolor` | no | `0xRRGGBB`. Wins over `transparent` when both are set, matching WMS 1.3.0. |
| `datetime` | no | ISO 8601 instant. Single instants only; intervals (`start/end`) return 400. |
| `elevation` | no | Numeric height. NaN rejected at parse. |
| _custom_ | no | Any other key not in the reserved list above is treated as a custom dimension axis and matched against the layer's declared axes at render time. |
| `subset` | no | Reserved-but-rejected. Interval subsetting is deferred; a `subset=` value returns 400. |

Axis order matches WMS 1.3.0: geographic CRSes (EPSG:4326, EPSG:4258, ...)
advertise north / east and accept `miny,minx,maxy,maxx`; projected CRSes use
east / north and accept the natural `minx,miny,maxx,maxy`. CRS84 is forced
east / north regardless of its origin.

### Example

```
GET /ogc/maps/collections/parcels/map\
?bbox=691000,6166000,693000,6168000\
&crs=EPSG:25832\
&width=512&height=512\
&f=png\
&bgcolor=0xffffff
```

```
GET /ogc/maps/collections/parcels/styles/highlight/map\
?bbox=691000,6166000,693000,6168000\
&crs=EPSG:25832\
&width=512&height=512\
&transparent=true
```

## Dataset-level map endpoint

In addition to the per-collection paths above, MARS exposes a dataset-level
map endpoint that composes a single render across N collections:

- `GET /ogc/maps/map?collections=a,b,c[&...]` - default style per collection.
- `GET /ogc/maps/styles/{styleId}/map?collections=a,b,c[&...]` - one style applied to every collection in the list.

The `collections` query parameter is a comma-separated list. **Order matters
and is the drawing / z-order**: the last entry renders on top, mirroring WMS
`LAYERS=a,b,c` semantics. Tokens are trimmed of leading and trailing
whitespace; an empty token between commas is a 400 `Invalid parameter`.

All other query parameters (`bbox`, `crs`, `width`, `height`, `f`,
`transparent`, `bgcolor`, dimension axes) apply identically to the
per-collection endpoints. A `?styles=` KVP on the dataset endpoint is **not
honoured**: the only style mechanism for this endpoint is the optional
`/styles/{styleId}/` path segment, which is applied uniformly to every
collection. Pass any `?styles=` value at your discretion - it is treated as
a reserved key and otherwise ignored.

When the styled variant is requested, every collection in the list must
advertise the named style. The first collection that does not is reported
as a 404 `Style not found` keyed to that collection.

### Examples

```
GET /ogc/maps/map\
?collections=parcels,roads,labels\
&bbox=691000,6166000,693000,6168000\
&crs=EPSG:25832\
&width=512&height=512\
&f=png
```

```
GET /ogc/maps/styles/highlight/map\
?collections=parcels,roads\
&bbox=691000,6166000,693000,6168000\
&crs=EPSG:25832\
&width=512&height=512\
&transparent=true
```

### `max_collections` cap

Operators can cap the number of collections accepted per dataset map request
via the `interfaces.ogc_maps.max_collections` knob:

```yaml
interfaces:
  ogc_maps:
    enabled: true
    max_collections: 25
```

Default cap is 100 (mirroring `WmsConfig::max_layers`). Requests over the
cap return 400 `Too many collections` with stable problem type URI
`https://mars.example/errors/ogc-maps/too-many-collections` and a `detail`
naming both the observed count and the configured maximum.

### Cross-protocol parity

The dataset endpoint funnels into the same `Runtime::render` plan as WMS
GetMap. `LAYERS=a,b` over WMS 1.3.0 and `?collections=a,b` over OGC API -
Maps produce byte-identical responses for matching parameters (bbox / crs /
width / height / format). Order changes both surfaces identically. Pinned
by `tests_ogc_maps_parity::wms_layers_ab_matches_ogc_collections_ab`.

## Conformance classes

`GET /ogc/maps/conformance` advertises the URIs MARS satisfies. Authoritative
list in `crates/interfaces/mars-ogc-maps/src/dto/conformance.rs`
(`CONFORMANCE_URIS`):

- `http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core`
- `http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page`
- `http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json`
- `http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30`
- `http://www.opengis.net/spec/ogcapi-common-2/1.0/conf/collections`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/core`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/geodata`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/scaling`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/background`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/spatial-subsetting`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png`
- `http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/jpeg`

### Scaling

The `scaling` class mandates that `width=` and `height=` parameters drive
the rendered output dimensions. MARS honours both as the canonical scaling
mechanism: the resolver fails closed if either is missing, validates against
the configured `max_image_dimension` and `max_pixels` caps, and threads the
pixel dimensions directly into the runtime `RenderPlan`. Verified by
`scaling_width_height_drive_rendered_dimensions` in
`crates/interfaces/mars-http/src/tests_ogc_maps.rs`.

### Background

The `background` class mandates support for background colour and
transparency. MARS honours `bgcolor=0xRRGGBB` and `transparent=true|false`,
deriving the canvas background per the WMS 1.3.0 rule:

| `bgcolor` | `transparent` | Background |
|---|---|---|
| set | any | the configured colour wins |
| unset | `false` (default) | opaque white |
| unset | `true` | fully transparent (None on the RenderPlan) |

Verified by `background_opaque_bgcolor_renders_successfully` and
`background_transparent_renders_successfully` in the same test file.

### Dimensions

`datetime=`, `elevation=`, and any unreserved custom axis name are forwarded
into the runtime `RenderPlan.overrides.dimensions` map and matched against the
manifest's `available_buckets` per the layer's declared `ResolveMode`. Single
ISO 8601 instants only on `datetime=`; intervals (`start/end`) return 400.
`subset=` is reserved-but-rejected pending the OGC API - Common Part 2
subsetting work.

## Pagination

`/ogc/maps/collections` paginates via OGC API - Common Part 2 (`limit` /
`offset`):

| Parameter | Default | Cap |
|---|---|---|
| `limit` | 10 | 1000 (silently clamped) |
| `offset` | 0 | total visible collection count |

When more visible collections exist than the current page covers, the response
adds a `rel="next"` link with the same `limit` and the advanced `offset`.
A `rel="prev"` link surfaces whenever `offset > 0`. The unparameterised
`/collections` URL is the canonical self-link when paging is at defaults.

## Format negotiation

When `f=` is omitted, the edge picks the format in this order:

1. WebP if `prefer_webp_when_accepted` is true and the request `Accept` header
   advertises `image/webp` and `webp` appears in `formats`.
2. `default_format` (when set and in `formats`).
3. First entry in `formats`.
4. 400 `Missing parameter` otherwise.

A request `f=tiff` (or any other unsupported extension/MIME) returns
`400 Invalid parameter`. A supported `f=` value that is absent from `formats`
returns `406 Not acceptable`.

## HTTP caching

Every map and metadata response carries `ETag` and `Cache-Control` headers and
honours `If-None-Match`.

### Image ETag

Deterministic, no body hashing. Formula in
`crates/interfaces/mars-http/src/ogc_maps_cache.rs` (`map_etag`):

```
ETag = blake3(
    config_etag_seed
    || current_manifest_version
    || collection || style_id_or_empty
    || bbox_minx || bbox_miny || bbox_maxx || bbox_maxy
    || crs || bbox_crs || width || height || format_mime
    || transparent || bgcolor_rgba_or_empty
)[..16]
```

Invalidation triggers:

- **Manifest swap**: every artifact recompile bumps the manifest version;
  every image ETag changes atomically with the swap.
- **Config change**: `config_etag_seed` is computed once at router
  construction from `interfaces.ogc_maps` plus per-layer policies plus
  per-layer style lists. Any of the following invalidates every prior image
  validator without needing a manifest swap:
  - toggling `enabled`, `prefer_webp_when_accepted`
  - changing `map_cache_max_age_seconds`, `metadata_cache_max_age_seconds`,
    `max_image_dimension`, `max_pixels`
  - changing the configured `formats` or `default_format`
  - changing a layer's `ServiceOp::OgcMapsGetMap` policy
  - adding/removing/renaming an advertised class on a layer

  See `compute_etag_seed` in the same file for the exact inputs.

### Metadata ETag

Strong validator over the rendered JSON body (`metadata_etag` in
`ogc_tiles_cache.rs`; the helper is shared across all OGC API surfaces).

### Cache-Control

| Surface | Header | Tunable |
|---|---|---|
| Map image | `Cache-Control: public, max-age=<map_cache_max_age_seconds>` | `interfaces.ogc_maps.map_cache_max_age_seconds` (default 3600) |
| Metadata | `Cache-Control: public, max-age=<metadata_cache_max_age_seconds>` | `interfaces.ogc_maps.metadata_cache_max_age_seconds` (default 300) |

## Errors

Error responses use RFC 7807 `application/problem+json`. Shape defined in
`crates/interfaces/mars-http/src/errors_ogc_maps.rs` (`ProblemDetails`).

Status mapping:

| Condition | Status | Title |
|---|---|---|
| Missing required parameter | 400 | `Missing parameter` |
| Invalid parameter value | 400 | `Invalid parameter` |
| Collection unknown or hidden by gating | 404 | `Collection not found` |
| Style unknown on a visible collection | 404 | `Style not found` |
| Format not in `formats` | 406 | `Not acceptable` |
| `OgcMapsGetMap` denied on a visible collection | 403 | `Forbidden` |
| Endpoint disabled / runtime not ready | 503 | `Service unavailable` |

## Per-layer gating

`ServiceOp::OgcMapsGetMap` gates whether a layer is exposed. Default-allow;
set to false in the layer's `request_gating` to hide.

The gating is **existence-hiding**: a layer with `OgcMapsGetMap` denied
disappears from `/ogc/maps/collections` AND `/ogc/maps/collections/{id}`
returns 404 `Collection not found` rather than 403, matching the
OGC API - Tiles contract so a denied collection does not leak its existence.

```yaml
layers:
  - id: parcels
    service_ops:
      ogc_maps_get_map: true
  - id: internal_overlay
    service_ops:
      ogc_maps_get_map: false
```

## Cross-protocol parity

WMS GetMap (`/wms?SERVICE=WMS&REQUEST=GetMap&...`) and OGC API - Maps
(`/ogc/maps/collections/{id}/map?...`) funnel into the same `Runtime::render`
plan after parsing. The byte-identity invariant is asserted by
`tests_ogc_maps_parity.rs` for several `(layer, bbox, crs, w, h, fmt, style,
transparent, bgcolor)` tuples spanning the default-style and styled URL
variants, PNG and JPEG, transparent and opaque-with-bgcolor cases.

## Deferred surfaces

Out of scope for the MVP, explicitly flagged so consumers know not to depend
on them yet:

- **`bbox-crs` reprojection** when `bbox-crs` differs from `crs`. Today the
  resolver returns 400 `Invalid parameter` with the message
  "bbox-crs reprojection deferred; must equal crs for now". Lifting this
  requires wiring a per-request reprojection step before the bbox lands in
  the `RenderPlan`.
- **`subset=` interval subsetting**. Reserved-but-rejected; the OGC API -
  Common Part 2 subsetting work has not yet landed in MARS. `datetime=` and
  `elevation=` carry single instants/numbers (no intervals).
- **`filter` / `cql-filter`** query parameters. The WMS surface ships
  `FILTER=` / `CQL_FILTER=`; the OGC API surface will adopt the spec form
  when the `filter` conformance class lands.
- **Dataset-wide map** (`/ogc/maps/map`). Today every map is per-collection.
  Multi-collection composites await the same multi-layer plumbing the WMS
  surface already has but exposed under the dataset endpoint.

## OpenAPI

`GET /ogc/maps/api` returns the OpenAPI 3.0 document for the surface,
generated at compile time from the handler annotations and DTO schemas
(`utoipa` derive in `mars-ogc-maps` + handler-side `#[utoipa::path(...)]` in
`mars-http`). Content type: `application/vnd.oai.openapi+json;version=3.0`.
