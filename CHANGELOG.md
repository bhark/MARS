# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- OGC API - Tiles 1.0 (Map Tiles) endpoint mounted at `/ogc/tiles/`,
  coexisting with WMTS. JSON metadata, PNG/JPEG/WebP tiles, OpenAPI 3.0
  document at `/ogc/tiles/api`, RFC 7807 errors, and HTTP caching
  (`ETag` + `Cache-Control` + `If-None-Match`) on tiles and metadata.
  Configured via `interfaces.ogc_tiles`; gated per layer via
  `ServiceOp::OgcTilesGetTile` / `ServiceOp::OgcTilesGetCollection`. See
  [`docs/ogc-tiles.md`](docs/ogc-tiles.md).
