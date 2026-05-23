# OGC API - Features

MARS serves vector features over OGC API - Features 1.0 (the modern JSON/REST
API) and WFS 2.0 (the legacy XML/KVP sibling). Both surfaces share the same
`FeatureSource` adapter against live PostgreSQL; only the wire shape differs.
This document covers the OGC API - Features surface. See `wfs.md` for the WFS
peer.

WFS and OGC API - Features coexist indefinitely. Operators can expose either
or both. A `GET` to the OGC Features `/items` endpoint and a `GET` to the WFS
`GetFeature` operation with equivalent inputs return byte-identical GeoJSON;
pinned by a parity test in `crates/interfaces/mars-http`.

## Parts implemented

- **Part 1: Core** - landing, conformance, collections, items, item.
- **Part 2: CRS by Reference** - `crs=` and `bbox-crs=` parameters honoured.
- **Part 3: Filtering** - CQL2-text plus queryables and schema endpoints.

Representations: `application/geo+json` (default), `application/gml+xml;version=3.2`,
`text/html`.

`Part 4: Create, Replace, Update, Delete` is explicitly out of scope.

## Enabling

Add an `interfaces.ogc_features` block to the service config. Fields and
defaults match the schema in `mars-config`
(`crates/support/mars-config/src/model/interfaces.rs`, `OgcFeaturesConfig`).

```yaml
interfaces:
  ogc_features:
    enabled: true
    # MIME formats offered. clients select via `f=` or Accept.
    formats:
      - application/geo+json
      - application/gml+xml;version=3.2
      - text/html
    # format used when neither `f=` nor a usable Accept is supplied. must
    # also appear in `formats`.
    default_format: application/geo+json
    # hard upper bound on features returned in one response. requests asking
    # for more are clamped at the protocol edge.
    max_features: 10000
    # default count when a request omits `limit=`.
    count_default: 1000
    # additional declared CRS surfaced on collections beyond the binding's
    # native CRS. empty = native-only.
    declared_crs:
      - "http://www.opengis.net/def/crs/EPSG/0/4326"
      - "http://www.opengis.net/def/crs/EPSG/0/3857"
    # Cache-Control max-age on landing / collections / conformance. seconds.
    metadata_cache_max_age_seconds: 300
    # Cache-Control max-age on items responses. seconds.
    items_cache_max_age_seconds: 60
    # toggle for the HTML representation (Part 1 HTML conformance class).
    html: true
```

The block is optional. Omit it (or set `enabled: false`) and every
`/ogc/features/` route returns `503 Service unavailable`.

Because feature delivery requires live PostgreSQL access, the runtime (or
all-in-one) needs the source DSNs that the compiler is already configured
with. The operator (`bin/mars-operator`) auto-injects them into the runtime
Deployment when `ogc_features.enabled` or `wfs.enabled` is set, so operators
do not have to duplicate connection details.

## Endpoints

All paths return JSON unless content-negotiated otherwise. The URL prefix
`/ogc/` namespaces the OGC API surfaces (Tiles, Maps, Styles, Features).

| Method | Path | Returns |
|---|---|---|
| GET | `/ogc/features` | 308 redirect to `/ogc/features/` |
| GET | `/ogc/features/` | Landing page with link relations |
| GET | `/ogc/features/conformance` | Conformance declaration |
| GET | `/ogc/features/api` | OpenAPI 3.0 document (`application/vnd.oai.openapi+json;version=3.0`) |
| GET | `/ogc/features/collections` | Collections list (one per permitted layer with a vector binding) |
| GET | `/ogc/features/collections/{collectionId}` | Collection metadata |
| GET | `/ogc/features/collections/{collectionId}/queryables` | Queryable property descriptor (CQL2 Part 3) |
| GET | `/ogc/features/collections/{collectionId}/schema` | JSON Schema of feature properties |
| GET | `/ogc/features/collections/{collectionId}/items` | Feature collection (paginated) |
| GET | `/ogc/features/collections/{collectionId}/items/{featureId}` | Single feature |

## Content negotiation

Output representation is selected by either the `f=` query parameter or the
`Accept` request header. `f=` wins when both are set.

| `f=` value | MIME | Notes |
|---|---|---|
| `json`, `geojson` | `application/geo+json` | Default. RFC 7946 GeoJSON. |
| `gml` | `application/gml+xml;version=3.2` | GML 3.2 (OGC 07-036). Items only. |
| `html` | `text/html` | Disabled when `html: false`. All metadata endpoints + items. |

The `Accept` header is parsed as a weighted media-range list per RFC 9110. If
no acceptable format is in `formats` the response is `406 Not Acceptable`.

## Query parameters (items)

| Name | Description |
|---|---|
| `bbox` | `minx,miny,maxx,maxy` (axis order per `bbox-crs`). Filters to features intersecting the envelope. |
| `bbox-crs` | CRS the `bbox` coordinates are in. Defaults to OGC CRS84. |
| `crs` | Output CRS. Defaults to OGC CRS84 (`http://www.opengis.net/def/crs/OGC/1.3/CRS84`). Must be in `declared_crs` or the collection's native CRS. |
| `datetime` | RFC 3339 instant or interval (`/`-separated). Filters on the binding's temporal dimension column. |
| `limit` | Max features returned. Clamped to `max_features`. Defaults to `count_default`. |
| `offset` | OFFSET into the matched set. Pagination is offset-based; cursor-based mode is a future option. |
| `filter` | Filter expression (see [Filter language](#filter-language)). |
| `filter-lang` | `cql2-text` (default) or `cql2-json` (see limitations). |
| `filter-crs` | CRS that geometry literals in `filter=` are in. Defaults to `crs`. |
| `sortby` | Comma-separated property list with optional `+`/`-` prefix; e.g. `sortby=-name,+id`. |
| `properties` | Comma-separated attribute allowlist (subset projection). Geometry is always returned. |
| Ad-hoc `?prop=val` | Any other query key matching a queryable property is short-circuited to equality. Use the structured `filter=` for anything beyond equality. |

## Pagination

The items response carries RFC 5988 `Link` headers and an in-body `links`
array with `next` and `prev` relations when more pages exist:

```json
{
  "type": "FeatureCollection",
  "features": [ ... ],
  "numberReturned": 1000,
  "numberMatched": 38421,
  "links": [
    { "rel": "self", "href": "...?limit=1000&offset=0" },
    { "rel": "next", "href": "...?limit=1000&offset=1000" }
  ]
}
```

`numberMatched` is populated when the adapter can compute a cheap `COUNT(*)`
under the same filter; absent when the planner would defeat the count.

## Filter language

### CQL2-text (preferred)

`filter-lang=cql2-text` plus a `filter=` expression. Full CQL2-text support:

- Comparison: `=`, `<>`, `<`, `<=`, `>`, `>=`, `LIKE`, `IN`, `BETWEEN`,
  `IS NULL`.
- Logical: `AND`, `OR`, `NOT`.
- Spatial: `S_INTERSECTS`, `S_WITHIN`, `S_CONTAINS`, `S_DISJOINT`, `S_TOUCHES`,
  `S_CROSSES`, `S_OVERLAPS`, `S_EQUALS`. Geometry literals via `BBOX(minx,miny,maxx,maxy)`
  or WKT (`POINT(...)`, `POLYGON(...)`, ...).
- Temporal: `T_EQUALS`, `T_BEFORE`, `T_AFTER`, `T_DURING`, `T_OVERLAPS`.
- Arithmetic and function calls follow CQL2 Annex A.

Example: `filter=S_INTERSECTS(geom,BBOX(10,55,11,56)) AND class="motorway"`.

### CQL2-json

`filter-lang=cql2-json` is declared in the conformance document. The JSON
encoding is currently a TODO; until landed, requests with
`filter-lang=cql2-json` return `501 Not Implemented`. Use CQL2-text in the
interim.

## Conformance classes

`GET /ogc/features/conformance` advertises the URIs MARS satisfies. The
authoritative list lives in
`crates/interfaces/mars-ogc-features/src/dto/conformance.rs`
(`CONFORMANCE_URIS_CORE` plus `CONFORMANCE_URI_HTML` when `html: true`):

- `http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core`
- `http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/oas30`
- `http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson`
- `http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/gmlsf2`
- `http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/html` (when `html: true`)
- `http://www.opengis.net/spec/ogcapi-features-2/1.0/conf/crs`
- `http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables`
- `http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables-query-parameters`
- `http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/filter`
- `http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/features-filter`
- `http://www.opengis.net/spec/cql2/1.0/conf/cql2-text`
- `http://www.opengis.net/spec/cql2/1.0/conf/cql2-json`

## HTTP caching

Every items and metadata response carries `ETag` and `Cache-Control` headers,
and the routes honour `If-None-Match`. The validators are strong: identical
inputs across replicas produce identical bytes.

| Surface | `Cache-Control` | Tunable |
|---|---|---|
| Landing / conformance / collections | `public, max-age=<metadata_cache_max_age_seconds>` | `interfaces.ogc_features.metadata_cache_max_age_seconds` (default 300) |
| Items / item | `public, max-age=<items_cache_max_age_seconds>` | `interfaces.ogc_features.items_cache_max_age_seconds` (default 60) |

Items ETags fold the manifest version into the seed, so any compile bumps
every prior validator atomically. Live-data semantics still hold within a
single `max-age` window; operators can set `items_cache_max_age_seconds: 0`
to disable caching when zero staleness is required.

## Errors

Error responses use RFC 7807 `application/problem+json`. The shape is defined
in `crates/interfaces/mars-http/src/errors_ogc_features.rs`.

Unknown collection (also returned when a layer denies any of the
collection-listing operations, see below):

```json
{
  "type": "about:blank",
  "title": "Collection not found",
  "status": 404,
  "detail": "collection not found: foo"
}
```

Invalid CQL2 filter:

```json
{
  "type": "about:blank",
  "title": "Invalid parameter",
  "status": 400,
  "detail": "filter: parse error at offset 17: expected ')'"
}
```

Status mapping:

| Condition | Status | Title |
|---|---|---|
| Missing or invalid query/path parameter | 400 | `Missing parameter` / `Invalid parameter` |
| Collection unknown or hidden by gating | 404 | `Collection not found` |
| Feature ID unknown | 404 | `Feature not found` |
| Format not in `formats` | 406 | `Not acceptable` |
| Items denied on a visible collection | 403 | `Forbidden` |
| Unsupported filter feature (e.g. `cql2-json` today) | 501 | `Not implemented` |
| Runtime not ready | 503 | `Service unavailable` |

Runtime-side failures (DB pool exhaustion, statement timeout, etc.) share the
classification table with the WFS responder via `classify_features_error` so
a given runtime condition maps to the same HTTP status on both surfaces.

## Per-layer gating

Seven `ServiceOp` values gate access:

- `ServiceOp::OgcFeaturesGetLanding`
- `ServiceOp::OgcFeaturesGetCollections`
- `ServiceOp::OgcFeaturesGetCollection`
- `ServiceOp::OgcFeaturesGetItems`
- `ServiceOp::OgcFeaturesGetItem`
- `ServiceOp::OgcFeaturesGetQueryables`
- `ServiceOp::OgcFeaturesGetSchema`

The gating contract for `OgcFeaturesGetCollection` is **existence-hiding**: a
layer with the policy denied disappears from `/ogc/features/collections` AND
`/ogc/features/collections/{collectionId}` returns
**404 `Collection not found`** rather than 403. Unknown collections return
the same 404. This keeps the API from confirming the existence of a layer
the caller is not entitled to see.

`OgcFeaturesGetItems` and `OgcFeaturesGetItem` are conventional: a denied
items request on a visible collection returns 403.

Raster-only layers (no vector binding) are auto-gated out of OGC Features
advertisement at config distillation time and never reach the request path.

## Cross-protocol links

When OGC API - Features is enabled, the collection JSON emitted by
`mars-ogc-tiles`, `mars-ogc-maps`, and `mars-ogc-styles` adds a `rel=items`
link pointing at the matching Features collection. When WFS is enabled, a
`rel=alternate` link to the WFS `DescribeFeatureType` for the same type is
added too. The Features collection JSON reciprocates with `rel=tiles`,
`rel=map`, and `rel=styles` links to those surfaces when they are enabled.
This makes cross-surface discovery a single hop without out-of-band
configuration.

## Examples

Landing:

```sh
curl -s 'http://localhost:8080/ogc/features/' | jq
```

Conformance:

```sh
curl -s 'http://localhost:8080/ogc/features/conformance' | jq
```

Collections list:

```sh
curl -s 'http://localhost:8080/ogc/features/collections' | jq
```

Items, basic page:

```sh
curl -s 'http://localhost:8080/ogc/features/collections/poi/items?limit=5' \
  | jq
```

Items, bbox + CRS:

```sh
curl -s 'http://localhost:8080/ogc/features/collections/poi/items?\
bbox=10,55,11,56&bbox-crs=EPSG:4326&limit=5' \
  | jq
```

Items, CQL2-text spatial + attribute filter:

```sh
curl -sG 'http://localhost:8080/ogc/features/collections/roads/items' \
  --data-urlencode 'filter=S_INTERSECTS(geom,BBOX(10,55,11,56)) AND class="motorway"' \
  --data-urlencode 'filter-lang=cql2-text' \
  --data-urlencode 'limit=20' \
  | jq
```

Items, sort + property projection:

```sh
curl -sG 'http://localhost:8080/ogc/features/collections/poi/items' \
  --data-urlencode 'sortby=-name' \
  --data-urlencode 'properties=name,class' \
  --data-urlencode 'limit=20' \
  | jq
```

Single feature:

```sh
curl -s 'http://localhost:8080/ogc/features/collections/poi/items/123' | jq
```

Queryables (CQL2 Part 3):

```sh
curl -s 'http://localhost:8080/ogc/features/collections/poi/queryables' | jq
```

## OpenAPI

`GET /ogc/features/api` returns the OpenAPI 3.0 document for the surface,
generated at compile time from the handler annotations and DTO schemas
(`utoipa` derive in `mars-ogc-features` + handler-side `#[utoipa::path(...)]`
in `mars-http`). Content type:
`application/vnd.oai.openapi+json;version=3.0`.
