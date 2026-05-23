# WFS 2.0

MARS serves vector features over WFS 2.0 (the legacy XML/KVP OGC Web Feature
Service) and OGC API - Features (the modern JSON/REST sibling). Both surfaces
share the same `FeatureSource` adapter against live PostgreSQL; only the wire
shape differs. This document covers the WFS surface. See `ogc-features.md` for
the OGC API - Features peer.

WFS and OGC API - Features coexist indefinitely. Operators can expose either
or both.

## Operations implemented

- `GetCapabilities`
- `DescribeFeatureType`
- `GetFeature`
- `GetPropertyValue`
- `ListStoredQueries`
- `DescribeStoredQueries` (single stored query: `urn:ogc:def:query:OGC-WFS::GetFeatureById`)

`Transaction` (WFS-T) is explicitly out of scope.

## Enabling

Add an `interfaces.wfs` block to the service config. Fields and defaults match
the schema in `mars-config` (`crates/support/mars-config/src/model/interfaces.rs`,
`WfsConfig`).

```yaml
interfaces:
  wfs:
    enabled: true
    # protocol versions advertised. only 2.0.0 is implemented today.
    versions:
      - "2.0.0"
    # MIME formats offered. clients select via `outputFormat=`.
    formats:
      - application/geo+json
      - application/gml+xml;version=3.2
    # format used when a request omits `outputFormat=`. must also appear in
    # `formats`.
    default_format: application/geo+json
    # hard upper bound on features returned in one response. requests asking
    # for more are clamped at the protocol edge.
    max_features: 10000
    # default count when a request omits `count=`.
    count_default: 1000
    # additional declared CRS surfaced in capabilities beyond the binding's
    # native CRS. empty = native-only.
    declared_crs:
      - "http://www.opengis.net/def/crs/EPSG/0/4326"
      - "http://www.opengis.net/def/crs/EPSG/0/3857"
```

The block is optional. Omit it (or set `enabled: false`) and `/wfs` returns
`503 Service unavailable`.

Because feature delivery requires live PostgreSQL access, the runtime (or
all-in-one) needs the source DSNs that the compiler is already configured
with. The operator (`bin/mars-operator`) auto-injects them into the runtime
Deployment when `wfs.enabled` or `ogc_features.enabled` is set, so operators do
not have to duplicate connection details.

## Endpoint

All WFS operations are served under a single KVP endpoint:

| Method | Path | Notes |
|---|---|---|
| GET | `/wfs?...` | Standard OWS KVP entry point. `service=WFS` required. |
| POST | `/wfs` | Not implemented. Use GET + KVP. |

The `service=WFS` query parameter is mandatory on every request. `version=`
defaults to `2.0.0` when omitted.

## Output formats

| `outputFormat=` value | MIME | Notes |
|---|---|---|
| `application/geo+json` | `application/geo+json` | Default. RFC 7946 GeoJSON FeatureCollection. |
| `application/gml+xml;version=3.2` | `application/gml+xml;version=3.2` | GML 3.2 FeatureCollection (OGC 07-036). |

`outputFormat=` is matched case-insensitively against the configured `formats`
list. Anything outside that list returns an `InvalidParameterValue` exception.

GeoJSON output is byte-identical to the OGC API - Features `/items` response
for the same effective query; pinned by a parity test in `mars-http`.

## Filter languages

MARS accepts two filter languages on `GetFeature` and `GetPropertyValue`:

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

Example: `S_INTERSECTS(geom,BBOX(10,55,11,56)) AND class="motorway"`.

### Fes XML (basic subset)

`filter-lang=filter` (the WFS default) plus an OGC Filter Encoding 2.0 XML
document in the `filter=` parameter. MARS supports a basic subset:

- Comparison operators: `PropertyIsEqualTo`, `PropertyIsNotEqualTo`,
  `PropertyIsLessThan`, `PropertyIsLessThanOrEqualTo`, `PropertyIsGreaterThan`,
  `PropertyIsGreaterThanOrEqualTo`, `PropertyIsLike`, `PropertyIsBetween`,
  `PropertyIsNull`.
- Logical operators: `And`, `Or`, `Not`.
- Spatial operators: `BBOX`, `Intersects`.

Anything outside this subset returns an `OperationNotSupported` exception.
CQL2-text is the recommended path; Fes XML is retained for legacy clients.

## Per-layer gating

Six `ServiceOp` values gate access at the layer level:

- `ServiceOp::WfsGetCapabilities`
- `ServiceOp::WfsDescribeFeatureType`
- `ServiceOp::WfsGetFeature`
- `ServiceOp::WfsGetPropertyValue`
- `ServiceOp::WfsListStoredQueries`
- `ServiceOp::WfsDescribeStoredQueries`

The gating contract follows the OGC API - Tiles convention: collection-listing
operations (`WfsGetCapabilities`, `WfsDescribeFeatureType`) are
**existence-hiding**. A layer with the policy denied disappears from
`GetCapabilities` and `DescribeFeatureType` returns `InvalidParameterValue`
("typeName not found") rather than `OperationNotSupported`. Unknown types
return the same error. This keeps the API from confirming the existence of a
layer the caller is not entitled to see.

`WfsGetFeature`, `WfsGetPropertyValue`, `WfsListStoredQueries`, and
`WfsDescribeStoredQueries` are conventional: a denied request on a visible
type returns an `OperationNotSupported` exception with HTTP 403.

Configure per-layer in the service definition:

```yaml
layers:
  - id: parcels
    service_ops:
      wfs_get_feature: true
      wfs_describe_feature_type: true
  - id: internal_overlay
    service_ops:
      # hide entirely from GetCapabilities and DescribeFeatureType
      wfs_get_capabilities: false
      wfs_describe_feature_type: false
```

Raster-only layers (no vector binding) are auto-gated out of WFS advertisement
at config distillation time and never reach the request path.

## Examples

`GetCapabilities`:

```sh
curl -s 'http://localhost:8080/wfs?service=WFS&request=GetCapabilities' \
  | xmllint --format -
```

`GetFeature` by bbox in EPSG:4326:

```sh
curl -s 'http://localhost:8080/wfs?service=WFS&version=2.0.0&request=GetFeature\
&typeNames=poi&bbox=10,55,11,56,EPSG:4326&count=5\
&outputFormat=application/geo+json' \
  | jq
```

`GetFeature` with CQL2-text filter:

```sh
curl -sG 'http://localhost:8080/wfs' \
  --data-urlencode 'service=WFS' \
  --data-urlencode 'version=2.0.0' \
  --data-urlencode 'request=GetFeature' \
  --data-urlencode 'typeNames=roads' \
  --data-urlencode 'filter-lang=cql2-text' \
  --data-urlencode 'filter=S_INTERSECTS(geom,BBOX(10,55,11,56)) AND class="motorway"' \
  --data-urlencode 'count=10' \
  --data-urlencode 'outputFormat=application/geo+json' \
  | jq
```

`GetFeature` with `sortBy` (descending on `name`):

```sh
curl -sG 'http://localhost:8080/wfs' \
  --data-urlencode 'service=WFS' \
  --data-urlencode 'version=2.0.0' \
  --data-urlencode 'request=GetFeature' \
  --data-urlencode 'typeNames=poi' \
  --data-urlencode 'sortBy=name D' \
  --data-urlencode 'count=20' \
  | jq
```

`GetFeature` returning GML 3.2:

```sh
curl -s 'http://localhost:8080/wfs?service=WFS&version=2.0.0&request=GetFeature\
&typeNames=poi&count=5&outputFormat=application/gml+xml;version=3.2'
```

`GetFeature` by ID (stored query):

```sh
curl -s 'http://localhost:8080/wfs?service=WFS&version=2.0.0&request=GetFeature\
&storedQuery_Id=urn:ogc:def:query:OGC-WFS::GetFeatureById&id=poi.123' \
  | jq
```

## Errors

WFS error responses use the OWS `ExceptionReport` XML envelope. The shape is
defined in `crates/interfaces/mars-http/src/errors_wfs.rs`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<ExceptionReport
    xmlns="http://www.opengis.net/ows/1.1"
    version="2.0.0"
    xml:lang="en">
  <Exception exceptionCode="InvalidParameterValue" locator="typeNames">
    <ExceptionText>typeName not found: foo</ExceptionText>
  </Exception>
</ExceptionReport>
```

Status mapping:

| Condition | HTTP | `exceptionCode` |
|---|---|---|
| Missing required parameter | 400 | `MissingParameterValue` |
| Invalid parameter value | 400 | `InvalidParameterValue` |
| Unknown / hidden type name | 400 | `InvalidParameterValue` |
| Unsupported version | 400 | `InvalidParameterValue` |
| Unsupported operation or filter feature | 501 | `OperationNotSupported` |
| Operation denied on a visible type | 403 | `OperationNotSupported` |
| Output format outside `formats` | 400 | `InvalidParameterValue` |
| Runtime not ready | 503 | `NoApplicableCode` |

Runtime-side failures (DB pool exhaustion, statement timeout, etc.) share the
classification table with the OGC API - Features responder via
`classify_features_error` so a given runtime condition maps to the same HTTP
status on both surfaces.

## Known limitations

- No WFS-T (`Transaction`). Read-only by design.
- Fes XML supports only the basic subset listed above. Full Filter Encoding
  2.0 is not planned; CQL2-text is the forward path.
- Single stored query: `urn:ogc:def:query:OGC-WFS::GetFeatureById`. Additional
  stored queries are not yet implemented.
- `POST` requests with XML payloads are not implemented. WFS clients must use
  GET + KVP.
- CRS reprojection on output is supported for the CRSes listed in
  `declared_crs`; reprojection cost is per-feature and proportional to vertex
  count.
- Pagination uses `startIndex` / `count` (OFFSET semantics). For result sets
  beyond ~100k features a cursor-based mode is a planned follow-up.
