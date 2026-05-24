# mars-operator

A Kubernetes operator that reconciles `MarsService` custom resources into a
ConfigMap, a compiler Deployment, a runtime StatefulSet, their PVCs, and the
runtime Services (a client-facing ClusterIP plus a headless governing Service
for per-pod identity). One CR = one logical MARS service in a namespace.

The runtime is a StatefulSet (not a Deployment) so each pod's local SSD
cache rides on a `volumeClaimTemplate`. The PVC survives pod restart, so a
rolling update reuses the warm cache instead of paying a cold artifact-store
fetch. The retention policy is `Retain` on both scale-down and delete; PVCs
are not GC'd by the StatefulSet itself, only by namespace cascade when the
MarsService is removed.

The operator supports two install scopes via `operator.scope`:

- `cluster` (default): one operator install watches every namespace and binds
  a ClusterRole + ClusterRoleBinding. The cluster-scoped `MarsServiceCluster`
  catalog controller runs alongside the MarsService controller.
- `namespace`: one operator install per tenant namespace. The operator binds
  a Role + RoleBinding scoped to the Helm release namespace; the
  `MarsServiceCluster` controller is disabled (a Role cannot grant
  cluster-scoped reads), so catalogs must be pre-staged by an admin or by a
  sibling cluster-scoped operator. Install the chart once per tenant
  namespace.

## What this chart installs

- The `mars-operator` Deployment (single binary, leader-elected, runs as
  non-root user `65532`).
- A ClusterRole/Binding granting the operator the watches and writes it needs
  on `MarsService`, child Deployments/StatefulSets/Services/ConfigMaps/PVCs/
  Secrets, leader-election Leases, and Events.
- The `MarsService` CRD (apiVersion `mars.forn.dk/v1alpha1`).
- A `ClusterIP` Service exposing `/metrics` on port `9090`.

The CRD is annotated `helm.sh/resource-policy: keep`. `helm uninstall` leaves
it (and any `MarsService` objects) intact. Delete it explicitly with
`kubectl delete crd marsservices.mars.forn.dk` if needed.

## Install

```sh
helm install mars-operator charts/mars-operator \
  --namespace mars-system --create-namespace
```

For GitOps-managed CRDs (Argo, Flux) pass `--skip-crds` and apply
`charts/mars-operator/templates/crd.yaml` separately:

```sh
kubectl apply -f charts/mars-operator/templates/crd.yaml
helm install mars-operator charts/mars-operator \
  --namespace mars-system --skip-crds
```

## Apply a MarsService

The compiler watches PostGIS and publishes versioned artifacts to an object
store; runtime replicas read those artifacts. Two store backends are
supported: `s3` (production) and `fs` (single-node, dev).

```sh
kubectl -n maps create secret generic mars-postgis \
  --from-literal=PG_DSN='postgres://user:pass@postgis:5432/maps'

kubectl apply -f charts/mars-operator/examples/marsservice-s3.yaml
kubectl -n maps get marsservices
```

See `examples/marsservice-s3.yaml` (object-store-backed),
`examples/marsservice-fs.yaml` (single-replica, PVC-backed), or
`examples/marsservice-cnpg.yaml` (operator-driven postgres bootstrap
consuming a K8s-native Postgres operator's Secret directly - zero
user-managed Secrets in the common case).

## Overriding `interfaces` from the CR

Both `MarsServiceCluster.spec.defaults.interfaces` and
`MarsService.spec.interfaces` accept an opaque [`mars_config::Interfaces`]
payload (the same shape consumed by the standalone `mars` binary). When
either is set, the operator overlays it onto the resolved render definition
before composing the runnable `Config`.

Merge semantic is whole-value overwrite:

1. `MarsService.spec.interfaces` wins entirely when present.
2. Otherwise `MarsServiceCluster.spec.defaults.interfaces` is used entirely.
3. Otherwise the `interfaces:` block inside the render definition flows
   through untouched.

This lets operators flip per-service toggles (`wfs.enabled`,
`ogc_features.enabled`, additional CRS, payload caps, ...) without editing
the render definition itself. Flipping `wfs.enabled` or
`ogc_features.enabled` to `true` also promotes the runtime to live-DB mode,
so the operator projects the DSN env vars that today only the compiler sees.

```yaml
apiVersion: mars.forn.dk/v1alpha1
kind: MarsService
metadata: { name: dagi }
spec:
  clusterRef: { name: prod-eu }
  sources: [pgsrc]
  definition: { configMapRef: { name: dagi-definition } }
  interfaces:
    wms:  { enabled: true }
    wmts: { enabled: true, versions: ["1.0.0"] }
    wfs:  { enabled: true, max_features: 5000 }
```

Per-protocol semantics and tuning knobs:

- [`docs/wfs.md`](../../docs/wfs.md) - WFS 2.0
- [`docs/ogc-features.md`](../../docs/ogc-features.md) - OGC API - Features
- [`docs/ogc-tiles.md`](../../docs/ogc-tiles.md) - OGC API - Tiles
- [`docs/ogc-maps.md`](../../docs/ogc-maps.md) - OGC API - Maps
- [`docs/ogc-styles.md`](../../docs/ogc-styles.md) - OGC API - Styles

## Upgrading

`helm upgrade` reapplies operator manifests *and* the CRD (we ship the CRD
under `templates/`, not `crds/`, exactly so this works). The
`resource-policy: keep` annotation means downgrade-via-uninstall does not
delete the CRD.

The CRD is regenerated from `bin/mars-operator/src/crd.rs` via
`scripts/generate-crd.sh`; CI fails on drift.

## Security: deploy behind an authenticating TLS ingress

MARS does **not** implement authentication and the HTTP listener binds
plaintext. Deploy behind an ingress (Traefik / Nginx / Envoy / Istio /
HAProxy / API gateway) that terminates TLS and enforces request
authentication (oauth2-proxy, native OIDC, mTLS, ...). Per-layer
`ows.request_gating` is access control over which operations a layer
exposes; it is not authentication.

Full guidance: [`docs/security.md`](../../docs/security.md).

## Constraints worth knowing

- A `MarsServiceCluster` whose `artifactStore.store.type: fs` paired with a
  `MarsService.spec.runtime.replicas > 1` requires the artifact-store PVC to
  be ReadWriteMany. The operator currently provisions a ReadWriteOnce PVC and
  surfaces a `Degraded=True` condition until single-replica or s3 is used.
- PVCs are create-only in v1. The operator will not patch existing PVCs;
  changing `spec.compiler.storage.cacheSize` post-creation is a no-op.
- Compiler `replicas` is fixed at 1 in v1. Multi-compiler HA requires lease
  coordination across compiler pods (v2 work).
- Secret-rotation does not auto-trigger a rollout in v1. The ConfigMap
  checksum annotation only hashes the rendered config; if you rotate a Secret
  the referenced env var pulls from, bounce the Deployment manually until v2
  extends the annotation.

## Useful values

| Key | Default | Purpose |
|---|---|---|
| `image.repository` | `ghcr.io/bhark/mars-operator` | Operator image |
| `image.tag` | `""` (Chart.appVersion) | Operator image tag |
| `replicaCount` | `1` | Operator replicas; leader election auto-enabled when `> 1` |
| `metrics.port` | `9090` | `/metrics` port |
| `metrics.serviceMonitor.enabled` | `false` | Emit a `ServiceMonitor` sibling targeting the `*-metrics` Service. Requires prometheus-operator CRDs. |
| `health.port` | `8081` | `/healthz`, `/readyz` port |
| `log.level` | `info` | RUST_LOG-style filter |
| `log.format` | `json` | `json` or `text` |

## See also

- `kubectl explain marsservice.spec` (CRD-driven docs after install).
- `bin/mars-operator/src/crd.rs` for the schema source of truth.
- `bin/mars-operator/src/reconcile.rs` for the reconcile contract.
- `docs/fonts.md` for mounting custom font files into the runtime via
  `spec.runtime.extraVolumes` / `extraVolumeMounts`.
- `docs/symbols.md` for the marker-shape vocabulary and stock preset pack.
