# MARS reference Grafana dashboards

JSON dashboards exported in Grafana v9+ format. Each file is importable via
**Dashboards -> Import -> Upload JSON file** (or the `/api/dashboards/db`
HTTP API). Every panel references a Prometheus datasource by variable
(`$datasource`); pick the right one at import time.

## What's here

| File | Purpose |
|---|---|
| `mars-overview.json` | One-glance health panel: manifest age, compiler window lag, request p95/p99 by interface, in-flight pixels saturation, admission-wait p99, per-binding rebuild failures, per-format encode latency. |
| `mars-compiler.json` | Compiler internals: change events, dirty cells, rebuild duration, binding rebuild duration by kind, publish retries, rebalance outcomes. |
| `mars-runtime.json` | Runtime internals: render stage latency, paint-subsystem breakdown, local cache outcomes, origin store request latency, per-protocol error rates. |

The metric names referenced here are the public API in
`crates/support/mars-observability/src/metric_names.rs`; dashboards survive
refactors as long as those constants do.
