#!/usr/bin/env python3
"""Deterministic clean-room generator for GeoServer-RS offline EPSG CRS registry.

Outputs `assets/crs/epsg_registry.json` using mathematical geodetic definitions
(WGS84, CRS:84, Web Mercator & variants, World Equidistant Cylindrical,
CGCS2000 Geographic & ALL 6-degree/3-degree Gauss-Kruger zones 4490-4554,
Beijing 1954 Geographic & ALL 6-degree/3-degree Gauss-Kruger zones,
Xian 1980 Geographic & ALL 6-degree/3-degree Gauss-Kruger zones,
NAD83, ETRS89, British National Grid, regional European/Polar/US CRSs,
and ALL 120 WGS84 UTM North/South zones 32601-32660 / 32701-32760).

No external files or network access required to generate.
Run with `--verify` (when `pyproj` is installed locally) to cross-check
every generated entry against the PROJ/EPSG geodetic parameter database.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any


def _entry(
    code: str,
    name: str,
    proj4: str,
    axis_order: str,
    unit: str,
    area_bbox: list[float],
    is_geographic: bool,
) -> dict[str, Any]:
    assert axis_order in ("EN", "NE"), f"Invalid axis_order for {code}: {axis_order}"
    assert unit in ("degree", "metre"), f"Invalid unit for {code}: {unit}"
    assert len(area_bbox) == 4, f"Invalid bbox length for {code}"
    minx, miny, maxx, maxy = area_bbox
    assert -180.0 <= minx < maxx <= 180.0, f"Invalid lon bbox for {code}: {area_bbox}"
    assert -90.0 <= miny < maxy <= 90.0, f"Invalid lat bbox for {code}: {area_bbox}"
    return {
        "code": code,
        "name": name,
        "proj4": proj4,
        "axis_order": axis_order,
        "unit": unit,
        "area_bbox": [round(v, 4) for v in area_bbox],
        "is_geographic": is_geographic,
    }


def _china_6deg_bbox(cm: int) -> list[float]:
    west = max(73.62, float(cm - 3))
    east = min(134.77, float(cm + 3))
    return [west, 16.7, east, 53.56]


def _china_3deg_bbox(cm: int) -> list[float]:
    west = max(73.62, float(cm - 1.5))
    east = min(134.77, float(cm + 1.5))
    return [west, 16.7, east, 53.56]


def build_registry_entries() -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []

    # 1. Core global & Web Mercator variants
    entries.extend(
        [
            _entry(
                "EPSG:4326",
                "WGS 84",
                "+proj=longlat +datum=WGS84 +no_defs",
                "NE",
                "degree",
                [-180.0, -90.0, 180.0, 90.0],
                True,
            ),
            _entry(
                "CRS:84",
                "WGS 84 (CRS:84 longitude-latitude)",
                "+proj=longlat +datum=WGS84 +no_defs",
                "EN",
                "degree",
                [-180.0, -90.0, 180.0, 90.0],
                True,
            ),
            _entry(
                "OGC:CRS84",
                "WGS 84 (OGC CRS84 longitude-latitude)",
                "+proj=longlat +datum=WGS84 +no_defs",
                "EN",
                "degree",
                [-180.0, -90.0, 180.0, 90.0],
                True,
            ),
            _entry(
                "EPSG:3857",
                "WGS 84 / Pseudo-Mercator",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
                "EN",
                "metre",
                [-180.0, -85.06, 180.0, 85.06],
                False,
            ),
            _entry(
                "EPSG:900913",
                "Google Maps Global Mercator (legacy Web Mercator)",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
                "EN",
                "metre",
                [-180.0, -85.06, 180.0, 85.06],
                False,
            ),
            _entry(
                "EPSG:3785",
                "Popular Visualisation CRS / Mercator (deprecated Web Mercator)",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
                "EN",
                "metre",
                [-180.0, -85.06, 180.0, 85.06],
                False,
            ),
            _entry(
                "EPSG:102100",
                "WGS 84 / Web Mercator Auxiliary Sphere (ESRI alias)",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs",
                "EN",
                "metre",
                [-180.0, -85.06, 180.0, 85.06],
                False,
            ),
            _entry(
                "EPSG:3395",
                "WGS 84 / World Mercator",
                "+proj=merc +lon_0=0 +k=1 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [-180.0, -80.0, 180.0, 84.0],
                False,
            ),
            _entry(
                "EPSG:4087",
                "WGS 84 / World Equidistant Cylindrical",
                "+proj=eqc +lat_ts=0 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [-180.0, -90.0, 180.0, 90.0],
                False,
            ),
            _entry(
                "EPSG:4267",
                "NAD27",
                "+proj=longlat +ellps=clrk66 +towgs84=-8,160,176 +no_defs",
                "NE",
                "degree",
                [-172.54, 23.81, -47.74, 86.46],
                True,
            ),
            _entry(
                "EPSG:4269",
                "NAD83",
                "+proj=longlat +datum=NAD83 +no_defs",
                "NE",
                "degree",
                [-180.0, 14.92, -40.73, 86.45],
                True,
            ),
            _entry(
                "EPSG:4258",
                "ETRS89",
                "+proj=longlat +ellps=GRS80 +no_defs",
                "NE",
                "degree",
                [-16.1, 33.26, 38.01, 84.73],
                True,
            ),
            _entry(
                "EPSG:27700",
                "OSGB36 / British National Grid",
                "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 +ellps=airy +towgs84=446.448,-125.157,542.06,0.15,0.247,0.842,-20.489 +units=m +no_defs",
                "EN",
                "metre",
                [-9.01, 49.75, 2.01, 61.01],
                False,
            ),
            _entry(
                "EPSG:3035",
                "ETRS89-extended / LAEA Europe",
                "+proj=laea +lat_0=52 +lon_0=10 +x_0=4321000 +y_0=3210000 +ellps=GRS80 +units=m +no_defs",
                "NE",
                "metre",
                [-35.58, 24.6, 44.83, 84.73],
                False,
            ),
            _entry(
                "EPSG:2154",
                "RGF93 v1 / Lambert-93",
                "+proj=lcc +lat_0=46.5 +lon_0=3 +lat_1=49 +lat_2=44 +x_0=700000 +y_0=6600000 +ellps=GRS80 +units=m +no_defs",
                "EN",
                "metre",
                [-9.86, 41.15, 10.38, 51.56],
                False,
            ),
            _entry(
                "EPSG:25832",
                "ETRS89 / UTM zone 32N",
                "+proj=utm +zone=32 +ellps=GRS80 +units=m +no_defs",
                "EN",
                "metre",
                [6.0, 38.76, 12.0, 84.33],
                False,
            ),
            _entry(
                "EPSG:25833",
                "ETRS89 / UTM zone 33N",
                "+proj=utm +zone=33 +ellps=GRS80 +units=m +no_defs",
                "EN",
                "metre",
                [12.0, 34.76, 18.0, 84.51],
                False,
            ),
            _entry(
                "EPSG:5070",
                "NAD83 / Conus Albers",
                "+proj=aea +lat_0=23 +lon_0=-96 +lat_1=29.5 +lat_2=45.5 +x_0=0 +y_0=0 +datum=NAD83 +units=m +no_defs",
                "EN",
                "metre",
                [-124.79, 24.41, -66.91, 49.38],
                False,
            ),
            _entry(
                "EPSG:3413",
                "WGS 84 / NSIDC Sea Ice Polar Stereographic North",
                "+proj=stere +lat_0=90 +lat_ts=70 +lon_0=-45 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [-180.0, 60.0, 180.0, 90.0],
                False,
            ),
            _entry(
                "EPSG:3031",
                "WGS 84 / Antarctic Polar Stereographic",
                "+proj=stere +lat_0=-90 +lat_ts=-71 +lon_0=0 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [-180.0, -90.0, 180.0, -60.0],
                False,
            ),
        ]
    )

    # 2. CGCS2000 Geographic (4490) + ALL 6-degree (4491-4512) & 3-degree (4513-4554) GK zones
    entries.append(
        _entry(
            "EPSG:4490",
            "China Geodetic Coordinate System 2000",
            "+proj=longlat +ellps=GRS80 +no_defs",
            "NE",
            "degree",
            [73.62, 16.7, 134.77, 53.56],
            True,
        )
    )
    # 6-degree with zone number (4491-4501: zones 13..23)
    for idx, zone in enumerate(range(13, 24)):
        code = 4491 + idx
        cm = zone * 6 - 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"CGCS2000 / Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 +ellps=GRS80 +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 6-degree without zone number (4502-4512: CM 75E..135E)
    for idx, zone in enumerate(range(13, 24)):
        code = 4502 + idx
        cm = zone * 6 - 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"CGCS2000 / Gauss-Kruger CM {cm}E",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 3-degree with zone number (4513-4533: zones 25..45)
    for idx, zone in enumerate(range(25, 46)):
        code = 4513 + idx
        cm = zone * 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"CGCS2000 / 3-degree Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 +ellps=GRS80 +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )
    # 3-degree without zone number (4534-4554: CM 75E..135E)
    for idx, zone in enumerate(range(25, 46)):
        code = 4534 + idx
        cm = zone * 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"CGCS2000 / 3-degree Gauss-Kruger CM {cm}E",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )

    # 3. Beijing 1954 Geographic (4214) + ALL 6-degree & 3-degree GK zones
    entries.append(
        _entry(
            "EPSG:4214",
            "Beijing 1954",
            "+proj=longlat +ellps=krass +no_defs",
            "NE",
            "degree",
            [73.62, 16.7, 134.77, 53.56],
            True,
        )
    )
    # 6-degree with zone number (21413-21423: zones 13..23)
    for idx, zone in enumerate(range(13, 24)):
        code = 21413 + idx
        cm = zone * 6 - 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Beijing 1954 / Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 +ellps=krass +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 6-degree without zone number (21473-21483: 13N..23N)
    for idx, zone in enumerate(range(13, 24)):
        code = 21473 + idx
        cm = zone * 6 - 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Beijing 1954 / Gauss-Kruger {zone}N",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 +ellps=krass +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 3-degree with zone number (2401-2421: zones 25..45)
    for idx, zone in enumerate(range(25, 46)):
        code = 2401 + idx
        cm = zone * 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Beijing 1954 / 3-degree Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 +ellps=krass +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )
    # 3-degree without zone number (2422-2442: CM 75E..135E)
    for idx, zone in enumerate(range(25, 46)):
        code = 2422 + idx
        cm = zone * 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Beijing 1954 / 3-degree Gauss-Kruger CM {cm}E",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 +ellps=krass +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )

    # 4. Xian 1980 Geographic (4610) + ALL 6-degree & 3-degree GK zones
    # Explicit IAU 1976 ellipsoid parameters (+a=6378140 +rf=298.257) for universal proj4rs compatibility
    xian_ellps = "+a=6378140 +rf=298.257"
    entries.append(
        _entry(
            "EPSG:4610",
            "Xian 1980",
            f"+proj=longlat {xian_ellps} +no_defs",
            "NE",
            "degree",
            [73.62, 18.11, 134.77, 53.56],
            True,
        )
    )
    # 6-degree with zone number (2327-2337: zones 13..23)
    for idx, zone in enumerate(range(13, 24)):
        code = 2327 + idx
        cm = zone * 6 - 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Xian 1980 / Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 {xian_ellps} +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 6-degree without zone number (2338-2348: CM 75E..135E)
    for idx, zone in enumerate(range(13, 24)):
        code = 2338 + idx
        cm = zone * 6 - 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Xian 1980 / Gauss-Kruger CM {cm}E",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 {xian_ellps} +units=m +no_defs",
                "NE",
                "metre",
                _china_6deg_bbox(cm),
                False,
            )
        )
    # 3-degree with zone number (2349-2369: zones 25..45)
    for idx, zone in enumerate(range(25, 46)):
        code = 2349 + idx
        cm = zone * 3
        x0 = zone * 1_000_000 + 500_000
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Xian 1980 / 3-degree Gauss-Kruger zone {zone}",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0={x0} +y_0=0 {xian_ellps} +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )
    # 3-degree without zone number (2370-2390: CM 75E..135E)
    for idx, zone in enumerate(range(25, 46)):
        code = 2370 + idx
        cm = zone * 3
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"Xian 1980 / 3-degree Gauss-Kruger CM {cm}E",
                f"+proj=tmerc +lat_0=0 +lon_0={cm} +k=1 +x_0=500000 +y_0=0 {xian_ellps} +units=m +no_defs",
                "NE",
                "metre",
                _china_3deg_bbox(cm),
                False,
            )
        )

    # 5. ALL 60 WGS 84 / UTM North zones (32601-32660)
    for zone in range(1, 61):
        code = 32600 + zone
        west = float((zone - 1) * 6 - 180)
        east = float(zone * 6 - 180)
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"WGS 84 / UTM zone {zone}N",
                f"+proj=utm +zone={zone} +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [west, 0.0, east, 84.0],
                False,
            )
        )

    # 6. ALL 60 WGS 84 / UTM South zones (32701-32760)
    for zone in range(1, 61):
        code = 32700 + zone
        west = float((zone - 1) * 6 - 180)
        east = float(zone * 6 - 180)
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"WGS 84 / UTM zone {zone}S",
                f"+proj=utm +zone={zone} +south +datum=WGS84 +units=m +no_defs",
                "EN",
                "metre",
                [west, -80.0, east, 0.0],
                False,
            )
        )

    # 6. NAD27 / UTM North zones 1N-22N (26701-26722, Clarke 1866 + EPSG:1173 CONUS 3-param Helmert)
    for zone in range(1, 23):
        code = 26700 + zone
        west = float((zone - 1) * 6 - 180)
        east = float(zone * 6 - 180)
        entries.append(
            _entry(
                f"EPSG:{code}",
                f"NAD27 / UTM zone {zone}N",
                f"+proj=utm +zone={zone} +ellps=clrk66 +towgs84=-8,160,176 +units=m +no_defs",
                "EN",
                "metre",
                [west, 14.0, east, 84.0],
                False,
            )
        )

    return entries


def verify_with_pyproj(entries: list[dict[str, Any]]) -> None:
    import math
    import warnings
    import pyproj

    warnings.filterwarnings("ignore")
    alias_skip = {"CRS:84", "OGC:CRS84", "EPSG:900913", "EPSG:102100"}
    checked = 0
    for item in entries:
        code = item["code"]
        p4_crs = pyproj.CRS.from_proj4(item["proj4"])
        assert p4_crs.is_geographic == item["is_geographic"], f"geo mismatch on {code}"

        # Round-trip projection check at bbox center
        minx, miny, maxx, maxy = item["area_bbox"]
        cx = max(-179.0, min(179.0, (minx + maxx) / 2.0))
        cy = max(-80.0, min(80.0, (miny + maxy) / 2.0))
        wgs84 = pyproj.CRS.from_epsg(4326)
        tr_fwd = pyproj.Transformer.from_crs(wgs84, p4_crs, always_xy=True)
        tr_inv = pyproj.Transformer.from_crs(p4_crs, wgs84, always_xy=True)
        x, y = tr_fwd.transform(cx, cy)
        assert math.isfinite(x) and math.isfinite(y), f"non-finite forward proj for {code}"
        lon2, lat2 = tr_inv.transform(x, y)
        assert abs(lon2 - cx) < 1e-4 and abs(lat2 - cy) < 1e-4, (
            f"round-trip drift for {code}: ({cx},{cy}) -> ({lon2},{lat2})"
        )

        if code not in alias_skip and code.startswith("EPSG:"):
            epsg_num = int(code.split(":")[1])
            ref = pyproj.CRS.from_epsg(epsg_num)
            ref_axes = "".join(a.direction[0].upper() for a in ref.axis_info[:2])
            if ref_axes in ("EN", "NE"):
                assert item["axis_order"] == ref_axes, (
                    f"axis_order mismatch on {code}: got {item['axis_order']} vs EPSG {ref_axes}"
                )
            assert item["is_geographic"] == ref.is_geographic, f"is_geo mismatch on {code}"
            # Compare projected coordinates against official EPSG PROJ.4 parameters
            # (For Beijing 1954 & Xian 1980, China datum shifts are confidential and user-supplied per CRS-12,
            # so compare against ref.to_proj4(); for all WGS84/CGCS2000/ETRS89/NAD83/OSGB36 compare against full EPSG CRS)
            is_china_legacy = (
                epsg_num in (4214, 4610)
                or 21413 <= epsg_num <= 21423
                or 21473 <= epsg_num <= 21483
                or 2401 <= epsg_num <= 2442
                or 2327 <= epsg_num <= 2390
            )
            is_nad27 = epsg_num == 4267 or 26701 <= epsg_num <= 26722
            ref_target = pyproj.CRS.from_proj4(ref.to_proj4()) if is_china_legacy else ref
            tr_ref = pyproj.Transformer.from_crs(wgs84, ref_target, always_xy=True)
            rx, ry = tr_ref.transform(cx, cy)
            if is_nad27:
                tol = 1e-3 if item["is_geographic"] else 50.0
            else:
                tol = 5.0 if epsg_num == 27700 else (1e-3 if not item["is_geographic"] else 1e-6)
            assert abs(x - rx) < tol and abs(y - ry) < tol, (
                f"coord mismatch on {code}: ({x},{y}) vs ref ({rx},{ry})"
            )
            checked += 1

    print(f"Verified {len(entries)} entries ({checked} cross-checked against official EPSG DB): ALL PASS")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate offline EPSG CRS registry.")
    parser.add_argument(
        "--output",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "crs" / "epsg_registry.json",
        help="Output JSON path",
    )
    parser.add_argument("--verify", action="store_true", help="Cross-verify with local pyproj")
    args = parser.parse_args()

    entries = build_registry_entries()
    seen: set[str] = set()
    for e in entries:
        assert e["code"] not in seen, f"Duplicate CRS code: {e['code']}"
        seen.add(e["code"])

    payload = {
        "schema_version": "1.0",
        "generated_by": "assets/scripts/generate_epsg_registry.py",
        "license": "Apache-2.0 OR MIT",
        "source": "Clean-room mathematical geodetic parameters (IOGP EPSG / PROJ.4 compatible)",
        "count": len(entries),
        "entries": entries,
    }

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {len(entries)} CRS entries to {args.output} ({args.output.stat().st_size} bytes)")

    if args.verify:
        verify_with_pyproj(entries)


if __name__ == "__main__":
    main()
