#!/usr/bin/env python3
"""
Perf CI gate: compare two mars-bench summary.json files and exit non-zero
on regression beyond the threshold.

Aggregate render_total_p95 is the primary signal. The per-stage / per-case
breakdown is shown for context but does not block by default - keeping the
gate scoped to one metric avoids whack-a-mole noise on shared CI runners.

Usage:
    scripts/compare-bench-summary.py BASELINE.json CURRENT.json [--threshold 0.10]

Exit codes:
    0 - no regression beyond threshold
    1 - regression detected
    2 - missing files / unparseable input / missing metric
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def load_summary(path: Path) -> dict:
    if not path.is_file():
        print(f"compare-bench-summary: {path} does not exist", file=sys.stderr)
        sys.exit(2)
    try:
        return json.loads(path.read_text())
    except json.JSONDecodeError as exc:
        print(f"compare-bench-summary: {path}: {exc}", file=sys.stderr)
        sys.exit(2)


def render_total_p95(summary: dict) -> float:
    try:
        return float(summary["stages"]["render_total"]["aggregate"]["p95_ms"])
    except (KeyError, TypeError) as exc:
        print(
            f"compare-bench-summary: missing stages.render_total.aggregate.p95_ms: {exc}",
            file=sys.stderr,
        )
        sys.exit(2)


def fmt(v: float) -> str:
    return f"{v:.3f}ms"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("baseline", type=Path, help="baseline summary.json from main")
    ap.add_argument("current", type=Path, help="current summary.json from PR / build under test")
    ap.add_argument(
        "--threshold",
        type=float,
        default=0.10,
        help="max allowed regression as a fraction (default: 0.10 = 10%%)",
    )
    args = ap.parse_args()

    baseline = load_summary(args.baseline)
    current = load_summary(args.current)
    b_p95 = render_total_p95(baseline)
    c_p95 = render_total_p95(current)

    if b_p95 <= 0.0:
        print(
            f"compare-bench-summary: baseline render_total_p95={b_p95} <= 0; treating as no-op pass",
            file=sys.stderr,
        )
        return 0

    delta = c_p95 - b_p95
    rel = delta / b_p95
    sign = "+" if delta >= 0 else ""

    print(
        f"render_total p95: baseline={fmt(b_p95)} current={fmt(c_p95)} "
        f"delta={sign}{fmt(delta)} ({sign}{rel * 100:.2f}%)",
        file=sys.stderr,
    )

    # secondary context: paint + encode movements (informational only).
    for stage in ("paint", "encode"):
        b_v = (
            baseline.get("stages", {})
            .get(stage, {})
            .get("aggregate", {})
            .get("p95_ms")
        )
        c_v = (
            current.get("stages", {})
            .get(stage, {})
            .get("aggregate", {})
            .get("p95_ms")
        )
        if isinstance(b_v, (int, float)) and isinstance(c_v, (int, float)) and b_v > 0:
            d = c_v - b_v
            r = d / b_v
            s = "+" if d >= 0 else ""
            print(
                f"  {stage:>12} p95: baseline={fmt(b_v)} current={fmt(c_v)} "
                f"delta={s}{fmt(d)} ({s}{r * 100:.2f}%)",
                file=sys.stderr,
            )

    if rel > args.threshold:
        print(
            f"compare-bench-summary: REGRESSION {rel * 100:.2f}% exceeds threshold "
            f"{args.threshold * 100:.2f}%",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
