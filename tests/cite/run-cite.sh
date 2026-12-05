#!/usr/bin/env bash
# ==============================================================================
# Clean-Room OGC TeamEngine CITE Conformance Runner for GeoServer-RS (POSIX/Bash)
# ==============================================================================
# License: Apache-2.0 OR MIT (Clean-Room Decision D-11 / QA-06 / QA-07)
#
# Usage:
#   bash tests/cite/run-cite.sh --suite wms13
#   bash tests/cite/run-cite.sh --suite all --build
# ==============================================================================

set -euo pipefail

unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy || true

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMPOSE_FILE="${SCRIPT_DIR}/docker-compose.cite.yml"
REPORTS_DIR="${SCRIPT_DIR}/reports"
SUITE="all"
DO_BUILD=0
KEEP_UP=0
READY_TIMEOUT=90

while [[ $# -gt 0 ]]; do
  case "$1" in
    --suite)
      SUITE="$2"
      shift 2
      ;;
    --build)
      DO_BUILD=1
      shift
      ;;
    --keep-up)
      KEEP_UP=1
      shift
      ;;
    --reports-dir)
      REPORTS_DIR="$2"
      shift 2
      ;;
    --timeout)
      READY_TIMEOUT="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--suite all|wms11|wms13|wfs11|wfs20|wmts10|wcs20|ogcapi-features10|ogcapi-tiles10] [--build] [--keep-up]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

mkdir -p "${REPORTS_DIR}"

if [[ -z "${GS_MASTER_KEY:-}" ]]; then
  export GS_MASTER_KEY="$(openssl rand -base64 32 2>/dev/null || python3 -c 'import os,base64;print(base64.b64encode(os.urandom(32)).decode())')"
fi
export GS_CITE_ADMIN_PASSWORD="${GS_CITE_ADMIN_PASSWORD:-CiteTestAdmin!2026}"
export GS_CITE_PORT="${GS_CITE_PORT:-18080}"

ALL_SUITES=(wms11 wms13 wfs11 wfs20 wmts10 wcs20 ogcapi-features10 ogcapi-tiles10)
if [[ "${SUITE}" == "all" ]]; then
  SELECTED=("${ALL_SUITES[@]}")
else
  SELECTED=("${SUITE}")
fi

suite_meta() {
  case "$1" in
    wms11)             echo "ets-wms11|18101|/teamengine/rest/suites/wms11/run|capabilities-url=http://geoserver-rs:8080/geoserver/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities" ;;
    wms13)             echo "ets-wms13|18102|/teamengine/rest/suites/wms13/run|capabilities-url=http://geoserver-rs:8080/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities" ;;
    wfs11)             echo "ets-wfs11|18103|/teamengine/rest/suites/wfs11/run|iut=http://geoserver-rs:8080/geoserver/wfs?SERVICE=WFS&VERSION=1.1.0&REQUEST=GetCapabilities" ;;
    wfs20)             echo "ets-wfs20|18104|/teamengine/rest/suites/wfs20/run|iut=http://geoserver-rs:8080/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities" ;;
    wmts10)            echo "ets-wmts10|18105|/teamengine/rest/suites/wmts10/run|iut=http://geoserver-rs:8080/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities" ;;
    wcs20)             echo "ets-wcs20|18106|/teamengine/rest/suites/wcs20/run|iut=http://geoserver-rs:8080/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities" ;;
    ogcapi-features10) echo "ets-ogcapi-features10|18107|/teamengine/rest/suites/ogcapi-features-1.0/run|iut=http://geoserver-rs:8080/geoserver/ogc/features/v1" ;;
    ogcapi-tiles10)    echo "ets-ogcapi-tiles10|18108|/teamengine/rest/suites/ogcapi-tiles-1.0/run|iut=http://geoserver-rs:8080/geoserver/ogc/tiles/v1" ;;
    *)
      echo "Unsupported CITE suite: $1" >&2
      return 1
      ;;
  esac
}

wait_http_ok() {
  local url="$1"
  local timeout="$2"
  local elapsed=0
  while (( elapsed < timeout )); do
    if curl -fsS --noproxy '*' "${url}" >/dev/null 2>&1; then
      return 0
    fi
    sleep 2
    elapsed=$((elapsed + 2))
  done
  echo "[cite] ERROR: timed out after ${timeout}s waiting for ${url}" >&2
  return 1
}

EXIT_CODE=0
cleanup() {
  if [[ ${EXIT_CODE} -ne 0 ]]; then
    docker logs gs-cite-sut > "${REPORTS_DIR}/geoserver-rs.log" 2>&1 || true
  fi
  if [[ ${KEEP_UP} -eq 0 ]]; then
    docker compose -f "${COMPOSE_FILE}" --profile all --profile loader down -v --remove-orphans >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

if [[ ${DO_BUILD} -eq 1 ]]; then
  echo "[cite] Building geoserver-rs:cite Docker image..."
  docker compose -f "${COMPOSE_FILE}" build geoserver-rs
fi

echo "[cite] Starting GeoServer-RS SUT container (CITE strict mode)..."
docker compose -f "${COMPOSE_FILE}" up -d geoserver-rs
wait_http_ok "http://127.0.0.1:${GS_CITE_PORT}/readyz" "${READY_TIMEOUT}"

echo "[cite] Loading clean-room synthetic CITE fixtures via /api/v1..."
docker compose -f "${COMPOSE_FILE}" --profile loader run --rm cite-loader

for s in "${SELECTED[@]}"; do
  IFS='|' read -r svc port ets_path query_param <<< "$(suite_meta "$s")"
  echo ""
  echo "[cite] === Running OGC TeamEngine Suite: ${s} ==="
  docker compose -f "${COMPOSE_FILE}" --profile "${s}" up -d "${svc}"
  wait_http_ok "http://127.0.0.1:${port}/teamengine/" "${READY_TIMEOUT}"

  report_file="${REPORTS_DIR}/${s}-earl.xml"
  if curl -fsS --noproxy '*' \
      -H "Accept: application/rdf+xml" \
      --get "http://127.0.0.1:${port}${ets_path}" \
      --data-urlencode "${query_param}" \
      -o "${report_file}"; then
    if ! python3 - "${s}" "${report_file}" <<'PY'
import sys, xml.etree.ElementTree as ET
suite, path = sys.argv[1], sys.argv[2]
root = ET.parse(path).getroot()
txt = ET.tostring(root, encoding="unicode")
passed = txt.count("earl#passed")
failed = txt.count("earl#failed")
skipped = txt.count("earl#untested") + txt.count("earl#inapplicable")
print(f"[cite] {suite} => {'PASS' if failed == 0 else 'FAIL'} (passed={passed}, failed={failed}, skipped={skipped})")
sys.exit(1 if failed > 0 else 0)
PY
    then
      EXIT_CODE=1
    fi
  else
    echo "[cite] ERROR: TeamEngine HTTP invocation failed for ${s}" >&2
    EXIT_CODE=1
  fi

  if [[ ${KEEP_UP} -eq 0 ]]; then
    docker compose -f "${COMPOSE_FILE}" --profile "${s}" stop "${svc}" >/dev/null 2>&1 || true
  fi
done

exit "${EXIT_CODE}"
