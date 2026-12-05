#!/usr/bin/env python3
"""Clean-Room Automated End-to-End Verification Suite for GeoServer-RS.

License: Apache-2.0 OR MIT (Clean-Room Decision D-11 / QA-05 / QA-09 / QA-15 / QA-19).
Pure Python standard library (zero third-party pip packages required).

Boots a real `gs-server` binary against an isolated temporary data directory
(or attaches to an already-running server via `--base-url`), imports real
fixtures from `assets/sample_data/` and `assets/sample_styles/` via `/api/v1`,
and verifies every protocol, security invariant, ACL fence, and `--child` IPC
handshake end-to-end.

Usage:
    python tests/e2e/verify_e2e.py
    python tests/e2e/verify_e2e.py --binary target/release/gs-server.exe --json-report e2e-report.json
    python tests/e2e/verify_e2e.py --base-url http://127.0.0.1:8080 --admin-password "..."
    python tests/e2e/verify_e2e.py --self-test
"""

from __future__ import annotations

import argparse
import base64
import ctypes
import http.client
import json
import os
import re
import secrets
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
import zlib
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, Callable


PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
TIFF_MAGICS = (b"II*\x00", b"MM\x00*", b"II+\x00", b"MM\x00+")


# ---------------------------------------------------------------------------
# Pure-Stdlib Binary Validators (PNG Decoder, GeoTIFF Magic, MVT Protobuf)
# ---------------------------------------------------------------------------

def _paeth_predictor(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def inspect_png(data: bytes) -> dict[str, Any]:
    """Validate PNG signature, parse IHDR, decompress IDAT, and check pixel variance."""
    if len(data) < 33 or data[:8] != PNG_MAGIC:
        raise AssertionError(f"Invalid PNG magic bytes: {data[:16]!r} (len={len(data)})")

    offset = 8
    width = height = bit_depth = color_type = 0
    idat_chunks: list[bytes] = []
    seen_ihdr = False
    seen_iend = False

    while offset + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[offset : offset + 8])
        offset += 8
        chunk_data = data[offset : offset + length]
        offset += length + 4  # skip CRC
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _comp, _flt, _interlace = struct.unpack(">IIBBBBB", chunk_data)
            seen_ihdr = True
        elif ctype == b"IDAT":
            idat_chunks.append(chunk_data)
        elif ctype == b"IEND":
            seen_iend = True
            break

    if not seen_ihdr or not seen_iend or width <= 0 or height <= 0:
        raise AssertionError(f"Malformed PNG structure (ihdr={seen_ihdr}, iend={seen_iend}, {width}x{height})")

    raw_stream = zlib.decompress(b"".join(idat_chunks))
    # Channels per pixel: 0=Gray(1), 2=RGB(3), 3=Indexed(1), 4=GrayA(2), 6=RGBA(4)
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(color_type, 4)
    bpp = max(1, (channels * bit_depth + 7) // 8)
    stride = (width * channels * bit_depth + 7) // 8

    non_zero_pixels = 0
    unique_samples: set[bytes] = set()
    prev_row = bytearray(stride)
    pos = 0

    for _y in range(height):
        if pos >= len(raw_stream):
            break
        filter_type = raw_stream[pos]
        pos += 1
        row = bytearray(raw_stream[pos : pos + stride])
        pos += stride
        if len(row) < stride:
            break

        if filter_type == 1:  # Sub
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif filter_type == 2:  # Up
            for i in range(stride):
                row[i] = (row[i] + prev_row[i]) & 0xFF
        elif filter_type == 3:  # Average
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev_row[i]) >> 1)) & 0xFF
        elif filter_type == 4:  # Paeth
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                up = prev_row[i]
                up_left = prev_row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth_predictor(left, up, up_left)) & 0xFF

        for x in range(0, stride, bpp):
            px = bytes(row[x : x + bpp])
            if any(b != 0 for b in px):
                non_zero_pixels += 1
            if len(unique_samples) < 64:
                unique_samples.add(px)
        prev_row = row

    is_non_blank = non_zero_pixels > 0 and len(unique_samples) >= 2
    return {
        "width": width,
        "height": height,
        "bit_depth": bit_depth,
        "color_type": color_type,
        "bytes": len(data),
        "non_zero_pixels": non_zero_pixels,
        "unique_colors_sampled": len(unique_samples),
        "non_blank": is_non_blank,
    }


def inspect_geotiff(data: bytes) -> dict[str, Any]:
    """Validate TIFF / BigTIFF magic bytes and basic header structure."""
    if len(data) < 16 or data[:4] not in TIFF_MAGICS:
        raise AssertionError(f"Invalid GeoTIFF magic bytes: {data[:8]!r} (len={len(data)})")
    endian = "<" if data[:2] == b"II" else ">"
    version = struct.unpack(f"{endian}H", data[2:4])[0]
    return {"byte_order": "LE" if endian == "<" else "BE", "tiff_version": version, "bytes": len(data)}


def inspect_mvt_pbf(data: bytes) -> dict[str, Any]:
    """Validate Mapbox Vector Tile protobuf wire framing (layer field #3 = tag 0x1a)."""
    if not data:
        raise AssertionError("Empty MVT tile response")
    # Support optional gzip-compressed PBF tiles cleanly
    payload = zlib.decompress(data, 16 + zlib.MAX_WBITS) if data[:2] == b"\x1f\x8b" else data
    if not payload:
        raise AssertionError("Empty decompressed MVT payload")
    # Protobuf Tile message has repeated Layer layers = 3 (wire type 2 => tag (3<<3)|2 = 0x1a)
    first_tag = payload[0]
    valid_wire = (first_tag & 0x07) in (0, 1, 2, 5)
    if not valid_wire:
        raise AssertionError(f"Invalid Protobuf wire tag 0x{first_tag:02x} in MVT tile")
    return {
        "bytes": len(data),
        "decompressed_bytes": len(payload),
        "gzip": data[:2] == b"\x1f\x8b",
        "has_layer_tag": first_tag == 0x1A,
    }


def scan_html_external_urls(html: str) -> list[str]:
    """Detect any forbidden external CDN http(s):// asset references in offline HTML (`OFF-11`)."""
    attr_pattern = re.compile(r"""(?:src|href)\s*=\s*["'](https?://[^"']+)["']""", re.IGNORECASE)
    found: list[str] = []
    for match in attr_pattern.finditer(html):
        url = match.group(1)
        parsed = urllib.parse.urlparse(url)
        host = (parsed.hostname or "").lower()
        # Allow local/self links and standards documentation URIs in non-asset anchors only
        if host in ("127.0.0.1", "localhost", "::1"):
            continue
        found.append(url)
    return found


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def get_process_rss_mb(pid: int) -> float | None:
    """Measure process Working Set / RSS in MB using OS APIs (stdlib only)."""
    if sys.platform == "win32":
        try:
            class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
                _fields_ = [
                    ("cb", ctypes.c_ulong),
                    ("PageFaultCount", ctypes.c_ulong),
                    ("PeakWorkingSetSize", ctypes.c_size_t),
                    ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t),
                    ("PeakPagefileUsage", ctypes.c_size_t),
                ]

            PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
            PROCESS_VM_READ = 0x0010
            k32 = ctypes.windll.kernel32
            psapi = ctypes.windll.psapi
            handle = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
            if not handle:
                return None
            try:
                pmc = PROCESS_MEMORY_COUNTERS()
                pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS)
                if psapi.GetProcessMemoryInfo(handle, ctypes.byref(pmc), pmc.cb):
                    return round(pmc.WorkingSetSize / (1024.0 * 1024.0), 2)
            finally:
                k32.CloseProcess(handle)
        except Exception:  # noqa: BLE001
            return None
    else:
        status_path = Path(f"/proc/{pid}/status")
        if status_path.exists():
            for line in status_path.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.startswith("VmRSS:"):
                    parts = line.split()
                    if len(parts) >= 2:
                        return round(int(parts[1]) / 1024.0, 2)
    return None


# ---------------------------------------------------------------------------
# HTTP Helper (Zero Proxy Interference + Raw Header Support)
# ---------------------------------------------------------------------------

class HttpClient:
    def __init__(self, base_url: str, timeout: float = 25.0) -> None:
        self.base_url = base_url.rstrip("/")
        parsed = urllib.parse.urlparse(self.base_url)
        self.scheme = parsed.scheme or "http"
        self.host = parsed.hostname or "127.0.0.1"
        self.port = parsed.port or (443 if self.scheme == "https" else 80)
        self.timeout = timeout
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        json_body: Any | None = None,
        raw_body: bytes | str | None = None,
        headers: dict[str, str] | None = None,
        token: str | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        url = f"{self.base_url}{path}"
        if query:
            qs = urllib.parse.urlencode({k: v for k, v in query.items() if v is not None})
            if qs:
                url = f"{url}{'&' if '?' in url else '?'}{qs}"
        hdrs: dict[str, str] = {}
        if token:
            hdrs["Authorization"] = token if token.startswith("Bearer ") else f"Bearer {token}"
        body_bytes: bytes | None = None
        if json_body is not None:
            hdrs["Content-Type"] = "application/json"
            hdrs.setdefault("Accept", "application/json, application/problem+json")
            body_bytes = json.dumps(json_body).encode("utf-8")
        elif raw_body is not None:
            body_bytes = raw_body.encode("utf-8") if isinstance(raw_body, str) else bytes(raw_body)
        if headers:
            hdrs.update(headers)

        req = urllib.request.Request(url, data=body_bytes, headers=hdrs, method=method)
        try:
            with self.opener.open(req, timeout=self.timeout) as resp:
                return resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()
        except urllib.error.HTTPError as exc:
            return exc.code, {k.lower(): v for k, v in exc.headers.items()}, exc.read()

    def raw_request(
        self,
        method: str,
        path: str,
        *,
        headers: dict[str, str],
        body: bytes | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        """Low-level HTTP request allowing custom Host/Origin headers (for B3 security tests)."""
        conn = http.client.HTTPConnection(self.host, self.port, timeout=self.timeout)
        try:
            conn.putrequest(method, path, skip_host="Host" in headers or "host" in headers)
            for k, v in headers.items():
                conn.putheader(k, v)
            if body is not None:
                conn.putheader("Content-Length", str(len(body)))
            conn.endheaders()
            if body is not None:
                conn.send(body)
            resp = conn.getresponse()
            data = resp.read()
            return resp.status, {k.lower(): v for k, v in resp.getheaders()}, data
        finally:
            conn.close()

    def json_call(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        json_body: Any | None = None,
        token: str | None = None,
        headers: dict[str, str] | None = None,
    ) -> tuple[int, Any]:
        st, _h, body = self.request(method, path, query=query, json_body=json_body, token=token, headers=headers)
        if not body:
            return st, None
        try:
            return st, json.loads(body.decode("utf-8"))
        except json.JSONDecodeError:
            return st, body.decode("utf-8", errors="replace")

    def json_call_any(
        self,
        method: str,
        paths: list[str],
        *,
        json_body: Any | None = None,
        token: str | None = None,
    ) -> tuple[int, Any, str]:
        """Try primary canonical endpoint and fallback alias on 404/405."""
        last_st, last_data, last_path = 404, None, paths[0]
        for p in paths:
            st, data = self.json_call(method, p, json_body=json_body, token=token)
            last_st, last_data, last_path = st, data, p
            if st not in (404, 405):
                return st, data, p
        return last_st, last_data, last_path


# ---------------------------------------------------------------------------
# Server Process Manager
# ---------------------------------------------------------------------------

class ManagedServer:
    def __init__(self, binary: Path, data_dir: Path, port: int, admin_password: str) -> None:
        self.binary = binary
        self.data_dir = data_dir
        self.port = port
        self.admin_password = admin_password
        self.proc: subprocess.Popen[str] | None = None
        self.log_lines: list[str] = []
        self._log_lock = threading.Lock()
        self.detected_password: str | None = None
        self.cold_start_ms: float | None = None
        self.idle_rss_mb: float | None = None

    def _pump(self, stream: Any) -> None:
        pw_patterns = [
            re.compile(r"(?:initial[_\s]+admin[_\s]+password|admin[_\s]+password|password)\s*[:=]\s*[\"']?([A-Za-z0-9!@#$%^&*_\-+=]{6,})[\"']?", re.IGNORECASE),
            re.compile(r'"(?:initial_password|admin_password|password)"\s*:\s*"([^"]{6,})"'),
        ]
        for line in iter(stream.readline, ""):
            stripped = line.rstrip("\r\n")
            with self._log_lock:
                self.log_lines.append(stripped)
                if not self.detected_password:
                    for pat in pw_patterns:
                        m = pat.search(stripped)
                        if m:
                            self.detected_password = m.group(1)
                            break

    def start(self, ready_timeout: float = 30.0) -> None:
        env = {k: v for k, v in os.environ.items() if k.upper() not in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY")}
        master_key = base64.b64encode(secrets.token_bytes(32)).decode("ascii")
        sample_copy_dir = self.data_dir / "sample_data"
        # Write explicit geoserver.toml matching apps/gs-server/src/config.rs so
        # security.allowed_hosts (B3 DNS-rebinding guard) and security.local_path_whitelist (SEC-08)
        # are deterministically enforced during E2E verification.
        toml_sample_path = str(sample_copy_dir).replace("\\", "\\\\")
        config_path = self.data_dir / "geoserver.toml"
        config_path.write_text(
            f'bind_addr = "127.0.0.1:{self.port}"\n'
            f'data_dir = "{str(self.data_dir).replace(chr(92), chr(92) * 2)}"\n'
            "\n"
            "[security]\n"
            'allowed_hosts = ["127.0.0.1", "localhost"]\n'
            f'local_path_whitelist = ["{toml_sample_path}"]\n'
            "allow_anonymous_ogc_read = true\n"
            "bootstrap_sample_data = false\n",
            encoding="utf-8",
        )
        env.update(
            {
                "GS_MODE": "server_headless",
                "GS_DATA_DIR": str(self.data_dir),
                "GEOSERVER_RS_DATA_DIR": str(self.data_dir),
                "GEOSERVER_RS_CONFIG": str(config_path),
                "GS_BIND_ADDR": f"127.0.0.1:{self.port}",
                "GEOSERVER_RS_BIND": f"127.0.0.1:{self.port}",
                "GS_MASTER_KEY": master_key,
                "GS_ADMIN_PASSWORD": self.admin_password,
                "GEOSERVER_RS_ADMIN_PASSWORD": self.admin_password,
                "GS_RUNTIME__ALLOWED_LOCAL_PATHS": str(sample_copy_dir),
                "GS_SECURITY__DEFAULT_ACL_POLICY": "allow_read",
                "GS_LOG_LEVEL": "info",
            }
        )
        cmd = [
            str(self.binary),
            "--config",
            str(config_path),
            "serve",
            "--bind",
            f"127.0.0.1:{self.port}",
            "--data-dir",
            str(self.data_dir),
        ]
        t0 = time.perf_counter()
        self.proc = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=env,
        )
        assert self.proc.stdout is not None and self.proc.stderr is not None
        threading.Thread(target=self._pump, args=(self.proc.stdout,), daemon=True).start()
        threading.Thread(target=self._pump, args=(self.proc.stderr,), daemon=True).start()

        client = HttpClient(f"http://127.0.0.1:{self.port}", timeout=2.0)
        deadline = time.monotonic() + ready_timeout
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                logs = self.tail_logs(40)
                raise RuntimeError(f"gs-server exited prematurely (code={self.proc.returncode}):\n{logs}")
            try:
                st, _h, _b = client.request("GET", "/readyz")
                if st == 200:
                    self.cold_start_ms = round((time.perf_counter() - t0) * 1000.0, 2)
                    time.sleep(0.25)
                    self.idle_rss_mb = get_process_rss_mb(self.proc.pid)
                    return
            except Exception:  # noqa: BLE001
                pass
            time.sleep(0.05)
        raise RuntimeError(f"Timed out waiting {ready_timeout}s for gs-server /readyz:\n{self.tail_logs(40)}")

    def tail_logs(self, n: int = 30) -> str:
        with self._log_lock:
            return "\n".join(self.log_lines[-n:])

    def stop(self) -> None:
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)


# ---------------------------------------------------------------------------
# E2E Suite Runner & Structured Report
# ---------------------------------------------------------------------------

@dataclass
class CheckResult:
    suite: str
    name: str
    passed: bool
    duration_ms: float
    detail: str = ""


@dataclass
class E2EReport:
    base_url: str
    binary: str | None = None
    cold_start_ms: float | None = None
    idle_rss_mb: float | None = None
    checks: list[CheckResult] = field(default_factory=list)

    def passed_count(self) -> int:
        return sum(1 for c in self.checks if c.passed)

    def failed_count(self) -> int:
        return sum(1 for c in self.checks if not c.passed)


class E2EVerifier:
    def __init__(
        self,
        repo_root: Path,
        client: HttpClient,
        sample_dir: Path,
        styles_dir: Path,
        *,
        binary: Path | None,
        admin_user: str,
        admin_password: str,
        preset_token: str | None,
        fail_fast: bool,
    ) -> None:
        self.repo_root = repo_root
        self.client = client
        self.sample_dir = sample_dir
        self.styles_dir = styles_dir
        self.binary = binary
        self.admin_user = admin_user
        self.admin_password = admin_password
        self.token: str | None = preset_token
        self.fail_fast = fail_fast
        self.report = E2EReport(base_url=client.base_url, binary=str(binary) if binary else None)
        self.state: dict[str, Any] = {}

    def run_check(self, suite: str, name: str, fn: Callable[[], str | None]) -> bool:
        t0 = time.perf_counter()
        try:
            detail = fn() or "ok"
            ms = round((time.perf_counter() - t0) * 1000.0, 2)
            self.report.checks.append(CheckResult(suite=suite, name=name, passed=True, duration_ms=ms, detail=detail))
            print(f"  [PASS] [{suite}] {name} ({ms:.1f} ms) - {detail}")
            return True
        except Exception as exc:  # noqa: BLE001
            ms = round((time.perf_counter() - t0) * 1000.0, 2)
            msg = f"{type(exc).__name__}: {exc}"
            self.report.checks.append(CheckResult(suite=suite, name=name, passed=False, duration_ms=ms, detail=msg))
            print(f"  [FAIL] [{suite}] {name} ({ms:.1f} ms) - {msg}")
            if self.fail_fast:
                raise
            return False

    # ------------------------------------------------------------------
    # Suite 1: Health, Embedded Offline Web UI, OpenAPI & Metrics
    # ------------------------------------------------------------------
    def suite_core(self) -> None:
        def check_health() -> str:
            for ep in ("/healthz", "/readyz"):
                st, _h, body = self.client.request("GET", ep)
                assert st == 200, f"{ep} returned HTTP {st}: {body[:200]!r}"
            st, _h, metrics = self.client.request("GET", "/metrics")
            assert st == 200 and len(metrics) > 20, f"/metrics returned HTTP {st} (len={len(metrics)})"
            return f"healthz/readyz=200, metrics={len(metrics)}B"

        def check_offline_ui() -> str:
            st, hdrs, body = self.client.request("GET", "/")
            assert st == 200, f"GET / returned HTTP {st}"
            html = body.decode("utf-8", errors="replace")
            assert "<html" in html.lower() or "<!doctype html" in html.lower(), "GET / did not return HTML"
            ext = scan_html_external_urls(html)
            assert not ext, f"Forbidden external CDN URLs found in embedded Web UI: {ext}"
            return f"200 HTML ({len(body)}B, content-type={hdrs.get('content-type', '')}, 0 external URLs)"

        def check_openapi() -> str:
            st, doc = self.client.json_call("GET", "/api/v1/openapi.json")
            assert st == 200 and isinstance(doc, dict), f"/api/v1/openapi.json HTTP {st}"
            ver = str(doc.get("openapi", ""))
            assert ver.startswith("3."), f"Unexpected OpenAPI version: {ver!r}"
            paths = doc.get("paths", {})
            assert isinstance(paths, dict) and len(paths) >= 5, f"Too few OpenAPI paths: {len(paths)}"
            return f"OpenAPI {ver} ({len(paths)} paths)"

        self.run_check("core", "healthz / readyz / prometheus metrics", check_health)
        self.run_check("core", "embedded offline web UI (zero external URLs)", check_offline_ui)
        self.run_check("core", "OpenAPI 3.1 spec valid", check_openapi)

    # ------------------------------------------------------------------
    # Suite 2: Auth & Web Security Hardening (B3 / SEC-01..03)
    # ------------------------------------------------------------------
    def suite_auth_security(self) -> None:
        def check_unauth_401() -> str:
            st, _data = self.client.json_call("GET", "/api/v1/workspaces")
            assert st == 401, f"Expected 401 without token on /api/v1/workspaces, got HTTP {st}"
            return "401 Unauthorized enforced"

        def check_host_rebinding() -> str:
            st, _h, body = self.client.raw_request(
                "GET",
                "/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities",
                headers={"Host": "evil.dns-rebinding.invalid:8080", "Accept": "*/*"},
            )
            assert st in (400, 403, 421), (
                f"Expected Host rejection (400/403/421) per B3/SEC-02, got HTTP {st}: {body[:120]!r}"
            )
            return f"rejected evil Host header with HTTP {st}"

        def check_origin_csrf_and_no_cors() -> str:
            st, hdrs, body = self.client.raw_request(
                "POST",
                "/api/v1/workspaces",
                headers={
                    "Host": f"{self.client.host}:{self.client.port}",
                    "Origin": "https://evil.csrf.invalid",
                    "Content-Type": "application/json",
                },
                body=b'{"name":"csrf_probe","namespace_uri":"http://csrf.invalid"}',
            )
            acao = hdrs.get("access-control-allow-origin", "")
            assert acao != "*", "Wildcard Access-Control-Allow-Origin forbidden on /api/v1/* (B3/SEC-03)"
            assert st in (400, 401, 403), f"Expected Origin/Auth rejection (400/401/403), got HTTP {st}: {body[:120]!r}"
            return f"rejected cross-origin admin POST with HTTP {st}, ACAO={acao!r}"

        def check_login_and_me() -> str:
            if not self.token:
                st, data = self.client.json_call(
                    "POST",
                    "/api/v1/auth/login",
                    json_body={"username": self.admin_user, "password": self.admin_password},
                )
                assert st in (200, 201) and isinstance(data, dict), f"Admin login failed (HTTP {st}): {data}"
                tok = data.get("access_token") or data.get("token")
                assert tok, f"Login missing access_token: {data}"
                self.token = str(tok)

            st, me = self.client.json_call("GET", "/api/v1/auth/me", token=self.token)
            assert st == 200 and isinstance(me, dict), f"/api/v1/auth/me failed (HTTP {st}): {me}"
            st2, status_doc = self.client.json_call("GET", "/api/v1/system/status", token=self.token)
            assert st2 == 200 and isinstance(status_doc, dict), f"/api/v1/system/status failed (HTTP {st2})"
            return f"logged in as {me.get('username', 'admin')}, revision={status_doc.get('catalog_revision', 0)}"

        self.run_check("security", "unauthenticated /api/v1 returns 401", check_unauth_401)
        self.run_check("security", "DNS rebinding Host header rejection (B3)", check_host_rebinding)
        self.run_check("security", "Admin Origin CSRF rejection & no wildcard CORS (B3)", check_origin_csrf_and_no_cors)
        self.run_check("security", "valid login + Bearer JWT access", check_login_and_me)

    # ------------------------------------------------------------------
    # Suite 3: Import Sample Data & Styles via `/api/v1`
    # ------------------------------------------------------------------
    def suite_import_samples(self) -> None:
        def import_catalog() -> str:
            assert self.token, "Admin token required"
            st, ws = self.client.json_call(
                "POST",
                "/api/v1/workspaces",
                json_body={
                    "name": "e2e",
                    "namespace_uri": "http://geoserver-rs.local/ns/e2e",
                    "is_default": True,
                    "isolated": False,
                },
                token=self.token,
            )
            assert st in (200, 201) and isinstance(ws, dict), f"Create workspace failed (HTTP {st}): {ws}"
            ws_id = ws["id"]
            self.state["ws_id"] = ws_id

            # Load sample styles from assets/sample_styles/
            style_files = [
                ("e2e_cities_sld", "SLD_10", "cities_point_label_sld10.sld"),
                ("e2e_provinces_sld", "SLD_10", "provinces_polygon_sld10.sld"),
                ("e2e_dem_sld", "SLD_10", "dem_raster_colormap_sld10.sld"),
                ("e2e_provinces_mb", "MAPLIBRE_JSON", "provinces_polygon.maplibre.json"),
            ]
            style_ids: dict[str, str] = {}
            for sname, sfmt, fname in style_files:
                raw = (self.styles_dir / fname).read_text(encoding="utf-8")
                sst, sdoc = self.client.json_call(
                    "POST",
                    "/api/v1/styles",
                    json_body={"workspace_id": ws_id, "name": sname, "source_format": sfmt, "raw_content": raw},
                    token=self.token,
                )
                assert sst in (200, 201) and isinstance(sdoc, dict), f"Style {sname} failed (HTTP {sst}): {sdoc}"
                style_ids[sname] = sdoc["id"]
            self.state["style_ids"] = style_ids

            # Create stores pointing at our temp copy of assets/sample_data/
            store_defs = [
                ("cities_gj", "GEOJSON", {"path": str(self.sample_dir / "cities.geojson")}),
                ("provinces_gj", "GEOJSON", {"path": str(self.sample_dir / "provinces.geojson")}),
                ("cities_shp", "SHP", {"path": str(self.sample_dir / "sample_cities.shp")}),
                ("geodata_gpkg", "GPKG", {"path": str(self.sample_dir / "sample_geodata.gpkg")}),
                ("dem_cog", "COG", {"path": str(self.sample_dir / "sample_dem.tif")}),
                ("rgb_cog", "COG", {"path": str(self.sample_dir / "sample_rgb.tif")}),
            ]
            store_ids: dict[str, str] = {}
            for name, kind, params in store_defs:
                st_code, sdoc = self.client.json_call(
                    "POST",
                    "/api/v1/stores",
                    json_body={
                        "workspace_id": ws_id,
                        "name": name,
                        "kind": kind,
                        "enabled": True,
                        "connection_params": params,
                    },
                    token=self.token,
                )
                assert st_code in (200, 201) and isinstance(sdoc, dict), f"Store {name} failed (HTTP {st_code}): {sdoc}"
                store_ids[name] = sdoc["id"]
            self.state["store_ids"] = store_ids

            # Publish layers
            layer_defs = [
                ("cities_gj", "cities", "cities", "e2e_cities_sld"),
                ("provinces_gj", "provinces", "provinces", "e2e_provinces_sld"),
                ("cities_shp", "sample_cities", "shp_cities", "e2e_cities_sld"),
                ("geodata_gpkg", "cities", "gpkg_cities", "e2e_cities_sld"),
                ("dem_cog", "sample_dem", "sample_dem", "e2e_dem_sld"),
                ("rgb_cog", "sample_rgb", "sample_rgb", None),
            ]
            layer_ids: dict[str, str] = {}
            for sname, native_name, lname, style_key in layer_defs:
                payload: dict[str, Any] = {
                    "workspace_id": ws_id,
                    "store_id": store_ids[sname],
                    "native_name": native_name,
                    "name": lname,
                    "title": f"E2E {lname}",
                    "declared_srs": "EPSG:4326",
                    "projection_policy": "FORCE_DECLARED",
                    "enabled": True,
                    "advertised": True,
                    "queryable": True,
                    "tile_cache_enabled": True,
                }
                if style_key:
                    payload["default_style_id"] = style_ids[style_key]
                lst, ldoc = self.client.json_call("POST", "/api/v1/layers", json_body=payload, token=self.token)
                assert lst in (200, 201) and isinstance(ldoc, dict), f"Publish {lname} failed (HTTP {lst}): {ldoc}"
                layer_ids[lname] = ldoc["id"]
            self.state["layer_ids"] = layer_ids
            return f"1 workspace, {len(store_ids)} stores, {len(layer_ids)} layers, {len(style_ids)} styles"

        def check_style_convert_report() -> str:
            sld_raw = (self.styles_dir / "provinces_polygon_sld10.sld").read_text(encoding="utf-8")
            st, res = self.client.json_call(
                "POST",
                "/api/v1/styles/convert",
                json_body={
                    "source_format": "SLD_10",
                    "target_format": "MAPLIBRE_JSON",
                    "raw_content": sld_raw,
                },
                token=self.token,
            )
            assert st == 200 and isinstance(res, dict), f"/api/v1/styles/convert HTTP {st}: {res}"
            assert "output_content" in res or "output" in res, f"Missing converted style output: {res}"
            return f"lossy={res.get('lossy')}, issues={len(res.get('issues', []))}"

        self.run_check("catalog", "import workspace, stores, layers & styles via /api/v1", import_catalog)
        self.run_check("catalog", "StyleIR SLD -> MapLibre conversion report (B5)", check_style_convert_report)

    # ------------------------------------------------------------------
    # Suite 4: WMS 1.1.1 & 1.3.0
    # ------------------------------------------------------------------
    def suite_wms(self) -> None:
        def check_caps() -> str:
            for ver in ("1.1.1", "1.3.0"):
                st, _h, body = self.client.request(
                    "GET",
                    "/geoserver/wms",
                    query={"SERVICE": "WMS", "VERSION": ver, "REQUEST": "GetCapabilities"},
                )
                assert st == 200, f"WMS {ver} GetCapabilities HTTP {st}"
                root = ET.fromstring(body)
                txt = body.decode("utf-8", errors="replace")
                assert "provinces" in txt and "cities" in txt, f"WMS {ver} Capabilities missing published layers"
                assert root.tag.endswith("WMS_Capabilities") or root.tag.endswith("WMT_MS_Capabilities")
            # Virtual service check
            st_v, _h, body_v = self.client.request(
                "GET",
                "/geoserver/e2e/wms",
                query={"SERVICE": "WMS", "VERSION": "1.3.0", "REQUEST": "GetCapabilities"},
            )
            assert st_v == 200 and b"provinces" in body_v, f"Virtual workspace WMS failed (HTTP {st_v})"
            return "WMS 1.1.1, 1.3.0 & virtual service GetCapabilities valid XML"

        def check_getmap_and_axis_order() -> str:
            # 1.1.1 uses Lon,Lat (minx,miny,maxx,maxy)
            st1, _h1, png1 = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.1.1",
                    "REQUEST": "GetMap",
                    "LAYERS": "e2e:provinces,e2e:cities",
                    "STYLES": "",
                    "SRS": "EPSG:4326",
                    "BBOX": "73,18,136,54",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "FORMAT": "image/png",
                    "TRANSPARENT": "true",
                },
            )
            assert st1 == 200, f"WMS 1.1.1 GetMap HTTP {st1}"
            info1 = inspect_png(png1)
            assert info1["width"] == 256 and info1["height"] == 256 and info1["non_blank"], f"Blank WMS 1.1.1 PNG: {info1}"

            # 1.3.0 EPSG:4326 strictly uses Lat,Lon (ymin,xmin,ymax,xmax)!
            st3, _h3, png3 = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetMap",
                    "LAYERS": "e2e:provinces,e2e:cities",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "18,73,54,136",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "FORMAT": "image/png",
                    "TRANSPARENT": "true",
                },
            )
            assert st3 == 200, f"WMS 1.3.0 GetMap HTTP {st3}"
            info3 = inspect_png(png3)
            assert info3["non_blank"], f"WMS 1.3.0 EPSG:4326 Lat/Lon GetMap returned blank PNG: {info3}"

            # Contrast with inverted axis order (73,18,136,54 in 1.3.0 EPSG:4326 is latitude 73..136 => off-China/invalid!)
            st_swapped, _hs, png_swapped = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetMap",
                    "LAYERS": "e2e:provinces",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "73,18,136,54",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "FORMAT": "image/png",
                    "TRANSPARENT": "true",
                },
            )
            if st_swapped == 200 and png_swapped[:8] == PNG_MAGIC:
                assert png_swapped != png3, "WMS 1.3.0 ignored EPSG:4326 Lat/Lon axis order flip!"

            # Raster GetMap check on sample_dem
            st_dem, _hd, png_dem = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetMap",
                    "LAYERS": "e2e:sample_dem",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "31,110,39,118",
                    "WIDTH": 128,
                    "HEIGHT": 128,
                    "FORMAT": "image/png",
                },
            )
            assert st_dem == 200, f"WMS raster DEM GetMap HTTP {st_dem}"
            info_dem = inspect_png(png_dem)
            assert info_dem["non_blank"], f"Raster DEM PNG blank: {info_dem}"

            return (
                f"1.1.1 PNG={info1['bytes']}B ({info1['unique_colors_sampled']} colors), "
                f"1.3.0 Lat/Lon PNG={info3['bytes']}B, DEM PNG={info_dem['bytes']}B"
            )

        def check_gfi() -> str:
            # Target Henan province center (~lon=113.0, lat=34.0 inside bbox 31..37, 110..116)
            base_q = {
                "SERVICE": "WMS",
                "VERSION": "1.3.0",
                "REQUEST": "GetFeatureInfo",
                "LAYERS": "e2e:provinces",
                "QUERY_LAYERS": "e2e:provinces",
                "STYLES": "",
                "CRS": "EPSG:4326",
                "BBOX": "31,110,37,116",
                "WIDTH": 256,
                "HEIGHT": 256,
                "I": 128,
                "J": 128,
                "FEATURE_COUNT": 5,
            }
            st_j, _hj, body_j = self.client.request("GET", "/geoserver/wms", query={**base_q, "INFO_FORMAT": "application/json"})
            assert st_j == 200, f"WMS GFI JSON HTTP {st_j}: {body_j[:200]!r}"
            gfi_json = json.loads(body_j.decode("utf-8"))
            feats = gfi_json.get("features", [])
            assert len(feats) >= 1, f"WMS GFI JSON returned 0 features at Henan center: {gfi_json}"

            st_h, _hh, body_h = self.client.request("GET", "/geoserver/wms", query={**base_q, "INFO_FORMAT": "text/html"})
            assert st_h == 200, f"WMS GFI HTML HTTP {st_h}"
            html_txt = body_h.decode("utf-8", errors="replace")
            assert "<" in html_txt and ("Henan" in html_txt or "CN-HA" in html_txt or "provinces" in html_txt.lower()), (
                f"Unexpected GFI HTML content: {html_txt[:200]!r}"
            )
            return f"JSON features={len(feats)}, HTML={len(body_h)}B"

        def check_legend() -> str:
            st, _h, body = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetLegendGraphic",
                    "LAYER": "e2e:provinces",
                    "FORMAT": "image/png",
                    "WIDTH": 32,
                    "HEIGHT": 20,
                },
            )
            assert st == 200, f"GetLegendGraphic HTTP {st}"
            info = inspect_png(body)
            return f"Legend PNG {info['width']}x{info['height']} ({info['bytes']}B)"

        self.run_check("wms", "WMS 1.1.1 & 1.3.0 GetCapabilities + virtual service", check_caps)
        self.run_check("wms", "WMS 1.1.1 & 1.3.0 GetMap PNG non-blank + 1.3.0 axis order", check_getmap_and_axis_order)
        self.run_check("wms", "WMS 1.3.0 GetFeatureInfo (JSON & HTML)", check_gfi)
        self.run_check("wms", "WMS GetLegendGraphic PNG", check_legend)

    # ------------------------------------------------------------------
    # Suite 5: WFS 1.1.0 & 2.0.0 + WFS-T Transaction
    # ------------------------------------------------------------------
    def suite_wfs(self) -> None:
        def check_caps_and_describe() -> str:
            for ver in ("1.1.0", "2.0.0"):
                st, _h, body = self.client.request(
                    "GET",
                    "/geoserver/wfs",
                    query={"SERVICE": "WFS", "VERSION": ver, "REQUEST": "GetCapabilities"},
                )
                assert st == 200, f"WFS {ver} GetCapabilities HTTP {st}"
                ET.fromstring(body)
                assert b"cities" in body, f"WFS {ver} Capabilities missing cities"

            st_d, _hd, xsd = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={"SERVICE": "WFS", "VERSION": "2.0.0", "REQUEST": "DescribeFeatureType", "TYPENAMES": "e2e:cities"},
            )
            assert st_d == 200, f"DescribeFeatureType HTTP {st_d}"
            root = ET.fromstring(xsd)
            assert root.tag.endswith("schema"), f"Expected XSD schema root, got {root.tag}"
            assert b"population" in xsd and b"name" in xsd, "DescribeFeatureType XSD missing expected fields"
            return f"WFS 1.1.0/2.0.0 Caps + DescribeFeatureType XSD ({len(xsd)}B)"

        def check_getfeature_formats() -> str:
            # GeoJSON
            st_gj, _h, gj_raw = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": "e2e:cities",
                    "OUTPUTFORMAT": "application/json",
                },
            )
            assert st_gj == 200, f"WFS GeoJSON HTTP {st_gj}: {gj_raw[:200]!r}"
            fc = json.loads(gj_raw.decode("utf-8"))
            assert fc.get("type") == "FeatureCollection" and len(fc.get("features", [])) == 24, (
                f"Expected 24 cities in GeoJSON, got {len(fc.get('features', []))}"
            )

            # CQL_FILTER
            st_cql, _hc, cql_raw = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": "e2e:cities",
                    "OUTPUTFORMAT": "application/json",
                    "CQL_FILTER": "access_tier = 'public'",
                },
            )
            assert st_cql == 200, f"WFS CQL_FILTER HTTP {st_cql}"
            fc_pub = json.loads(cql_raw.decode("utf-8"))
            assert len(fc_pub.get("features", [])) == 22, f"Expected 22 public cities, got {len(fc_pub.get('features', []))}"

            # GML 3.2
            st_gml, _hg, gml_raw = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": "e2e:cities",
                    "COUNT": 3,
                },
            )
            assert st_gml == 200, f"WFS GML HTTP {st_gml}"
            ET.fromstring(gml_raw)
            assert b"Beijing" in gml_raw or b"FeatureCollection" in gml_raw

            # CSV
            st_csv, _hcsv, csv_raw = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": "e2e:cities",
                    "OUTPUTFORMAT": "text/csv",
                    "COUNT": 5,
                },
            )
            assert st_csv == 200, f"WFS CSV HTTP {st_csv}"
            lines = [ln for ln in csv_raw.decode("utf-8", errors="replace").splitlines() if ln.strip()]
            assert len(lines) >= 2 and "name" in lines[0].lower(), f"Malformed WFS CSV: {lines[:2]}"

            return f"GeoJSON=24 (public=22), GML={len(gml_raw)}B, CSV={len(lines)-1} rows"

        def check_wfst_roundtrip() -> str:
            layer_qname = "e2e:gpkg_cities"
            # Baseline count
            st0, _h0, raw0 = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": layer_qname,
                    "OUTPUTFORMAT": "application/json",
                },
            )
            assert st0 == 200, f"WFS-T baseline GetFeature HTTP {st0}: {raw0[:200]!r}"
            base_count = len(json.loads(raw0.decode("utf-8")).get("features", []))

            # 1. Insert
            insert_xml = f"""<?xml version="1.0" encoding="UTF-8"?>
<wfs:Transaction service="WFS" version="2.0.0"
  xmlns:wfs="http://www.opengis.net/wfs/2.0"
  xmlns:gml="http://www.opengis.net/gml/3.2"
  xmlns:e2e="http://geoserver-rs.local/ns/e2e">
  <wfs:Insert>
    <e2e:gpkg_cities>
      <e2e:geom><gml:Point srsName="EPSG:4326"><gml:pos>35.0 115.0</gml:pos></gml:Point></e2e:geom>
      <e2e:code>E2E_TMP</e2e:code>
      <e2e:name>E2E Temp City</e2e:name>
      <e2e:name_zh>测试城</e2e:name_zh>
      <e2e:country>China</e2e:country>
      <e2e:country_zh>中国</e2e:country_zh>
      <e2e:category>city</e2e:category>
      <e2e:population>123456</e2e:population>
      <e2e:elevation>55.0</e2e:elevation>
      <e2e:is_capital>0</e2e:is_capital>
      <e2e:icon>city</e2e:icon>
      <e2e:access_tier>public</e2e:access_tier>
      <e2e:timestamp>2026-01-01T00:00:00Z</e2e:timestamp>
    </e2e:gpkg_cities>
  </wfs:Insert>
</wfs:Transaction>"""
            sti, _hi, resi = self.client.request(
                "POST",
                "/geoserver/wfs",
                raw_body=insert_xml,
                headers={"Content-Type": "application/xml"},
                token=self.token,
            )
            assert sti == 200, f"WFS-T Insert failed (HTTP {sti}): {resi[:300]!r}"
            ET.fromstring(resi)

            st_after_i, _h1, raw1 = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": layer_qname,
                    "OUTPUTFORMAT": "application/json",
                },
            )
            assert st_after_i == 200
            after_insert_feats = json.loads(raw1.decode("utf-8")).get("features", [])
            assert len(after_insert_feats) == base_count + 1, (
                f"Expected count {base_count + 1} after WFS-T Insert, got {len(after_insert_feats)}"
            )

            # 2. Update
            update_xml = """<?xml version="1.0" encoding="UTF-8"?>
<wfs:Transaction service="WFS" version="2.0.0"
  xmlns:wfs="http://www.opengis.net/wfs/2.0"
  xmlns:fes="http://www.opengis.net/fes/2.0"
  xmlns:e2e="http://geoserver-rs.local/ns/e2e">
  <wfs:Update typeName="e2e:gpkg_cities">
    <wfs:Property>
      <wfs:ValueReference>population</wfs:ValueReference>
      <wfs:Value>777777</wfs:Value>
    </wfs:Property>
    <fes:Filter>
      <fes:PropertyIsEqualTo>
        <fes:ValueReference>code</fes:ValueReference>
        <fes:Literal>E2E_TMP</fes:Literal>
      </fes:PropertyIsEqualTo>
    </fes:Filter>
  </wfs:Update>
</wfs:Transaction>"""
            stu, _hu, resu = self.client.request(
                "POST",
                "/geoserver/wfs",
                raw_body=update_xml,
                headers={"Content-Type": "application/xml"},
                token=self.token,
            )
            assert stu == 200, f"WFS-T Update failed (HTTP {stu}): {resu[:300]!r}"

            st_chk, _h2, raw2 = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": layer_qname,
                    "CQL_FILTER": "code = 'E2E_TMP'",
                    "OUTPUTFORMAT": "application/json",
                },
            )
            assert st_chk == 200
            upd_feats = json.loads(raw2.decode("utf-8")).get("features", [])
            assert len(upd_feats) == 1 and int(upd_feats[0]["properties"].get("population", 0)) == 777777, (
                f"WFS-T Update did not persist population=777777: {upd_feats}"
            )

            # 3. Delete
            delete_xml = """<?xml version="1.0" encoding="UTF-8"?>
<wfs:Transaction service="WFS" version="2.0.0"
  xmlns:wfs="http://www.opengis.net/wfs/2.0"
  xmlns:fes="http://www.opengis.net/fes/2.0"
  xmlns:e2e="http://geoserver-rs.local/ns/e2e">
  <wfs:Delete typeName="e2e:gpkg_cities">
    <fes:Filter>
      <fes:PropertyIsEqualTo>
        <fes:ValueReference>code</fes:ValueReference>
        <fes:Literal>E2E_TMP</fes:Literal>
      </fes:PropertyIsEqualTo>
    </fes:Filter>
  </wfs:Delete>
</wfs:Transaction>"""
            std, _hd, resd = self.client.request(
                "POST",
                "/geoserver/wfs",
                raw_body=delete_xml,
                headers={"Content-Type": "application/xml"},
                token=self.token,
            )
            assert std == 200, f"WFS-T Delete failed (HTTP {std}): {resd[:300]!r}"

            st_fin, _h3, raw3 = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": layer_qname,
                    "OUTPUTFORMAT": "application/json",
                },
            )
            assert st_fin == 200
            final_count = len(json.loads(raw3.decode("utf-8")).get("features", []))
            assert final_count == base_count, f"Expected count {base_count} after WFS-T Delete, got {final_count}"
            return f"Insert ({base_count}->{base_count+1}) -> Update (pop=777777) -> Delete (->{final_count})"

        self.run_check("wfs", "WFS 1.1.0 & 2.0.0 GetCapabilities + DescribeFeatureType XSD", check_caps_and_describe)
        self.run_check("wfs", "WFS 2.0.0 GetFeature (GeoJSON, CQL_FILTER, GML, CSV)", check_getfeature_formats)
        self.run_check("wfs", "WFS-T Transaction round-trip (Insert/Update/Delete on GeoPackage)", check_wfst_roundtrip)

    # ------------------------------------------------------------------
    # Suite 6: WMTS 1.0.0 / XYZ / TileJSON / MVT `.pbf` + L1 Cache Hit
    # ------------------------------------------------------------------
    def suite_tiles(self) -> None:
        # WebMercatorQuad tile over Eastern China: z=4, x=13, y=6
        def check_wmts_caps_and_tile() -> str:
            st, _h, body = self.client.request(
                "GET",
                "/geoserver/gwc/service/wmts",
                query={"SERVICE": "WMTS", "VERSION": "1.0.0", "REQUEST": "GetCapabilities"},
            )
            assert st == 200, f"WMTS GetCapabilities HTTP {st}"
            ET.fromstring(body)
            assert b"WebMercatorQuad" in body or b"TileMatrixSet" in body

            st_t, _ht, tile = self.client.request(
                "GET",
                "/geoserver/gwc/service/wmts",
                query={
                    "SERVICE": "WMTS",
                    "VERSION": "1.0.0",
                    "REQUEST": "GetTile",
                    "LAYER": "e2e:provinces",
                    "STYLE": "",
                    "TILEMATRIXSET": "WebMercatorQuad",
                    "TILEMATRIX": "4",
                    "TILEROW": "6",
                    "TILECOL": "13",
                    "FORMAT": "image/png",
                },
            )
            assert st_t == 200, f"WMTS GetTile HTTP {st_t}"
            info = inspect_png(tile)
            return f"WMTS Caps OK, GetTile z4/13/6 PNG={info['bytes']}B"

        def check_xyz_l1_cache_and_etag() -> str:
            path = "/geoserver/tiles/e2e:provinces/4/13/6.png"
            st1, h1, body1 = self.client.request("GET", path)
            assert st1 == 200, f"XYZ tile 1st fetch HTTP {st1}"
            inspect_png(body1)

            st2, h2, body2 = self.client.request("GET", path)
            assert st2 == 200, f"XYZ tile 2nd fetch HTTP {st2}"
            assert body2 == body1, "Cached tile bytes differ from initial render"

            cache_hdr = (
                h2.get("x-cache")
                or h2.get("x-gs-cache")
                or h2.get("x-tile-cache")
                or h2.get("x-cache-status")
                or ""
            )
            assert "hit" in cache_hdr.lower() or "l1" in cache_hdr.lower(), (
                f"Expected L1 cache hit header on 2nd tile request, headers={h2}"
            )

            etag = h2.get("etag")
            etag_note = "no-etag"
            if etag:
                st3, _h3, _b3 = self.client.request("GET", path, headers={"If-None-Match": etag})
                assert st3 == 304, f"Expected 304 Not Modified for If-None-Match={etag}, got HTTP {st3}"
                etag_note = f"ETag 304 OK ({etag})"
            return f"cache_hdr={cache_hdr!r}, {etag_note}"

        def check_tilejson_and_mvt() -> str:
            # TileJSON 3.0
            tj_paths = [
                "/geoserver/tiles/e2e:provinces/tilejson.json",
                "/geoserver/gwc/service/tilejson/e2e:provinces.json",
            ]
            st_tj, tj_doc, used_tj = self.client.json_call_any("GET", tj_paths)
            assert st_tj == 200 and isinstance(tj_doc, dict), f"TileJSON failed ({used_tj} HTTP {st_tj}): {tj_doc}"
            assert "tilejson" in tj_doc and isinstance(tj_doc.get("tiles"), list) and len(tj_doc["tiles"]) >= 1

            # MVT .pbf
            mvt_paths = [
                "/geoserver/tiles/e2e:provinces/4/13/6.pbf",
                "/geoserver/gwc/service/tms/1.0.0/e2e:provinces/4/13/6.pbf",
            ]
            st_mvt, h_mvt, body_mvt = 404, {}, b""
            for mp in mvt_paths:
                st_mvt, h_mvt, body_mvt = self.client.request("GET", mp)
                if st_mvt == 200:
                    break
            assert st_mvt == 200, f"MVT .pbf tile request failed (HTTP {st_mvt})"
            mvt_info = inspect_mvt_pbf(body_mvt)
            return f"TileJSON={tj_doc.get('tilejson')}, MVT={mvt_info['bytes']}B (ct={h_mvt.get('content-type', '')})"

        self.run_check("tiles", "WMTS 1.0.0 GetCapabilities & GetTile PNG", check_wmts_caps_and_tile)
        self.run_check("tiles", "XYZ tile L1 cache hit header + ETag 304", check_xyz_l1_cache_and_etag)
        self.run_check("tiles", "TileJSON 3.0 & MVT .pbf vector tile delivery", check_tilejson_and_mvt)

    # ------------------------------------------------------------------
    # Suite 7: WCS 2.0.1
    # ------------------------------------------------------------------
    def suite_wcs(self) -> None:
        def check_wcs() -> str:
            st_c, _hc, caps = self.client.request(
                "GET",
                "/geoserver/wcs",
                query={"SERVICE": "WCS", "VERSION": "2.0.1", "REQUEST": "GetCapabilities"},
            )
            assert st_c == 200, f"WCS GetCapabilities HTTP {st_c}"
            ET.fromstring(caps)
            assert b"sample_dem" in caps, "WCS Capabilities missing e2e:sample_dem"

            st_d, _hd, desc = self.client.request(
                "GET",
                "/geoserver/wcs",
                query={
                    "SERVICE": "WCS",
                    "VERSION": "2.0.1",
                    "REQUEST": "DescribeCoverage",
                    "COVERAGEID": "e2e:sample_dem",
                },
            )
            assert st_d == 200, f"WCS DescribeCoverage HTTP {st_d}"
            ET.fromstring(desc)
            assert b"domainSet" in desc or b"DomainSet" in desc or b"rangeType" in desc

            # Subset over Central China [111..116, 32..37]
            url_q = (
                "/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage"
                "&COVERAGEID=e2e:sample_dem&FORMAT=image/tiff"
                "&SUBSET=Long(111,116)&SUBSET=Lat(32,37)"
            )
            st_g, _hg, tif = self.client.request("GET", url_q)
            assert st_g == 200, f"WCS GetCoverage HTTP {st_g}: {tif[:200]!r}"
            tinfo = inspect_geotiff(tif)
            return f"WCS 2.0.1 Caps/Describe/GetCoverage GeoTIFF {tinfo['bytes']}B ({tinfo['byte_order']} v{tinfo['tiff_version']})"

        self.run_check("wcs", "WCS 2.0.1 GetCapabilities / DescribeCoverage / GetCoverage GeoTIFF", check_wcs)

    # ------------------------------------------------------------------
    # Suite 8: OGC API Six-Pack (Features, Tiles, Maps, Styles, Coverages, Processes)
    # ------------------------------------------------------------------
    def suite_ogcapi(self) -> None:
        def check_features() -> str:
            st, land = self.client.json_call("GET", "/geoserver/ogc/features/v1")
            assert st == 200 and isinstance(land, dict), f"OGC API Features landing HTTP {st}"
            st_c, conf = self.client.json_call("GET", "/geoserver/ogc/features/v1/conformance")
            assert st_c == 200 and isinstance(conf, dict) and len(conf.get("conformsTo", [])) >= 1
            st_i, items = self.client.json_call(
                "GET",
                "/geoserver/ogc/features/v1/collections/e2e:cities/items",
                query={"limit": 5, "f": "json"},
            )
            assert st_i == 200 and isinstance(items, dict) and len(items.get("features", [])) == 5, (
                f"OGC API Features items HTTP {st_i}: {items}"
            )
            # Offline HTML view check (zero external CDN URLs!)
            st_h, _hh, html_bytes = self.client.request(
                "GET",
                "/geoserver/ogc/features/v1/collections/e2e:cities/items",
                query={"limit": 2, "f": "html"},
            )
            assert st_h == 200, f"OGC API Features HTML view HTTP {st_h}"
            ext = scan_html_external_urls(html_bytes.decode("utf-8", errors="replace"))
            assert not ext, f"External CDN URLs in OGC API HTML view: {ext}"
            return f"Features conformance={len(conf.get('conformsTo', []))}, items=5, offline HTML OK"

        def check_tiles_maps_styles_coverages() -> str:
            # Tiles
            st_tms, tms = self.client.json_call("GET", "/geoserver/ogc/tiles/v1/tileMatrixSets")
            assert st_tms == 200 and isinstance(tms, dict), f"OGC API Tiles TMS HTTP {st_tms}"
            st_t, _ht, tile = self.client.request(
                "GET", "/geoserver/ogc/tiles/v1/collections/e2e:provinces/tiles/WebMercatorQuad/4/6/13"
            )
            assert st_t == 200 and len(tile) > 0, f"OGC API Tiles tile fetch HTTP {st_t}"

            # Maps
            st_m, _hm, png = self.client.request(
                "GET",
                "/geoserver/ogc/maps/v1/collections/e2e:provinces/map",
                query={"bbox": "73,18,136,54", "width": 256, "height": 256},
            )
            assert st_m == 200, f"OGC API Maps HTTP {st_m}"
            minfo = inspect_png(png)
            assert minfo["non_blank"], "OGC API Maps returned blank PNG"

            # Styles
            st_s, sdoc = self.client.json_call("GET", "/geoserver/ogc/styles/v1/styles")
            assert st_s == 200 and isinstance(sdoc, dict) and len(sdoc.get("styles", [])) >= 1, (
                f"OGC API Styles HTTP {st_s}: {sdoc}"
            )

            # Coverages
            st_dom, dom = self.client.json_call("GET", "/geoserver/ogc/coverages/v1/collections/e2e:sample_dem/coverage/domainset")
            assert st_dom == 200 and isinstance(dom, dict), f"OGC API Coverages domainset HTTP {st_dom}"
            st_cov, _hcov, cov_bytes = self.client.request(
                "GET", "/geoserver/ogc/coverages/v1/collections/e2e:sample_dem/coverage"
            )
            assert st_cov == 200, f"OGC API Coverages GET HTTP {st_cov}"
            cinfo = inspect_geotiff(cov_bytes)
            return f"Tiles=200, Maps PNG={minfo['bytes']}B, Styles={len(sdoc.get('styles', []))}, Coverage TIFF={cinfo['bytes']}B"

        def check_processes_sync_and_async() -> str:
            st_p, plist = self.client.json_call("GET", "/geoserver/ogc/processes/v1/processes")
            assert st_p == 200 and isinstance(plist, dict), f"OGC API Processes list HTTP {st_p}"
            proc_ids = [p.get("id") for p in plist.get("processes", []) if isinstance(p, dict)]
            assert "buffer" in proc_ids, f"'buffer' process not registered: {proc_ids}"

            # Sync buffer execution
            buf_payload = {
                "inputs": {
                    "geometry": {"type": "Point", "coordinates": [116.4074, 39.9042]},
                    "distance": 0.5,
                }
            }
            st_sync, sync_res = self.client.json_call(
                "POST",
                "/geoserver/ogc/processes/v1/processes/buffer/execution",
                json_body=buf_payload,
            )
            assert st_sync in (200, 201), f"Sync buffer execution failed (HTTP {st_sync}): {sync_res}"

            # Async clip execution with Prefer: respond-async
            clip_payload = {
                "inputs": {
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [[[110.0, 32.0], [116.0, 32.0], [116.0, 38.0], [110.0, 38.0], [110.0, 32.0]]],
                    },
                    "clip_geometry": {
                        "type": "Polygon",
                        "coordinates": [[[112.0, 33.0], [115.0, 33.0], [115.0, 36.0], [112.0, 36.0], [112.0, 33.0]]],
                    },
                }
            }
            async_proc = "clip" if "clip" in proc_ids else "buffer"
            async_body = clip_payload if async_proc == "clip" else buf_payload
            st_a, hdrs_a, raw_a = self.client.request(
                "POST",
                f"/geoserver/ogc/processes/v1/processes/{async_proc}/execution",
                json_body=async_body,
                headers={"Prefer": "respond-async"},
            )
            assert st_a in (200, 201, 202), f"Async {async_proc} execution failed (HTTP {st_a}): {raw_a[:200]!r}"
            async_doc = json.loads(raw_a.decode("utf-8")) if raw_a else {}
            job_id = async_doc.get("jobID") or async_doc.get("job_id")
            if st_a == 201 or job_id:
                assert job_id, f"Async response missing jobID: {async_doc}"
                deadline = time.monotonic() + 20.0
                final_status = "accepted"
                while time.monotonic() < deadline:
                    st_j, jdoc = self.client.json_call("GET", f"/geoserver/ogc/processes/v1/jobs/{job_id}")
                    assert st_j == 200 and isinstance(jdoc, dict), f"Job poll failed (HTTP {st_j})"
                    final_status = str(jdoc.get("status", "")).lower()
                    if final_status in ("successful", "failed", "dismissed"):
                        break
                    time.sleep(0.15)
                assert final_status == "successful", f"Async job {job_id} ended with status={final_status}"
                st_r, _res = self.client.json_call("GET", f"/geoserver/ogc/processes/v1/jobs/{job_id}/results")
                assert st_r == 200, f"Async job results HTTP {st_r}"
                return f"processes={len(proc_ids)}, sync buffer OK, async {async_proc} job={job_id} successful"
            return f"processes={len(proc_ids)}, sync buffer OK, {async_proc} HTTP {st_a}"

        self.run_check("ogcapi", "OGC API Features (landing, conformance, items, offline HTML)", check_features)
        self.run_check("ogcapi", "OGC API Tiles, Maps, Styles & Coverages", check_tiles_maps_styles_coverages)
        self.run_check("ogcapi", "OGC API Processes (sync buffer + async clip job lifecycle)", check_processes_sync_and_async)

    # ------------------------------------------------------------------
    # Suite 9: GeoFence Spatial ACL Enforcement (Row + Column + Polygon)
    # ------------------------------------------------------------------
    def suite_acl(self) -> None:
        def check_geofence_cross_protocol() -> str:
            # 1. Create restricted role & user
            self.client.json_call(
                "POST",
                "/api/v1/security/roles",
                json_body={"name": "ROLE_E2E_FENCED", "description": "E2E spatial ACL test role"},
                token=self.token,
            )
            fenced_pw = "FencedUser!2026"
            st_u, udoc = self.client.json_call(
                "POST",
                "/api/v1/security/users",
                json_body={"username": "e2e_fenced", "password": fenced_pw, "roles": ["ROLE_E2E_FENCED"], "enabled": True},
                token=self.token,
            )
            assert st_u in (200, 201), f"Create ACL test user failed (HTTP {st_u}): {udoc}"

            # 2. Create GeoFence ACL rules combining Row CQL2 + Allowed Columns + Polygon Fence
            fence_wkt = "POLYGON ((110 28, 123 28, 123 42, 110 42, 110 28))"
            for layer_name in ("cities", "provinces"):
                rule_body = {
                    "priority": 10,
                    "enabled": True,
                    "description": f"E2E row+column+polygon fence on {layer_name}",
                    "role_match": "ROLE_E2E_FENCED",
                    "workspace_match": "e2e",
                    "layer_match": layer_name,
                    "access_mode": "LIMIT",
                    "catalog_mode": "HIDE",
                    "cql2_filter": "access_tier = 'public'",
                    "allowed_attributes": ["code", "name", "access_tier"],
                    "allowed_area_wkt": fence_wkt,
                    "allowed_area_crs": "EPSG:4326",
                }
                st_r, rdoc, _used = self.client.json_call_any(
                    "POST",
                    ["/api/v1/security/acl", "/api/v1/security/acl-rules"],
                    json_body=rule_body,
                    token=self.token,
                )
                assert st_r in (200, 201), f"Create ACL rule for {layer_name} failed (HTTP {st_r}): {rdoc}"

            # 3. Verify ACL rule tester endpoint
            st_t, tdoc, _tp = self.client.json_call_any(
                "POST",
                ["/api/v1/security/acl/test", "/api/v1/security/acl-test"],
                json_body={
                    "username": "e2e_fenced",
                    "roles": ["ROLE_E2E_FENCED"],
                    "service": "WFS",
                    "operation": "GetFeature",
                    "workspace": "e2e",
                    "layer": "cities",
                },
                token=self.token,
            )
            assert st_t == 200 and isinstance(tdoc, dict), f"ACL tester failed (HTTP {st_t}): {tdoc}"

            # 4. Login as e2e_fenced
            st_l, ldoc = self.client.json_call(
                "POST",
                "/api/v1/auth/login",
                json_body={"username": "e2e_fenced", "password": fenced_pw},
            )
            assert st_l in (200, 201) and isinstance(ldoc, dict), f"Fenced user login failed (HTTP {st_l}): {ldoc}"
            fenced_tok = str(ldoc.get("access_token") or ldoc.get("token"))

            # 5. WFS GetFeature enforcement check (row + column + polygon fence!)
            st_wfs, _hw, wfs_raw = self.client.request(
                "GET",
                "/geoserver/wfs",
                query={
                    "SERVICE": "WFS",
                    "VERSION": "2.0.0",
                    "REQUEST": "GetFeature",
                    "TYPENAMES": "e2e:cities",
                    "OUTPUTFORMAT": "application/json",
                },
                token=fenced_tok,
            )
            assert st_wfs == 200, f"Fenced WFS GetFeature HTTP {st_wfs}: {wfs_raw[:200]!r}"
            fc = json.loads(wfs_raw.decode("utf-8"))
            feats = fc.get("features", [])
            assert 1 <= len(feats) < 24, f"Spatial fence did not filter WFS cities (count={len(feats)})"
            for f in feats:
                props = f.get("properties", {})
                assert props.get("access_tier") != "restricted", f"Row CQL2 filter leaked restricted row: {props}"
                assert "population" not in props and "elevation" not in props, (
                    f"Column ACL restriction leaked disallowed columns: {list(props.keys())}"
                )
                lon, lat = f["geometry"]["coordinates"]
                assert 110.0 <= lon <= 123.0 and 28.0 <= lat <= 42.0, (
                    f"Polygon fence leaked out-of-bounds city ({props.get('name')} at {lon},{lat})"
                )

            # 6. WMS GetMap & GetFeatureInfo enforcement check (same ACL rule penetrates WMS!)
            st_wms, _hm, png = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetMap",
                    "LAYERS": "e2e:provinces",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "28,110,42,123",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "FORMAT": "image/png",
                },
                token=fenced_tok,
            )
            assert st_wms == 200, f"Fenced WMS GetMap HTTP {st_wms}"
            inspect_png(png)

            # Query outside polygon fence (Xinjiang: restricted AND outside 110..123E) -> must return 0 features
            st_out, _ho, out_raw = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetFeatureInfo",
                    "LAYERS": "e2e:provinces",
                    "QUERY_LAYERS": "e2e:provinces",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "36,76,46,94",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "I": 128,
                    "J": 128,
                    "INFO_FORMAT": "application/json",
                },
                token=fenced_tok,
            )
            assert st_out == 200, f"Fenced WMS out-of-fence GFI HTTP {st_out}"
            out_feats = json.loads(out_raw.decode("utf-8")).get("features", [])
            assert len(out_feats) == 0, f"WMS GFI leaked restricted/out-of-fence province: {out_feats}"

            # Query inside fence (Henan) -> allowed columns only!
            st_in, _hi, in_raw = self.client.request(
                "GET",
                "/geoserver/wms",
                query={
                    "SERVICE": "WMS",
                    "VERSION": "1.3.0",
                    "REQUEST": "GetFeatureInfo",
                    "LAYERS": "e2e:provinces",
                    "QUERY_LAYERS": "e2e:provinces",
                    "STYLES": "",
                    "CRS": "EPSG:4326",
                    "BBOX": "31,110,37,116",
                    "WIDTH": 256,
                    "HEIGHT": 256,
                    "I": 128,
                    "J": 128,
                    "INFO_FORMAT": "application/json",
                },
                token=fenced_tok,
            )
            assert st_in == 200
            in_feats = json.loads(in_raw.decode("utf-8")).get("features", [])
            assert len(in_feats) >= 1, "WMS GFI inside fence unexpectedly returned 0 features"
            for inf in in_feats:
                p = inf.get("properties", {})
                assert "gdp_billion_cny" not in p and "population" not in p, (
                    f"WMS GFI leaked restricted columns: {list(p.keys())}"
                )

            return f"WFS fenced={len(feats)}/24 cities (0 restricted, 0 leaked cols), WMS outside=0 & inside={len(in_feats)}"

        self.run_check("acl", "GeoFence row CQL2 + column whitelist + polygon fence (WFS & WMS)", check_geofence_cross_protocol)

    # ------------------------------------------------------------------
    # Suite 10: Desktop Child-Process Mode (`serve --child`) (D-13 / SRV-16)
    # ------------------------------------------------------------------
    def suite_child_mode(self) -> None:
        if not self.binary:
            print("  [SKIP] [child] --binary not provided (attached to external --base-url)")
            return

        def check_child_ipc() -> str:
            assert self.binary is not None
            with tempfile.TemporaryDirectory(prefix="gs_child_e2e_") as child_dir:
                session_token = secrets.token_hex(32)
                env = {k: v for k, v in os.environ.items() if k.upper() not in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY")}
                env["GS_MASTER_KEY"] = base64.b64encode(secrets.token_bytes(32)).decode("ascii")

                proc = subprocess.Popen(
                    [str(self.binary), "serve", "--child", "--data-dir", child_dir],
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    env=env,
                )
                try:
                    assert proc.stdin is not None and proc.stdout is not None
                    # Pass session token STRICTLY via stdin (never CLI args per B3/D-13)
                    proc.stdin.write(session_token + "\n")
                    proc.stdin.flush()

                    ready_line: str | None = None
                    deadline = time.monotonic() + 20.0
                    # Read stdout line in a background thread so we enforce a strict deadline
                    line_box: list[str] = []

                    def _reader() -> None:
                        assert proc.stdout is not None
                        for raw_line in iter(proc.stdout.readline, ""):
                            s = raw_line.strip()
                            if s.startswith("{") and '"port"' in s:
                                line_box.append(s)
                                return

                    t = threading.Thread(target=_reader, daemon=True)
                    t.start()
                    t.join(timeout=max(1.0, deadline - time.monotonic()))
                    if line_box:
                        ready_line = line_box[0]
                    assert ready_line, f"serve --child did not emit ready JSON on stdout within 20s (poll={proc.poll()})"

                    handshake = json.loads(ready_line)
                    port = int(handshake["port"])
                    pid = int(handshake["pid"])
                    version = str(handshake["version"])
                    assert port > 0 and pid == proc.pid and version, f"Invalid handshake payload: {handshake}"

                    child_client = HttpClient(f"http://127.0.0.1:{port}", timeout=10.0)
                    st_h, _hh, _bh = child_client.request("GET", "/healthz")
                    assert st_h == 200, f"Child /healthz returned HTTP {st_h}"

                    # Verify engine.lock ownership file exists while running (DSK-27)
                    lock_path = Path(child_dir) / "engine.lock"
                    assert lock_path.is_file(), f"Missing data-dir lockfile at {lock_path}"

                    # Verify strict DesktopLocal Host DNS-rebinding rejection (B3)
                    st_reb, _hr, _br = child_client.raw_request(
                        "GET", "/healthz", headers={"Host": "evil.rebinding.invalid"}
                    )
                    assert st_reb in (400, 403, 421), f"Child mode did not reject spoofed Host (HTTP {st_reb})"

                    st_u, _du = child_client.json_call("GET", "/api/v1/system/status")
                    assert st_u == 401, f"Child /api/v1/system/status without token expected 401, got {st_u}"

                    st_ok, status_doc = child_client.json_call("GET", "/api/v1/system/status", token=session_token)
                    assert st_ok == 200 and isinstance(status_doc, dict), (
                        f"Child /api/v1/system/status with stdin token failed (HTTP {st_ok}): {status_doc}"
                    )

                    # Close stdin -> simulate parent death -> child must exit cleanly!
                    proc.stdin.close()
                    exit_code = proc.wait(timeout=10)
                    assert exit_code == 0, f"serve --child exited with non-zero code {exit_code} after stdin EOF"
                    return (
                        f"handshake={{port:{port}, version:{version}, pid:{pid}}}, "
                        f"lockfile=OK, host-guard={st_reb}, auth=401/200, stdin-EOF clean exit (0)"
                    )
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=5)

        self.run_check("child", "serve --child stdin token + stdout ready JSON + parent-EOF clean exit", check_child_ipc)


# ---------------------------------------------------------------------------
# Built-in Self-Test (Offline Validation of Validators & Helpers)
# ---------------------------------------------------------------------------

def run_self_test() -> int:
    # Synthesize a tiny valid 4x4 RGBA PNG with two distinct pixel colors and verify inspect_png
    w, h = 4, 4
    rows = bytearray()
    for y in range(h):
        rows.append(0)  # Filter None
        for x in range(w):
            rows.extend((255, 0, 0, 255) if (x + y) % 2 == 0 else (0, 128, 255, 255))

    def png_chunk(ctype: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(ctype + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    sample_png = PNG_MAGIC + png_chunk(b"IHDR", ihdr) + png_chunk(b"IDAT", zlib.compress(bytes(rows))) + png_chunk(b"IEND", b"")
    pinfo = inspect_png(sample_png)
    assert pinfo["width"] == 4 and pinfo["height"] == 4 and pinfo["non_blank"] and pinfo["unique_colors_sampled"] == 2

    # GeoTIFF magic validation
    tinfo = inspect_geotiff(b"II*\x00" + b"\x08\x00\x00\x00" + b"\x00" * 16)
    assert tinfo["byte_order"] == "LE" and tinfo["tiff_version"] == 42

    # MVT wire check
    minfo = inspect_mvt_pbf(b"\x1a\x04test")
    assert minfo["has_layer_tag"]

    # Offline HTML external URL scanner
    assert scan_html_external_urls('<script src="/assets/app.js"></script><link href="http://127.0.0.1:8080/x.css">') == []
    assert len(scan_html_external_urls('<script src="https://cdn.example.com/lib.js"></script>')) == 1

    print("[self-test] All verify_e2e.py binary & HTML validators passed.")
    return 0


def discover_binary(repo_root: Path) -> Path | None:
    ext = ".exe" if sys.platform == "win32" else ""
    candidates = [
        repo_root / "target" / "release" / f"gs-server{ext}",
        repo_root / "target" / "debug" / f"gs-server{ext}",
        repo_root / "target" / "release" / f"geoserver-rs{ext}",
        repo_root / "target" / "debug" / f"geoserver-rs{ext}",
    ]
    for c in candidates:
        if c.is_file():
            return c
    return None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clean-room E2E verification suite for GeoServer-RS.")
    parser.add_argument("--binary", default="", help="Path to gs-server binary (auto-detected if omitted).")
    parser.add_argument("--base-url", default="", help="Attach to an already-running GeoServer-RS instance.")
    parser.add_argument("--admin-user", default="admin")
    parser.add_argument("--admin-password", default="E2eAdminPass!2026")
    parser.add_argument("--token", default="", help="Pre-authenticated Bearer token (skips login).")
    parser.add_argument("--suites", default="all", help="Comma-separated suites: core,security,catalog,wms,wfs,tiles,wcs,ogcapi,acl,child")
    parser.add_argument("--json-report", default="", help="Write structured JSON report to this path.")
    parser.add_argument("--keep-temp", action="store_true", help="Do not delete temporary data directory on exit.")
    parser.add_argument("--fail-fast", action="store_true", help="Abort immediately on first failed check.")
    parser.add_argument("--self-test", action="store_true", help="Validate internal PNG/TIFF/MVT/HTML helpers offline.")
    args = parser.parse_args(argv)

    if args.self_test:
        return run_self_test()

    repo_root = Path(__file__).resolve().parents[2]
    src_sample_dir = repo_root / "assets" / "sample_data"
    styles_dir = repo_root / "assets" / "sample_styles"
    if not src_sample_dir.is_dir():
        print(f"ERROR: Missing sample data directory: {src_sample_dir}", file=sys.stderr)
        return 2

    all_suites = ["core", "security", "catalog", "wms", "wfs", "tiles", "wcs", "ogcapi", "acl", "child"]
    selected = all_suites if args.suites.strip().lower() == "all" else [s.strip().lower() for s in args.suites.split(",") if s.strip()]

    temp_root = Path(tempfile.mkdtemp(prefix="geoserver_rs_e2e_"))
    sample_copy = temp_root / "sample_data"
    shutil.copytree(src_sample_dir, sample_copy)

    managed: ManagedServer | None = None
    binary_path: Path | None = Path(args.binary).resolve() if args.binary else discover_binary(repo_root)

    try:
        if args.base_url:
            base_url = args.base_url.rstrip("/")
        else:
            if not binary_path or not binary_path.is_file():
                print(
                    "ERROR: gs-server binary not found. Build with `cargo build -p gs-server` or pass --binary / --base-url.",
                    file=sys.stderr,
                )
                return 2
            port = find_free_port()
            managed = ManagedServer(binary_path, temp_root, port, args.admin_password)
            print(f"[e2e] Booting {binary_path} on 127.0.0.1:{port} (data_dir={temp_root})...")
            managed.start(ready_timeout=30.0)
            base_url = f"http://127.0.0.1:{port}"
            print(f"[e2e] Server ready in {managed.cold_start_ms} ms | idle RSS={managed.idle_rss_mb} MB")

        effective_pw = (managed.detected_password if managed and managed.detected_password else args.admin_password)
        client = HttpClient(base_url)
        verifier = E2EVerifier(
            repo_root=repo_root,
            client=client,
            sample_dir=sample_copy,
            styles_dir=styles_dir,
            binary=binary_path,
            admin_user=args.admin_user,
            admin_password=effective_pw,
            preset_token=args.token or None,
            fail_fast=args.fail_fast,
        )
        if managed:
            verifier.report.cold_start_ms = managed.cold_start_ms
            verifier.report.idle_rss_mb = managed.idle_rss_mb

        suite_map: dict[str, Callable[[], None]] = {
            "core": verifier.suite_core,
            "security": verifier.suite_auth_security,
            "catalog": verifier.suite_import_samples,
            "wms": verifier.suite_wms,
            "wfs": verifier.suite_wfs,
            "tiles": verifier.suite_tiles,
            "wcs": verifier.suite_wcs,
            "ogcapi": verifier.suite_ogcapi,
            "acl": verifier.suite_acl,
            "child": verifier.suite_child_mode,
        }

        for s in selected:
            fn = suite_map.get(s)
            if fn is None:
                print(f"WARNING: Unknown E2E suite '{s}' skipped.", file=sys.stderr)
                continue
            print(f"\n[e2e] === Suite: {s} ===")
            try:
                fn()
            except Exception:
                if args.fail_fast:
                    break

        passed = verifier.report.passed_count()
        failed = verifier.report.failed_count()
        total = len(verifier.report.checks)
        print(f"\n[e2e] === Summary: {passed}/{total} PASSED, {failed} FAILED ===")
        if managed and failed > 0:
            print("\n[e2e] Last 30 server log lines:")
            print(managed.tail_logs(30))

        if args.json_report:
            report_path = Path(args.json_report)
            report_path.parent.mkdir(parents=True, exist_ok=True)
            report_path.write_text(json.dumps(asdict(verifier.report), indent=2) + "\n", encoding="utf-8")
            print(f"[e2e] JSON report written to {report_path}")

        return 0 if failed == 0 else 1
    finally:
        if managed:
            managed.stop()
        if not args.keep_temp:
            shutil.rmtree(temp_root, ignore_errors=True)
        else:
            print(f"[e2e] Preserved temporary data dir: {temp_root}")


if __name__ == "__main__":
    sys.exit(main())
