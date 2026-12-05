#!/usr/bin/env python3
"""Clean-Room Pure-Stdlib HTTP Benchmark Engine for GeoServer-RS (`PERF-02`, `PERF-04`, `PERF-05`).

License: Apache-2.0 OR MIT (Clean-Room Decision D-11).
Zero third-party dependencies — operates 100% offline in air-gapped environments.

Subcommands:
  batch-layers : Benchmark 10,000-layer batch REST publication latency (`PERF-05` / B6)
  singleflight : Synchronized N-thread thundering-herd burst measuring Singleflight coalescing ratio
  tile-load    : Multi-threaded warm tile throughput (QPS, P50/P95/P99, L1 hit rate) fallback
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import math
import os
import re
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any


def _opener() -> urllib.request.OpenerDirector:
    return urllib.request.build_opener(urllib.request.ProxyHandler({}))


def _http_req(
    opener: urllib.request.OpenerDirector,
    method: str,
    url: str,
    *,
    json_body: Any | None = None,
    token: str | None = None,
    timeout: float = 60.0,
) -> tuple[int, dict[str, str], bytes]:
    headers: dict[str, str] = {"Accept": "application/json, */*"}
    if token:
        headers["Authorization"] = token if token.startswith("Bearer ") else f"Bearer {token}"
    data: bytes | None = None
    if json_body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(json_body).encode("utf-8")
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with opener.open(req, timeout=timeout) as resp:
            return resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()
    except urllib.error.HTTPError as exc:
        return exc.code, {k.lower(): v for k, v in exc.headers.items()}, exc.read()


def _percentile(sorted_vals: list[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(math.ceil((pct / 100.0) * len(sorted_vals))) - 1))
    return round(sorted_vals[idx], 3)


def _login(opener: urllib.request.OpenerDirector, base_url: str, username: str, password: str) -> str:
    st, _h, body = _http_req(
        opener,
        "POST",
        f"{base_url}/api/v1/auth/login",
        json_body={"username": username, "password": password},
    )
    if st not in (200, 201):
        raise RuntimeError(f"Login failed (HTTP {st}): {body[:200]!r}")
    doc = json.loads(body.decode("utf-8"))
    tok = doc.get("access_token") or doc.get("token")
    if not tok:
        raise RuntimeError(f"Missing access_token in login response: {doc}")
    return str(tok)


def _extract_tile_renders(metrics_text: str) -> float:
    total = 0.0
    for line in metrics_text.splitlines():
        if not line or line.startswith("#"):
            continue
        if re.search(r"tile.*(?:render|miss).*_total\b", line, re.IGNORECASE):
            parts = line.split()
            try:
                total += float(parts[-1])
            except ValueError:
                pass
    return total


# ---------------------------------------------------------------------------
# Subcommand 1: 10,000-Layer Batch Catalog Insert Benchmark (`PERF-05`)
# ---------------------------------------------------------------------------

def cmd_batch_layers(args: argparse.Namespace) -> dict[str, Any]:
    opener = _opener()
    base_url = args.base_url.rstrip("/")
    token = args.token or _login(opener, base_url, args.username, args.password)

    ws_name = args.workspace
    st_ws, _h, body_ws = _http_req(
        opener,
        "POST",
        f"{base_url}/api/v1/workspaces",
        json_body={
            "name": ws_name,
            "namespace_uri": f"http://geoserver-rs.local/bench/{ws_name}",
            "is_default": False,
            "isolated": False,
        },
        token=token,
    )
    if st_ws not in (200, 201):
        raise RuntimeError(f"Create workspace '{ws_name}' failed (HTTP {st_ws}): {body_ws[:200]!r}")
    ws_id = json.loads(body_ws.decode("utf-8"))["id"]

    st_st, _hs, body_st = _http_req(
        opener,
        "POST",
        f"{base_url}/api/v1/stores",
        json_body={
            "workspace_id": ws_id,
            "name": "bench_cities_store",
            "kind": "GEOJSON",
            "enabled": True,
            "connection_params": {"path": str(Path(args.sample_file).resolve())},
        },
        token=token,
    )
    if st_st not in (200, 201):
        raise RuntimeError(f"Create benchmark store failed (HTTP {st_st}): {body_st[:200]!r}")
    store_id = json.loads(body_st.decode("utf-8"))["id"]

    total_layers = int(args.count)
    batch_size = max(1, int(args.batch_size))
    batch_latencies_ms: list[float] = []
    published = 0
    used_mode = "batch_publish"

    t_start = time.perf_counter()
    for offset in range(0, total_layers, batch_size):
        end = min(total_layers, offset + batch_size)
        layers_payload = [
            {
                "workspace_id": ws_id,
                "store_id": store_id,
                "native_name": "cities",
                "name": f"bench_layer_{i:05d}",
                "title": f"Benchmark Layer {i:05d}",
                "declared_srs": "EPSG:4326",
                "projection_policy": "FORCE_DECLARED",
                "enabled": True,
                "advertised": True,
                "queryable": True,
                "tile_cache_enabled": False,
            }
            for i in range(offset, end)
        ]

        tb0 = time.perf_counter()
        st_b, _hb, body_b = _http_req(
            opener,
            "POST",
            f"{base_url}/api/v1/stores/{urllib.parse.quote(str(store_id))}/batch-publish",
            json_body={"layers": layers_payload},
            token=token,
            timeout=120.0,
        )
        if st_b in (200, 201):
            batch_latencies_ms.append((time.perf_counter() - tb0) * 1000.0)
            published += len(layers_payload)
        elif st_b in (404, 405) and offset == 0:
            # Fallback to concurrent single-layer POST /api/v1/layers
            used_mode = "concurrent_single_publish"
            workers = max(4, min(16, int(args.concurrency)))

            def _pub_one(item: dict[str, Any]) -> bool:
                op = _opener()
                st_1, _h1, _b1 = _http_req(op, "POST", f"{base_url}/api/v1/layers", json_body=item, token=token)
                return st_1 in (200, 201)

            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                for chunk_start in range(0, total_layers, batch_size):
                    chunk_end = min(total_layers, chunk_start + batch_size)
                    chunk = [
                        {
                            "workspace_id": ws_id,
                            "store_id": store_id,
                            "native_name": "cities",
                            "name": f"bench_layer_{i:05d}",
                            "title": f"Benchmark Layer {i:05d}",
                            "declared_srs": "EPSG:4326",
                            "projection_policy": "FORCE_DECLARED",
                            "enabled": True,
                        }
                        for i in range(chunk_start, chunk_end)
                    ]
                    tc0 = time.perf_counter()
                    ok_cnt = sum(1 for ok in pool.map(_pub_one, chunk) if ok)
                    batch_latencies_ms.append((time.perf_counter() - tc0) * 1000.0)
                    published += ok_cnt
            break
        else:
            raise RuntimeError(f"Batch publish failed at offset={offset} (HTTP {st_b}): {body_b[:250]!r}")

    total_secs = max(1e-6, time.perf_counter() - t_start)
    sorted_b = sorted(batch_latencies_ms)
    return {
        "benchmark": "batch_layer_insert",
        "mode": used_mode,
        "requested_layers": total_layers,
        "published_layers": published,
        "batch_size": batch_size,
        "total_elapsed_ms": round(total_secs * 1000.0, 2),
        "total_elapsed_secs": round(total_secs, 3),
        "layers_per_sec": round(published / total_secs, 2),
        "batch_p50_ms": _percentile(sorted_b, 50),
        "batch_p95_ms": _percentile(sorted_b, 95),
        "batch_p99_ms": _percentile(sorted_b, 99),
    }


# ---------------------------------------------------------------------------
# Subcommand 2: Synchronized Singleflight Coalescing Stampede Test (`TILE-08`)
# ---------------------------------------------------------------------------

def cmd_singleflight(args: argparse.Namespace) -> dict[str, Any]:
    opener = _opener()
    base_url = args.base_url.rstrip("/")
    concurrency = int(args.concurrency)
    layer = urllib.parse.quote(args.layer, safe=":")
    z, x, y = int(args.z), int(args.x), int(args.y)
    tile_url = f"{base_url}/geoserver/tiles/{layer}/{z}/{x}/{y}.{args.ext}"

    st_m0, _hm0, m0 = _http_req(opener, "GET", f"{base_url}/metrics")
    renders_before = _extract_tile_renders(m0.decode("utf-8", errors="ignore")) if st_m0 == 200 else None

    barrier = threading.Barrier(concurrency)
    results: list[dict[str, Any]] = []
    lock = threading.Lock()

    def _worker() -> None:
        op = _opener()
        barrier.wait()
        t0 = time.perf_counter()
        st, hdrs, body = _http_req(op, "GET", tile_url, timeout=30.0)
        elapsed_ms = (time.perf_counter() - t0) * 1000.0
        cache_hdr = (
            hdrs.get("x-cache")
            or hdrs.get("x-gs-cache")
            or hdrs.get("x-tile-cache")
            or hdrs.get("x-cache-status")
            or ""
        ).upper()
        with lock:
            results.append({"status": st, "ms": elapsed_ms, "bytes": len(body), "cache": cache_hdr})

    threads = [threading.Thread(target=_worker) for _ in range(concurrency)]
    t_all = time.perf_counter()
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    wall_ms = (time.perf_counter() - t_all) * 1000.0

    st_m1, _hm1, m1 = _http_req(opener, "GET", f"{base_url}/metrics")
    renders_after = _extract_tile_renders(m1.decode("utf-8", errors="ignore")) if st_m1 == 200 else None

    ok_results = [r for r in results if r["status"] == 200]
    hdr_misses = sum(1 for r in ok_results if "MISS" in r["cache"] or "RENDER" in r["cache"])
    metric_delta = (
        max(0.0, renders_after - renders_before)
        if renders_before is not None and renders_after is not None
        else None
    )
    effective_renders = (
        int(round(metric_delta))
        if metric_delta is not None and metric_delta > 0
        else max(1, hdr_misses)
    )
    coalescing_ratio = round(len(ok_results) / max(1, effective_renders), 2)
    lats = sorted(r["ms"] for r in ok_results)

    return {
        "benchmark": "singleflight_stampede",
        "tile_url": tile_url,
        "concurrent_requests": concurrency,
        "ok_responses": len(ok_results),
        "header_render_misses": hdr_misses,
        "metrics_render_delta": metric_delta,
        "effective_backend_renders": effective_renders,
        "coalescing_ratio": coalescing_ratio,
        "wall_ms": round(wall_ms, 2),
        "p50_ms": _percentile(lats, 50),
        "p95_ms": _percentile(lats, 95),
        "p99_ms": _percentile(lats, 99),
    }


# ---------------------------------------------------------------------------
# Subcommand 3: Warm Tile QPS & P99 Load Runner (Offline Fallback for k6/oha)
# ---------------------------------------------------------------------------

def cmd_tile_load(args: argparse.Namespace) -> dict[str, Any]:
    base_url = args.base_url.rstrip("/")
    layer = urllib.parse.quote(args.layer, safe=":")
    coords = [(4, 13, 6), (4, 12, 6), (5, 26, 12), (5, 26, 13)]
    urls = [f"{base_url}/geoserver/tiles/{layer}/{z}/{x}/{y}.{args.ext}" for z, x, y in coords]

    # Warm up L1 cache first
    op0 = _opener()
    for u in urls:
        _http_req(op0, "GET", u)

    stop_at = time.monotonic() + float(args.duration)
    latencies: list[float] = []
    hits = 0
    errors = 0
    total = 0
    lock = threading.Lock()

    def _loop(worker_idx: int) -> None:
        nonlocal hits, errors, total
        op = _opener()
        local_lats: list[float] = []
        local_hits = 0
        local_errs = 0
        local_total = 0
        i = worker_idx
        while time.monotonic() < stop_at:
            u = urls[i % len(urls)]
            i += 1
            t0 = time.perf_counter()
            try:
                st, hdrs, _body = _http_req(op, "GET", u, timeout=15.0)
                dt = (time.perf_counter() - t0) * 1000.0
                local_total += 1
                if st == 200:
                    local_lats.append(dt)
                    ch = (
                        hdrs.get("x-cache")
                        or hdrs.get("x-gs-cache")
                        or hdrs.get("x-tile-cache")
                        or ""
                    ).upper()
                    if "HIT" in ch or "L1" in ch:
                        local_hits += 1
                else:
                    local_errs += 1
            except Exception:  # noqa: BLE001
                local_total += 1
                local_errs += 1
        with lock:
            latencies.extend(local_lats)
            hits += local_hits
            errors += local_errs
            total += local_total

    t_start = time.perf_counter()
    threads = [threading.Thread(target=_loop, args=(idx,)) for idx in range(int(args.concurrency))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    elapsed = max(1e-6, time.perf_counter() - t_start)
    latencies.sort()

    return {
        "benchmark": "tile_load_python_fallback",
        "layer": args.layer,
        "format": args.ext,
        "concurrency": int(args.concurrency),
        "duration_secs": round(elapsed, 2),
        "total_requests": total,
        "errors": errors,
        "tile_qps": round((total - errors) / elapsed, 2),
        "l1_hit_rate": round(hits / max(1, total - errors), 4),
        "p50_ms": _percentile(latencies, 50),
        "p95_ms": _percentile(latencies, 95),
        "p99_ms": _percentile(latencies, 99),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clean-room HTTP benchmark engine for GeoServer-RS.")
    sub = parser.add_subparsers(dest="command", required=True)

    p_batch = sub.add_parser("batch-layers", help="Measure N-layer batch REST insert latency (PERF-05).")
    p_batch.add_argument("--base-url", required=True)
    p_batch.add_argument("--sample-file", required=True)
    p_batch.add_argument("--workspace", default="bench10k")
    p_batch.add_argument("--count", type=int, default=10000)
    p_batch.add_argument("--batch-size", type=int, default=500)
    p_batch.add_argument("--concurrency", type=int, default=8)
    p_batch.add_argument("--username", default="admin")
    p_batch.add_argument("--password", default="BenchAdmin!2026")
    p_batch.add_argument("--token", default="")
    p_batch.add_argument("--out", default="")

    p_sf = sub.add_parser("singleflight", help="Measure Singleflight thundering-herd coalescing ratio.")
    p_sf.add_argument("--base-url", required=True)
    p_sf.add_argument("--layer", default="e2e:provinces")
    p_sf.add_argument("--z", type=int, default=7)
    p_sf.add_argument("--x", type=int, default=104)
    p_sf.add_argument("--y", type=int, default=50)
    p_sf.add_argument("--ext", default="png")
    p_sf.add_argument("--concurrency", type=int, default=50)
    p_sf.add_argument("--out", default="")

    p_tl = sub.add_parser("tile-load", help="Sustained warm tile QPS & P99 benchmark (offline fallback).")
    p_tl.add_argument("--base-url", required=True)
    p_tl.add_argument("--layer", default="e2e:provinces")
    p_tl.add_argument("--ext", default="png")
    p_tl.add_argument("--concurrency", type=int, default=16)
    p_tl.add_argument("--duration", type=float, default=15.0)
    p_tl.add_argument("--out", default="")

    args = parser.parse_args(argv)
    if args.command == "batch-layers":
        res = cmd_batch_layers(args)
    elif args.command == "singleflight":
        res = cmd_singleflight(args)
    else:
        res = cmd_tile_load(args)

    rendered = json.dumps(res, indent=2)
    print(rendered)
    if args.out:
        out_path = Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(rendered + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
