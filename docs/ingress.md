# Ingress integration

MARS synthesises the absolute URL it advertises in WMS and WMTS GetCapabilities responses per-request, so the same service definition works on `localhost:8080`, behind any ingress, behind a CDN. This document covers how MARS derives that URL and what each common ingress flavour needs to do for the result to be correct.

## How the public URL is resolved

In order of precedence:

1. **Explicit override.** `service.public_url_override` in MARS config, when set, is used verbatim - no parsing of forwarded headers, no inference. CDN / signed-URL deployments only.
2. **Forwarded headers from a trusted peer.** RFC 7239 `Forwarded` is preferred; `X-Forwarded-Proto` + `X-Forwarded-Host` + `X-Forwarded-Prefix` is the fallback. MARS only honours these when the immediate TCP peer is in the trusted set (defaults: loopback + RFC 1918 + link-local + ULA).
3. **Request URI inference.** Scheme from `uri.scheme()` (defaults to `http`), host from the `Host` header, empty prefix.

Verify what MARS currently sees with `GET /status`:

```
curl https://maps.example.org/mars/foo/status
{
  "public_url": { "scheme": "https", "host": "maps.example.org", "prefix": "/mars/foo", "base": "https://maps.example.org/mars/foo" },
  "source": "forwarded",
  "trusted_peer": true
}
```

`"source"` is one of `override`, `forwarded`, `host_header`. If you expected `forwarded` but see `host_header`, either the peer isn't trusted or the ingress isn't emitting the headers MARS expects - check the relevant recipe below.

## Trust policy

Default trusted CIDRs cover kubelet -> pod and ingress -> pod hops on a typical cluster network. DMZ / `hostNetwork: true` pods need to add the ingress controller's source range:

```yaml
service:
  forwarded_headers_trust:
    enabled: true
    additional_cidrs:
      - 10.42.0.0/16
```

Set `enabled: false` to ignore forwarded headers unconditionally; MARS will then derive the public URL from the request URI alone.

## Per-ingress recipes

The interesting variable across ingresses is the **path prefix**: when the ingress mounts MARS under `/mars/foo` and strips the prefix on the way through, MARS needs to know what to put back. RFC 7239 does not standardise a `prefix` field, so MARS reads `X-Forwarded-Prefix` for this regardless of which ingress is in front.

### Traefik

`stripPrefix` middleware emits `X-Forwarded-Prefix` automatically. Single middleware, no extra plumbing:

```yaml
apiVersion: traefik.io/v1alpha1
kind: Middleware
metadata:
  name: mars-strip
spec:
  stripPrefix:
    prefixes:
      - /mars/foo
```

Attach it to your IngressRoute / Ingress; nothing else to do.

### Nginx Ingress

`rewrite-target` rewrites the path but does not inject `X-Forwarded-Prefix`. Add it explicitly via `configuration-snippet`:

```yaml
metadata:
  annotations:
    nginx.ingress.kubernetes.io/rewrite-target: /$1
    nginx.ingress.kubernetes.io/configuration-snippet: |
      proxy_set_header X-Forwarded-Prefix /mars/foo;
spec:
  rules:
    - host: maps.example.org
      http:
        paths:
          - path: /mars/foo/(.*)
            pathType: ImplementationSpecific
            backend:
              service:
                name: mars
                port: { number: 8080 }
```

### Envoy / Istio / Gateway API

Envoy's `path_rewrite` strips the prefix on the request path. Inject `X-Forwarded-Prefix` via the `request_headers_to_add` block:

```yaml
route:
  prefix_rewrite: "/"
  request_headers_to_add:
    - header: { key: x-forwarded-prefix, value: /mars/foo }
```

The Gateway API equivalent uses `URLRewrite` for the path strip and `RequestHeaderModifier` for the prefix header.

### HAProxy

`http-request set-header X-Forwarded-Prefix /mars/foo` before the path rewrite. HAProxy does not inject the header on its own.

## Local development

When MARS is hit directly (no ingress), all three resolution sources yield the same URL: `http://<bind-addr>`. The `Host` header on the request carries the host the client typed; the scheme defaults to `http`. Capabilities round-trip correctly with zero configuration.

## CDN / signed-URL deployments

If the public-facing URL cannot be derived from headers - for example a CDN rewrites the hostname or signs every request - set `service.public_url_override` to the literal base URL clients reach the service on:

```yaml
service:
  public_url_override: https://cdn.example.org/mars/foo
```

The override is opaque: MARS appends `/wms`, `/wmts`, etc. to it. The trust policy is irrelevant on this path.
