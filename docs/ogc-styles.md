# OGC API - Styles

MARS exposes the named styles declared under `Config.styles` as a discoverable
OGC API - Styles 1.0 metadata surface. This is a metadata-only protocol: the
endpoints describe styles, list them, and serve the style document, but do
not render images. Layer rendering happens via WMS / WMTS / OGC API - Tiles
as before; styles drive layer classes, not their own endpoints.

## Enabling

Add an `interfaces.ogc_styles` block to the service config. Fields and
defaults match the schema in `mars-config`
(`crates/support/mars-config/src/model/interfaces.rs`, `OgcStylesConfig`).

```yaml
interfaces:
  ogc_styles:
    enabled: true
    # allowlist of style ids surfaced to clients. empty = expose every style
    # declared in cfg.styles. unknown / unexposed ids return 404 (existence-
    # leak protection).
    exposed_styles:
      - road_red
      - road_blue
    # Cache-Control max-age on metadata responses. seconds. there is no tile
    # cache knob - this protocol has no tile path.
    metadata_cache_max_age_seconds: 300
```

The block is optional. Omit it (or set `enabled: false`) and every
`/ogc/styles/...` route returns `503 Service Unavailable` with an RFC 7807
`application/problem+json` body so clients see an explicit "endpoint not
configured" signal.

## Endpoints

All paths are JSON unless noted. The URL prefix `/ogc/` namespaces sibling
OGC API surfaces (Tiles, Maps).

| Method | Path | Returns |
|---|---|---|
| GET | `/ogc/styles` | 308 redirect to `/ogc/styles/` |
| GET | `/ogc/styles/` | Landing page with link relations |
| GET | `/ogc/styles/conformance` | Conformance declaration |
| GET | `/ogc/styles/api` | OpenAPI 3.0 document (`application/vnd.oai.openapi+json;version=3.0`) |
| GET | `/ogc/styles/styles` | Styles list (one entry per exposed style) |
| GET | `/ogc/styles/styles/{styleId}` | Style document (`application/vnd.mars.style+json`) |
| GET | `/ogc/styles/styles/{styleId}/metadata` | Synthesized style metadata |

The redundant `/ogc/styles/styles/...` path mirrors the OGC spec: the first
`styles` is the protocol root, the second is the collection of style
resources.

## Conformance classes

```
http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core
http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page
http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json
http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30
http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/core
http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/style
http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/style-info
```

The `manage-styles` conformance class is intentionally excluded: MARS does
not accept style uploads at runtime. Styles ship via config (CUE / YAML /
the mapfile / SLD importers).

## Style document encoding

`GET /ogc/styles/styles/{id}` serves the style document in the native MARS
encoding, content type `application/vnd.mars.style+json`. The body is the
JSON serialisation of the matching `StyleEntry` from `Config.styles`:

```json
{
  "type": "polygon",
  "fill": "#ff0000"
}
```

SLD 1.0 / SLD 1.1 / Mapbox GL JSON encodings are deferred. When they land
the edge will negotiate via the `Accept` header or the `?f=` query
parameter; today only the native encoding is shipped. An explicit `?f=sld`
returns `400 Invalid parameter`.

## Style metadata

`GET /ogc/styles/styles/{id}/metadata` returns a synthesized metadata
document. Fields:

| Field | Source |
|---|---|
| `id` | The style identifier |
| `title` | Same as `id` for MVP (operator-overridable later) |
| `description` | Short variant tag: `polygon style`, `line style`, `multi-pass style (N passes)`, etc. |
| `keywords` | Empty array for MVP |
| `layers[]` | Reverse-index over `cfg.layers[].classes[].style` for `ClassStyle::Ref { name == id }` |
| `links[]` | `self`, `stylesheet` (the style document), one `describedby` per layer using the style |

## Caching and ETags

Every metadata response carries:

- `ETag: "<blake3-truncated-to-16-hex>"` - strong validator computed over
  the rendered JSON body bytes. Deterministic across replicas; identical
  inputs produce identical bytes.
- `Cache-Control: public, max-age=<metadata_cache_max_age_seconds>`.

`If-None-Match` short-circuits to `304 Not Modified` with the same `ETag`
and `Cache-Control` headers and an empty body. `If-None-Match: *` matches
unconditionally per RFC 9110 §13.1.2.

## Errors

Errors are RFC 7807 `application/problem+json`:

| Status | Title | When |
|---|---|---|
| 400 | Invalid parameter | Malformed `?f=` value |
| 404 | Style not found | Unknown id, or id not in `exposed_styles` |
| 406 | Not acceptable | Negotiated encoding unsupported (today: anything other than the native MARS encoding) |
| 503 | Service unavailable | `interfaces.ogc_styles` absent or `enabled: false` |

Denied (configured-but-not-exposed) styles return 404 rather than 403 so
the endpoint does not leak existence of styles operators chose to hide.

## Examples

```sh
# landing
curl -s https://mars.example/ogc/styles/ | jq .

# list every exposed style
curl -s https://mars.example/ogc/styles/styles | jq '.styles[].id'

# style document, native encoding
curl -s -H 'accept: application/vnd.mars.style+json' \
  https://mars.example/ogc/styles/styles/road_red

# metadata + reverse-index of layers using the style
curl -s https://mars.example/ogc/styles/styles/road_red/metadata | jq '.layers'

# conformance declaration
curl -s https://mars.example/ogc/styles/conformance | jq '.conformsTo'
```
