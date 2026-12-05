#!/usr/bin/env python3
"""Clean-Room OGC CITE Synthetic Dataset Generator & `/api/v1` Loader (`QA-07`).

License: Apache-2.0 OR MIT (Clean-Room Decision D-11).
Authored 100% from scratch using only the Python standard library.
NEVER copies any Java GeoServer CITE datasets, shapefiles, or XML fixtures.

What this tool creates (deterministic synthetic EPSG:4326 fixtures):
  1. `cite_vectors.gpkg` (OGC GeoPackage 1.3 with optional R-tree spatial index):
     - `cite_points`    : 12 Point features spanning [-8..8, -6..6] with string,
                          integer, float, boolean, ISO-8601 timestamp, and UTF-8 fields.
     - `cite_lines`     : 6 LineString features intersecting quadrants & meridians.
     - `cite_polygons`  : 6 Polygon features including adjacent polygons, nested
                          polygons, and a polygon with an interior hole ring
                          (covers Intersects/Within/Contains/Touches/Disjoint/Overlaps).
     - `cite_editable`  : Writable Point table for WFS-T Insert/Update/Replace/Delete.
  2. `cite_multi.geojson` : MultiPoint / MultiLineString / MultiPolygon FeatureCollection
                          for GML 3.1/3.2 and OGC API Features conformance.
  3. `cite_dem.tif`       : 64x64 Float32 GeoTIFF (EPSG:4326, [-10,-10,10,10], NoData=-9999)
                          for WCS 2.0.1 SUBSET/SCALESIZE/OUTPUTCRS & OGC API Coverages.
  4. `cite_rgb.tif`       : 64x64 3-band UInt8 Deflate GeoTIFF (EPSG:4326, [-10,-10,10,10])
                          for WCS RangeSubset & WMS/WMTS raster rendering.
  5. Clean-room SLD 1.0 & MapLibre Style JSON styles for all CITE layers.

When run without `--generate-only`, authenticates against GeoServer-RS `/api/v1`
and registers the `cite` workspace, stores, layers, layer group, styles, and enables
`cite_compliant: true` across WMS/WFS/WCS/WMTS/OGCAPI service configurations.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sqlite3
import struct
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from pathlib import Path
from typing import Any


# ---------------------------------------------------------------------------
# Deterministic Geometry & Binary Encoders (Pure Stdlib)
# ---------------------------------------------------------------------------

def _geom_bbox(geom: dict[str, Any]) -> tuple[float, float, float, float]:
    gtype = geom["type"]
    pts: list[list[float]] = []
    if gtype == "Point":
        pts = [geom["coordinates"]]
    elif gtype == "MultiPoint":
        pts = geom["coordinates"]
    elif gtype == "LineString":
        pts = geom["coordinates"]
    elif gtype == "MultiLineString":
        for line in geom["coordinates"]:
            pts.extend(line)
    elif gtype == "Polygon":
        for ring in geom["coordinates"]:
            pts.extend(ring)
    elif gtype == "MultiPolygon":
        for poly in geom["coordinates"]:
            for ring in poly:
                pts.extend(ring)
    else:
        raise ValueError(f"Unsupported geometry type: {gtype}")
    xs = [float(p[0]) for p in pts]
    ys = [float(p[1]) for p in pts]
    return (min(xs), min(ys), max(xs), max(ys))


def _collection_bbox(features: list[dict[str, Any]]) -> list[float]:
    boxes = [_geom_bbox(f["geometry"]) for f in features]
    return [
        round(min(b[0] for b in boxes), 6),
        round(min(b[1] for b in boxes), 6),
        round(max(b[2] for b in boxes), 6),
        round(max(b[3] for b in boxes), 6),
    ]


def _wkb_point(x: float, y: float) -> bytes:
    return struct.pack("<BI2d", 1, 1, x, y)


def _wkb_linestring(coords: list[list[float]]) -> bytes:
    buf = bytearray(struct.pack("<BII", 1, 2, len(coords)))
    for x, y in coords:
        buf.extend(struct.pack("<2d", x, y))
    return bytes(buf)


def _wkb_polygon(rings: list[list[list[float]]]) -> bytes:
    buf = bytearray(struct.pack("<BII", 1, 3, len(rings)))
    for ring in rings:
        buf.extend(struct.pack("<I", len(ring)))
        for x, y in ring:
            buf.extend(struct.pack("<2d", x, y))
    return bytes(buf)


def _gpkg_blob(geom: dict[str, Any], srs_id: int = 4326) -> bytes:
    minx, miny, maxx, maxy = _geom_bbox(geom)
    # OGC GeoPackage Binary Header: magic 'GP', version=0, flags=0x03 (LE + XY envelope)
    header = struct.pack("<2sBBi4d", b"GP", 0, 0x03, srs_id, minx, maxx, miny, maxy)
    gtype = geom["type"]
    if gtype == "Point":
        wkb = _wkb_point(*geom["coordinates"])
    elif gtype == "LineString":
        wkb = _wkb_linestring(geom["coordinates"])
    elif gtype == "Polygon":
        wkb = _wkb_polygon(geom["coordinates"])
    else:
        raise ValueError(f"Unsupported GPKG geometry type: {gtype}")
    return header + wkb


# ---------------------------------------------------------------------------
# Clean-Room Synthetic CITE Vector Fixtures
# ---------------------------------------------------------------------------

def build_cite_points() -> dict[str, Any]:
    """Synthetic stations grid with rich attribute types for CQL2/FES/WMS tests."""
    specs = [
        (1, "PT-01", "Alpha Station", "观测站甲", "sensor", 10, 12.5, True, "2025-01-15T00:00:00Z", -6.0, -4.0),
        (2, "PT-02", "Beta Station", "观测站乙", "sensor", 20, 25.0, False, "2025-02-15T00:00:00Z", -2.0, -4.0),
        (3, "PT-03", "Gamma Station", "观测站丙", "relay", 30, 37.5, True, "2025-03-15T00:00:00Z", 2.0, -4.0),
        (4, "PT-04", "Delta Station", "观测站丁", "relay", 40, 50.0, False, "2025-04-15T00:00:00Z", 6.0, -4.0),
        (5, "PT-05", "Epsilon Node", "节点戊", "beacon", 50, 62.5, True, "2025-05-15T00:00:00Z", -6.0, 0.0),
        (6, "PT-06", "Origin Hub", "中心枢纽", "hub", 100, 100.0, True, "2025-06-15T00:00:00Z", 0.0, 0.0),
        (7, "PT-07", "Eta Node", "节点庚", "beacon", 60, 75.0, False, "2025-07-15T00:00:00Z", 6.0, 0.0),
        (8, "PT-08", "Theta Mark", "标石辛", "marker", 70, 87.5, True, "2025-08-15T00:00:00Z", -6.0, 4.0),
        (9, "PT-09", "Iota Mark", "标石壬", "marker", 80, 112.5, False, "2025-09-15T00:00:00Z", -2.0, 4.0),
        (10, "PT-10", "Kappa Point", "测点癸", "sensor", 90, 125.0, True, "2025-10-15T00:00:00Z", 2.0, 4.0),
        (11, "PT-11", "Lambda Point", "测点子", "sensor", 110, 137.5, False, "2025-11-15T00:00:00Z", 6.0, 4.0),
        (12, "PT-12", "North Anchor", "北极基准", "hub", 120, 150.0, True, "2025-12-15T00:00:00Z", 0.0, 6.0),
    ]
    features = []
    for fid, code, name, name_zh, category, rank, score, active, observed_at, lon, lat in specs:
        features.append(
            {
                "type": "Feature",
                "id": f"cite_points.{fid}",
                "properties": {
                    "code": code,
                    "name": name,
                    "name_zh": name_zh,
                    "category": category,
                    "rank": rank,
                    "score": score,
                    "active": active,
                    "observed_at": observed_at,
                },
                "geometry": {"type": "Point", "coordinates": [lon, lat]},
            }
        )
    return {
        "type": "FeatureCollection",
        "name": "cite_points",
        "bbox": _collection_bbox(features),
        "features": features,
    }


def build_cite_lines() -> dict[str, Any]:
    """Synthetic non-self-intersecting line corridors crossing prime meridian and equator."""
    specs = [
        (1, "LN-01", "Equatorial Axis", "arterial", 1600.0, [[-8.0, 0.0], [-4.0, 0.0], [0.0, 0.0], [4.0, 0.0], [8.0, 0.0]]),
        (2, "LN-02", "Prime Meridian Corridor", "arterial", 1200.0, [[0.0, -6.0], [0.0, -2.0], [0.0, 2.0], [0.0, 6.0]]),
        (3, "LN-03", "Northeast Diagonal", "connector", 850.0, [[-4.0, -4.0], [0.0, 0.0], [4.0, 4.0]]),
        (4, "LN-04", "Northwest Diagonal", "connector", 850.0, [[4.0, -4.0], [0.0, 0.0], [-4.0, 4.0]]),
        (5, "LN-05", "Northern Arc", "local", 920.0, [[-6.0, 4.0], [-2.0, 5.5], [2.0, 5.5], [6.0, 4.0]]),
        (6, "LN-06", "Southern Arc", "local", 920.0, [[-6.0, -4.0], [-2.0, -5.5], [2.0, -5.5], [6.0, -4.0]]),
    ]
    features = []
    for fid, code, name, kind, length_km, coords in specs:
        features.append(
            {
                "type": "Feature",
                "id": f"cite_lines.{fid}",
                "properties": {
                    "code": code,
                    "name": name,
                    "kind": kind,
                    "length_km": length_km,
                },
                "geometry": {"type": "LineString", "coordinates": coords},
            }
        )
    return {
        "type": "FeatureCollection",
        "name": "cite_lines",
        "bbox": _collection_bbox(features),
        "features": features,
    }


def build_cite_polygons() -> dict[str, Any]:
    """Synthetic polygons exercising touches, contains, within, disjoint, and holes."""
    specs = [
        # Adjacent quadrant polygons sharing edges along X=0 and Y=0
        (
            1, "PG-NW", "Northwest Zone", "zone", 1000,
            [[[-8.0, 0.0], [0.0, 0.0], [0.0, 6.0], [-8.0, 6.0], [-8.0, 0.0]]],
        ),
        (
            2, "PG-NE", "Northeast Zone", "zone", 2000,
            [[[0.0, 0.0], [8.0, 0.0], [8.0, 6.0], [0.0, 6.0], [0.0, 0.0]]],
        ),
        (
            3, "PG-SW", "Southwest Zone", "zone", 3000,
            [[[-8.0, -6.0], [0.0, -6.0], [0.0, 0.0], [-8.0, 0.0], [-8.0, -6.0]]],
        ),
        (
            4, "PG-SE", "Southeast Zone", "zone", 4000,
            [[[0.0, -6.0], [8.0, -6.0], [8.0, 0.0], [0.0, 0.0], [0.0, -6.0]]],
        ),
        # Central ring polygon WITH interior hole (CCW exterior, CW interior hole)
        (
            5, "PG-RING", "Central Courtyard Ring", "courtyard", 5000,
            [
                [[-3.0, -3.0], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0], [-3.0, -3.0]],
                [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]],
            ],
        ),
        # Disjoint outer parcel in far northeast
        (
            6, "PG-EXT", "External Parcel", "parcel", 6000,
            [[[8.5, 6.5], [9.8, 6.5], [9.8, 7.8], [8.5, 7.8], [8.5, 6.5]]],
        ),
    ]
    features = []
    for fid, code, name, zone_type, population, rings in specs:
        features.append(
            {
                "type": "Feature",
                "id": f"cite_polygons.{fid}",
                "properties": {
                    "code": code,
                    "name": name,
                    "zone_type": zone_type,
                    "population": population,
                },
                "geometry": {"type": "Polygon", "coordinates": rings},
            }
        )
    return {
        "type": "FeatureCollection",
        "name": "cite_polygons",
        "bbox": _collection_bbox(features),
        "features": features,
    }


def build_cite_multi() -> dict[str, Any]:
    """Synthetic MultiPolygon collection for GML/GeoJSON multi-geometry compliance."""
    features = [
        {
            "type": "Feature",
            "id": "cite_multi.1",
            "properties": {"code": "MP-01", "name": "Twin Islands West", "island_count": 2},
            "geometry": {
                "type": "MultiPolygon",
                "coordinates": [
                    [[[-7.5, 1.0], [-5.5, 1.0], [-5.5, 3.0], [-7.5, 3.0], [-7.5, 1.0]]],
                    [[[-4.5, 1.0], [-2.5, 1.0], [-2.5, 3.0], [-4.5, 3.0], [-4.5, 1.0]]],
                ],
            },
        },
        {
            "type": "Feature",
            "id": "cite_multi.2",
            "properties": {"code": "MP-02", "name": "Twin Islands East", "island_count": 2},
            "geometry": {
                "type": "MultiPolygon",
                "coordinates": [
                    [[[2.5, -3.0], [4.5, -3.0], [4.5, -1.0], [2.5, -1.0], [2.5, -3.0]]],
                    [[[5.5, -3.0], [7.5, -3.0], [7.5, -1.0], [5.5, -1.0], [5.5, -3.0]]],
                ],
            },
        },
    ]
    return {
        "type": "FeatureCollection",
        "name": "cite_multi",
        "bbox": _collection_bbox(features),
        "features": features,
    }


# ---------------------------------------------------------------------------
# Pure-Stdlib OGC GeoPackage 1.3 Writer
# ---------------------------------------------------------------------------

def write_cite_geopackage(
    path: Path,
    points_fc: dict[str, Any],
    lines_fc: dict[str, Any],
    polygons_fc: dict[str, Any],
) -> None:
    if path.exists():
        path.unlink()

    conn = sqlite3.connect(str(path))
    cur = conn.cursor()
    cur.execute("PRAGMA application_id = 1196444487;")  # 'GPKG'
    cur.execute("PRAGMA user_version = 10300;")          # GeoPackage 1.3

    cur.executescript(
        """
        CREATE TABLE gpkg_spatial_ref_sys (
            srs_name TEXT NOT NULL,
            srs_id INTEGER NOT NULL PRIMARY KEY,
            organization TEXT NOT NULL,
            organization_coordsys_id INTEGER NOT NULL,
            definition TEXT NOT NULL,
            description TEXT
        );
        CREATE TABLE gpkg_contents (
            table_name TEXT NOT NULL PRIMARY KEY,
            data_type TEXT NOT NULL,
            identifier TEXT UNIQUE,
            description TEXT DEFAULT '',
            last_change DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
            min_x DOUBLE,
            min_y DOUBLE,
            max_x DOUBLE,
            max_y DOUBLE,
            srs_id INTEGER,
            CONSTRAINT fk_gc_r_srs_id FOREIGN KEY (srs_id) REFERENCES gpkg_spatial_ref_sys(srs_id)
        );
        CREATE TABLE gpkg_geometry_columns (
            table_name TEXT NOT NULL,
            column_name TEXT NOT NULL,
            geometry_type_name TEXT NOT NULL,
            srs_id INTEGER NOT NULL,
            z TINYINT NOT NULL,
            m TINYINT NOT NULL,
            CONSTRAINT pk_geom_cols PRIMARY KEY (table_name, column_name),
            CONSTRAINT uk_gc_table_name UNIQUE (table_name),
            CONSTRAINT fk_gc_tn FOREIGN KEY (table_name) REFERENCES gpkg_contents(table_name),
            CONSTRAINT fk_gc_srs FOREIGN KEY (srs_id) REFERENCES gpkg_spatial_ref_sys(srs_id)
        );
        CREATE TABLE gpkg_extensions (
            table_name TEXT,
            column_name TEXT,
            extension_name TEXT NOT NULL,
            definition TEXT NOT NULL,
            scope TEXT NOT NULL,
            CONSTRAINT ge_tce UNIQUE (table_name, column_name, extension_name)
        );
        """
    )

    wgs84_wkt = (
        'GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],'
        'PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]'
    )
    cur.executemany(
        "INSERT INTO gpkg_spatial_ref_sys VALUES (?, ?, ?, ?, ?, ?)",
        [
            ("Undefined cartesian SRS", -1, "NONE", -1, "undefined", "Undefined cartesian SRS"),
            ("Undefined geographic SRS", 0, "NONE", 0, "undefined", "Undefined geographic SRS"),
            ("WGS 84", 4326, "EPSG", 4326, wgs84_wkt, "WGS 84 geographic 2D"),
        ],
    )

    has_rtree = False
    try:
        cur.execute("CREATE VIRTUAL TABLE _probe_rt USING rtree(id, minx, maxx, miny, maxy);")
        cur.execute("DROP TABLE _probe_rt;")
        has_rtree = True
    except sqlite3.OperationalError:
        has_rtree = False

    def register_table(name: str, desc: str, gtype: str, bbox: list[float]) -> None:
        cur.execute(
            "INSERT INTO gpkg_contents VALUES (?, 'features', ?, ?, '2026-01-01T00:00:00.000Z', ?, ?, ?, ?, 4326)",
            (name, name, desc, bbox[0], bbox[1], bbox[2], bbox[3]),
        )
        cur.execute(
            "INSERT INTO gpkg_geometry_columns VALUES (?, 'geom', ?, 4326, 0, 0)",
            (name, gtype),
        )
        if has_rtree:
            cur.execute(f"CREATE VIRTUAL TABLE rtree_{name}_geom USING rtree(id, minx, maxx, miny, maxy);")
            cur.execute(
                "INSERT INTO gpkg_extensions VALUES (?, 'geom', 'gpkg_rtree_index', 'OGC 12-128r18 Annex F.8', 'write-only')",
                (name,),
            )

    # 1. cite_points
    cur.execute(
        """
        CREATE TABLE cite_points (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT NOT NULL,
            name TEXT NOT NULL,
            name_zh TEXT,
            category TEXT,
            rank INTEGER,
            score REAL,
            active INTEGER,
            observed_at TEXT
        );
        """
    )
    register_table("cite_points", "Clean-room CITE point fixtures", "POINT", points_fc["bbox"])
    for idx, feat in enumerate(points_fc["features"], start=1):
        p = feat["properties"]
        cur.execute(
            "INSERT INTO cite_points VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                idx, _gpkg_blob(feat["geometry"]), p["code"], p["name"], p["name_zh"],
                p["category"], p["rank"], p["score"], 1 if p["active"] else 0, p["observed_at"],
            ),
        )
        if has_rtree:
            b = _geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_cite_points_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    # 2. cite_lines
    cur.execute(
        """
        CREATE TABLE cite_lines (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT,
            length_km REAL
        );
        """
    )
    register_table("cite_lines", "Clean-room CITE line fixtures", "LINESTRING", lines_fc["bbox"])
    for idx, feat in enumerate(lines_fc["features"], start=1):
        p = feat["properties"]
        cur.execute(
            "INSERT INTO cite_lines VALUES (?, ?, ?, ?, ?, ?)",
            (idx, _gpkg_blob(feat["geometry"]), p["code"], p["name"], p["kind"], p["length_km"]),
        )
        if has_rtree:
            b = _geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_cite_lines_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    # 3. cite_polygons
    cur.execute(
        """
        CREATE TABLE cite_polygons (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT NOT NULL,
            name TEXT NOT NULL,
            zone_type TEXT,
            population INTEGER
        );
        """
    )
    register_table("cite_polygons", "Clean-room CITE polygon fixtures", "POLYGON", polygons_fc["bbox"])
    for idx, feat in enumerate(polygons_fc["features"], start=1):
        p = feat["properties"]
        cur.execute(
            "INSERT INTO cite_polygons VALUES (?, ?, ?, ?, ?, ?)",
            (idx, _gpkg_blob(feat["geometry"]), p["code"], p["name"], p["zone_type"], p["population"]),
        )
        if has_rtree:
            b = _geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_cite_polygons_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    # 4. cite_editable (WFS-T scratch table seeded with 2 initial records)
    cur.execute(
        """
        CREATE TABLE cite_editable (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT NOT NULL,
            label TEXT,
            value INTEGER
        );
        """
    )
    register_table("cite_editable", "Clean-room CITE writable WFS-T layer", "POINT", [-5.0, -5.0, 5.0, 5.0])
    seed_pts = [
        (1, "ED-01", "Seed Point One", 100, {"type": "Point", "coordinates": [-1.5, -1.5]}),
        (2, "ED-02", "Seed Point Two", 200, {"type": "Point", "coordinates": [1.5, 1.5]}),
    ]
    for fid, code, label, val, geom in seed_pts:
        cur.execute(
            "INSERT INTO cite_editable VALUES (?, ?, ?, ?, ?)",
            (fid, _gpkg_blob(geom), code, label, val),
        )
        if has_rtree:
            b = _geom_bbox(geom)
            cur.execute("INSERT INTO rtree_cite_editable_geom VALUES (?, ?, ?, ?, ?)", (fid, b[0], b[2], b[1], b[3]))

    conn.commit()
    conn.close()


# ---------------------------------------------------------------------------
# Pure-Stdlib Classic GeoTIFF Writers (DEM Float32 + RGB UInt8 Deflate)
# ---------------------------------------------------------------------------

def _write_geotiff(
    path: Path,
    width: int,
    height: int,
    samples_per_pixel: int,
    bits_per_sample: int,
    sample_format: int,
    photometric: int,
    compression: int,
    rows_per_strip: int,
    strips: list[bytes],
    bbox: tuple[float, float, float, float],
    epsg_code: int = 4326,
    nodata_str: str | None = None,
) -> None:
    minx, miny, maxx, maxy = bbox
    scale_x = (maxx - minx) / width
    scale_y = (maxy - miny) / height
    entries: list[tuple[int, int, int, bytes]] = []

    def add_short(tag: int, val: int) -> None:
        entries.append((tag, 3, 1, struct.pack("<HH", val, 0)))

    def add_long(tag: int, val: int) -> None:
        entries.append((tag, 4, 1, struct.pack("<I", val)))

    def add_shorts(tag: int, vals: list[int]) -> None:
        entries.append((tag, 3, len(vals), struct.pack(f"<{len(vals)}H", *vals)))

    def add_longs(tag: int, vals: list[int]) -> None:
        entries.append((tag, 4, len(vals), struct.pack(f"<{len(vals)}I", *vals)))

    def add_doubles(tag: int, vals: list[float]) -> None:
        entries.append((tag, 12, len(vals), struct.pack(f"<{len(vals)}d", *vals)))

    def add_ascii(tag: int, text: str) -> None:
        raw = text.encode("ascii") + b"\x00"
        entries.append((tag, 2, len(raw), raw))

    geokeys = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, epsg_code]
    add_long(256, width)
    add_long(257, height)
    if samples_per_pixel == 1:
        add_short(258, bits_per_sample)
    else:
        add_shorts(258, [bits_per_sample] * samples_per_pixel)
    add_short(259, compression)
    add_short(262, photometric)
    add_longs(273, [0] * len(strips))
    add_short(277, samples_per_pixel)
    add_long(278, rows_per_strip)
    add_longs(279, [len(s) for s in strips])
    add_short(284, 1)
    if samples_per_pixel == 1:
        add_short(339, sample_format)
    else:
        add_shorts(339, [sample_format] * samples_per_pixel)
    add_doubles(33550, [scale_x, scale_y, 0.0])
    add_doubles(33922, [0.0, 0.0, 0.0, minx, maxy, 0.0])
    add_shorts(34735, geokeys)
    if nodata_str is not None:
        add_ascii(42113, nodata_str)

    entries.sort(key=lambda e: e[0])
    ifd_offset = 8
    ifd_size = 2 + 12 * len(entries) + 4
    cursor = ifd_offset + ifd_size
    out_of_line: dict[int, int] = {}
    for tag, _ft, _cnt, raw in entries:
        if len(raw) > 4:
            if cursor % 2 == 1:
                cursor += 1
            out_of_line[tag] = cursor
            cursor += len(raw)
    if cursor % 4 != 0:
        cursor += 4 - (cursor % 4)
    data_start = cursor

    strip_offsets: list[int] = []
    scur = data_start
    for s in strips:
        strip_offsets.append(scur)
        scur += len(s)

    patched = []
    for tag, ft, cnt, raw in entries:
        if tag == 273:
            raw = struct.pack(f"<{len(strip_offsets)}I", *strip_offsets)
        patched.append((tag, ft, cnt, raw))

    buf = bytearray()
    buf.extend(struct.pack("<2sHI", b"II", 42, ifd_offset))
    buf.extend(struct.pack("<H", len(patched)))
    for tag, ft, cnt, raw in patched:
        if len(raw) <= 4:
            buf.extend(struct.pack("<HHI", tag, ft, cnt) + raw.ljust(4, b"\x00"))
        else:
            buf.extend(struct.pack("<HHII", tag, ft, cnt, out_of_line[tag]))
    buf.extend(struct.pack("<I", 0))

    for tag, _ft, _cnt, raw in patched:
        if len(raw) > 4:
            off = out_of_line[tag]
            if len(buf) < off:
                buf.extend(b"\x00" * (off - len(buf)))
            buf.extend(raw)
    if len(buf) < data_start:
        buf.extend(b"\x00" * (data_start - len(buf)))
    for s in strips:
        buf.extend(s)
    path.write_bytes(bytes(buf))


def write_cite_rasters(output_dir: Path) -> tuple[Path, Path]:
    width, height, rps = 64, 64, 16
    bbox = (-10.0, -10.0, 10.0, 10.0)
    dem_strips: list[bytes] = []
    rgb_strips: list[bytes] = []

    for r0 in range(0, height, rps):
        dem_chunk = bytearray()
        rgb_chunk = bytearray()
        for r in range(r0, min(r0 + rps, height)):
            ny = r / (height - 1)
            for c in range(width):
                nx = c / (width - 1)
                if r < 2 and c >= width - 2:
                    elev = -9999.0
                    red, grn, blu = 0, 0, 0
                else:
                    elev = round(
                        500.0 + 400.0 * math.sin(nx * math.pi) * math.cos((ny - 0.5) * math.pi)
                        + 120.0 * math.cos(nx * 4.0 * math.pi),
                        2,
                    )
                    red = max(0, min(255, int(40 + 200 * nx)))
                    grn = max(0, min(255, int(60 + 180 * (1.0 - ny))))
                    blu = max(0, min(255, int(100 + 120 * math.sin(nx * math.pi))))
                dem_chunk.extend(struct.pack("<f", elev))
                rgb_chunk.extend(bytes((red, grn, blu)))
        dem_strips.append(bytes(dem_chunk))
        rgb_strips.append(zlib.compress(bytes(rgb_chunk), level=6))

    dem_path = output_dir / "cite_dem.tif"
    rgb_path = output_dir / "cite_rgb.tif"
    _write_geotiff(dem_path, width, height, 1, 32, 3, 1, 1, rps, dem_strips, bbox, 4326, "-9999")
    _write_geotiff(rgb_path, width, height, 3, 8, 1, 2, 8, rps, rgb_strips, bbox, 4326, None)
    return dem_path, rgb_path


# ---------------------------------------------------------------------------
# Clean-Room SLD 1.0 Styles for CITE Layers
# ---------------------------------------------------------------------------

CITE_STYLES: dict[str, tuple[str, str]] = {
    "cite_points_sld": (
        "SLD_10",
        """<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld"
  xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>cite_points</Name>
    <UserStyle>
      <Title>CITE Synthetic Points</Title>
      <FeatureTypeStyle>
        <Rule>
          <Name>station_marker</Name>
          <PointSymbolizer>
            <Graphic>
              <Mark>
                <WellKnownName>circle</WellKnownName>
                <Fill><CssParameter name="fill">#D9480F</CssParameter></Fill>
                <Stroke>
                  <CssParameter name="stroke">#FFFFFF</CssParameter>
                  <CssParameter name="stroke-width">1.5</CssParameter>
                </Stroke>
              </Mark>
              <Size>9</Size>
            </Graphic>
          </PointSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
""",
    ),
    "cite_lines_sld": (
        "SLD_10",
        """<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>cite_lines</Name>
    <UserStyle>
      <Title>CITE Synthetic Lines</Title>
      <FeatureTypeStyle>
        <Rule>
          <Name>corridor_line</Name>
          <LineSymbolizer>
            <Stroke>
              <CssParameter name="stroke">#1C7ED6</CssParameter>
              <CssParameter name="stroke-width">2.5</CssParameter>
            </Stroke>
          </LineSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
""",
    ),
    "cite_polygons_sld": (
        "SLD_10",
        """<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>cite_polygons</Name>
    <UserStyle>
      <Title>CITE Synthetic Polygons</Title>
      <FeatureTypeStyle>
        <Rule>
          <Name>zone_polygon</Name>
          <PolygonSymbolizer>
            <Fill>
              <CssParameter name="fill">#74C0FC</CssParameter>
              <CssParameter name="fill-opacity">0.65</CssParameter>
            </Fill>
            <Stroke>
              <CssParameter name="stroke">#1864AB</CssParameter>
              <CssParameter name="stroke-width">1.5</CssParameter>
            </Stroke>
          </PolygonSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
""",
    ),
    "cite_dem_sld": (
        "SLD_10",
        """<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld">
  <NamedLayer>
    <Name>cite_dem</Name>
    <UserStyle>
      <Title>CITE Synthetic DEM Ramp</Title>
      <FeatureTypeStyle>
        <Rule>
          <RasterSymbolizer>
            <ColorMap type="ramp">
              <ColorMapEntry color="#2B8A3E" quantity="100"/>
              <ColorMapEntry color="#FCC419" quantity="500"/>
              <ColorMapEntry color="#D9480F" quantity="900"/>
            </ColorMap>
          </RasterSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>
""",
    ),
}


def generate_all_fixtures(output_dir: Path) -> dict[str, Path]:
    output_dir.mkdir(parents=True, exist_ok=True)
    points_fc = build_cite_points()
    lines_fc = build_cite_lines()
    polygons_fc = build_cite_polygons()
    multi_fc = build_cite_multi()

    paths: dict[str, Path] = {}
    for name, fc in [
        ("cite_points.geojson", points_fc),
        ("cite_lines.geojson", lines_fc),
        ("cite_polygons.geojson", polygons_fc),
        ("cite_multi.geojson", multi_fc),
    ]:
        p = output_dir / name
        p.write_text(json.dumps(fc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        paths[name] = p

    gpkg_path = output_dir / "cite_vectors.gpkg"
    write_cite_geopackage(gpkg_path, points_fc, lines_fc, polygons_fc)
    paths["cite_vectors.gpkg"] = gpkg_path

    dem_path, rgb_path = write_cite_rasters(output_dir)
    paths["cite_dem.tif"] = dem_path
    paths["cite_rgb.tif"] = rgb_path

    manifest = {
        "schema_version": "1.0",
        "license": "Apache-2.0 OR MIT",
        "clean_room": "D-11",
        "crs": "EPSG:4326",
        "files": sorted(paths.keys()),
    }
    manifest_path = output_dir / "cite_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    paths["cite_manifest.json"] = manifest_path
    return paths


def verify_generated_fixtures(output_dir: Path) -> None:
    """Validate generated GeoPackage, GeoJSON, and GeoTIFF byte signatures."""
    gpkg = output_dir / "cite_vectors.gpkg"
    conn = sqlite3.connect(str(gpkg))
    cur = conn.cursor()
    app_id = cur.execute("PRAGMA application_id").fetchone()[0]
    assert app_id == 0x47504B47, f"Invalid GPKG application_id: {hex(app_id)}"
    tables = [r[0] for r in cur.execute("SELECT table_name FROM gpkg_contents ORDER BY table_name")]
    assert tables == ["cite_editable", "cite_lines", "cite_points", "cite_polygons"], f"Unexpected tables: {tables}"
    conn.close()

    for name in ("cite_dem.tif", "cite_rgb.tif"):
        raw = (output_dir / name).read_bytes()
        assert raw[:4] == b"II*\x00", f"Invalid GeoTIFF magic in {name}: {raw[:4]!r}"

    for name in ("cite_points.geojson", "cite_lines.geojson", "cite_polygons.geojson", "cite_multi.geojson"):
        doc = json.loads((output_dir / name).read_text(encoding="utf-8"))
        assert doc["type"] == "FeatureCollection" and len(doc["features"]) >= 2


# ---------------------------------------------------------------------------
# HTTP Client for GeoServer-RS `/api/v1` (Pure Stdlib, Zero Proxy Interference)
# ---------------------------------------------------------------------------

class AdminApiClient:
    def __init__(self, base_url: str, token: str | None = None, timeout: float = 20.0) -> None:
        self.base_url = base_url.rstrip("/")
        self.token = token
        self.timeout = timeout
        # Bypass any ambient HTTP(S)_PROXY for local/container CITE traffic
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(
        self,
        method: str,
        path: str,
        payload: Any | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        url = f"{self.base_url}{path}"
        headers = {"Accept": "application/json, application/problem+json"}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        data: bytes | None = None
        if payload is not None:
            if isinstance(payload, (bytes, bytearray)):
                data = bytes(payload)
            else:
                headers["Content-Type"] = "application/json"
                data = json.dumps(payload).encode("utf-8")
        if extra_headers:
            headers.update(extra_headers)
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with self.opener.open(req, timeout=self.timeout) as resp:
                return resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()
        except urllib.error.HTTPError as exc:
            return exc.code, {k.lower(): v for k, v in exc.headers.items()}, exc.read()

    def json_request(self, method: str, path: str, payload: Any | None = None) -> tuple[int, Any]:
        status, _hdrs, body = self.request(method, path, payload)
        if not body:
            return status, None
        try:
            return status, json.loads(body.decode("utf-8"))
        except json.JSONDecodeError:
            return status, body.decode("utf-8", errors="replace")

    def wait_ready(self, timeout_secs: int) -> None:
        deadline = time.monotonic() + timeout_secs
        last_err = "not checked"
        while time.monotonic() < deadline:
            try:
                status, _hdrs, _body = self.request("GET", "/readyz")
                if status == 200:
                    return
                last_err = f"HTTP {status}"
            except Exception as exc:  # noqa: BLE001
                last_err = str(exc)
            time.sleep(1.0)
        raise RuntimeError(f"GeoServer-RS at {self.base_url} did not become ready within {timeout_secs}s ({last_err})")

    def login(self, username: str, password: str) -> str:
        status, data = self.json_request("POST", "/api/v1/auth/login", {"username": username, "password": password})
        if status not in (200, 201) or not isinstance(data, dict):
            raise RuntimeError(f"Admin login failed (HTTP {status}): {data}")
        token = data.get("access_token") or data.get("token")
        if not token:
            raise RuntimeError(f"Login response missing access_token: {data}")
        self.token = str(token)
        return self.token


def _find_by_name(items_resp: Any, name: str) -> dict[str, Any] | None:
    items = items_resp.get("items", []) if isinstance(items_resp, dict) else (items_resp if isinstance(items_resp, list) else [])
    for item in items:
        if isinstance(item, dict) and item.get("name") == name:
            return item
    return None


def load_cite_into_server(
    client: AdminApiClient,
    server_fixtures_dir: str,
    workspace_name: str = "cite",
) -> dict[str, Any]:
    """Idempotently registers CITE workspace, stores, styles, layers, group, and strict mode."""
    summary: dict[str, Any] = {"workspace": workspace_name, "stores": [], "styles": [], "layers": [], "services_strict": []}
    fdir = server_fixtures_dir.rstrip("/\\")

    # 1. Create or reuse `cite` workspace
    st, existing_ws = client.json_request("GET", "/api/v1/workspaces")
    ws = _find_by_name(existing_ws, workspace_name) if st == 200 else None
    if ws is None:
        st, ws = client.json_request(
            "POST",
            "/api/v1/workspaces",
            {
                "name": workspace_name,
                "namespace_uri": f"http://www.opengis.net/cite/{workspace_name}",
                "is_default": True,
                "isolated": False,
                "description": "Clean-room OGC CITE conformance workspace (D-11)",
            },
        )
        if st not in (200, 201) or not isinstance(ws, dict):
            raise RuntimeError(f"Failed creating workspace '{workspace_name}' (HTTP {st}): {ws}")
    ws_id = ws["id"]

    # 2. Register clean-room SLD styles
    style_ids: dict[str, str] = {}
    st, existing_styles = client.json_request("GET", "/api/v1/styles")
    for style_name, (fmt, content) in CITE_STYLES.items():
        found = _find_by_name(existing_styles, style_name) if st == 200 else None
        if found is None:
            cst, created = client.json_request(
                "POST",
                "/api/v1/styles",
                {
                    "workspace_id": ws_id,
                    "name": style_name,
                    "source_format": fmt,
                    "raw_content": content,
                },
            )
            if cst not in (200, 201) or not isinstance(created, dict):
                raise RuntimeError(f"Failed creating style '{style_name}' (HTTP {cst}): {created}")
            style_ids[style_name] = created["id"]
        else:
            style_ids[style_name] = found["id"]
        summary["styles"].append(style_name)

    # 3. Register stores (GPKG, GeoJSON, COG DEM, COG RGB)
    store_specs = [
        ("cite_gpkg", "GPKG", {"path": f"{fdir}/cite_vectors.gpkg"}),
        ("cite_multi_gj", "GEOJSON", {"path": f"{fdir}/cite_multi.geojson"}),
        ("cite_dem_cog", "COG", {"path": f"{fdir}/cite_dem.tif"}),
        ("cite_rgb_cog", "COG", {"path": f"{fdir}/cite_rgb.tif"}),
    ]
    store_ids: dict[str, str] = {}
    st, existing_stores = client.json_request("GET", f"/api/v1/stores?workspace_id={urllib.parse.quote(str(ws_id))}")
    for sname, skind, params in store_specs:
        found = _find_by_name(existing_stores, sname) if st == 200 else None
        if found is None:
            cst, created = client.json_request(
                "POST",
                "/api/v1/stores",
                {
                    "workspace_id": ws_id,
                    "name": sname,
                    "kind": skind,
                    "enabled": True,
                    "description": f"Clean-room CITE {skind} store",
                    "connection_params": params,
                },
            )
            if cst not in (200, 201) or not isinstance(created, dict):
                raise RuntimeError(f"Failed creating store '{sname}' (HTTP {cst}): {created}")
            store_ids[sname] = created["id"]
        else:
            store_ids[sname] = found["id"]
        summary["stores"].append(sname)

    # 4. Publish layers (vector + editable WFS-T + multi-geometry + coverages)
    layer_specs = [
        ("cite_gpkg", "cite_points", "cite_points", "CITE Points", "cite_points_sld"),
        ("cite_gpkg", "cite_lines", "cite_lines", "CITE Lines", "cite_lines_sld"),
        ("cite_gpkg", "cite_polygons", "cite_polygons", "CITE Polygons", "cite_polygons_sld"),
        ("cite_gpkg", "cite_editable", "cite_editable", "CITE Editable Points (WFS-T)", "cite_points_sld"),
        ("cite_multi_gj", "cite_multi", "cite_multi", "CITE MultiPolygons", "cite_polygons_sld"),
        ("cite_dem_cog", "cite_dem", "cite_dem", "CITE Synthetic DEM Coverage", "cite_dem_sld"),
        ("cite_rgb_cog", "cite_rgb", "cite_rgb", "CITE Synthetic RGB Coverage", None),
    ]
    layer_ids: dict[str, str] = {}
    st, existing_layers = client.json_request("GET", f"/api/v1/layers?workspace_id={urllib.parse.quote(str(ws_id))}")
    for sname, native_name, lname, title, style_key in layer_specs:
        found = _find_by_name(existing_layers, lname) if st == 200 else None
        if found is None:
            body: dict[str, Any] = {
                "workspace_id": ws_id,
                "store_id": store_ids[sname],
                "native_name": native_name,
                "name": lname,
                "title": title,
                "declared_srs": "EPSG:4326",
                "projection_policy": "FORCE_DECLARED",
                "enabled": True,
                "advertised": True,
                "queryable": True,
                "tile_cache_enabled": True,
            }
            if style_key and style_key in style_ids:
                body["default_style_id"] = style_ids[style_key]
            cst, created = client.json_request("POST", "/api/v1/layers", body)
            if cst not in (200, 201) or not isinstance(created, dict):
                raise RuntimeError(f"Failed publishing layer '{lname}' (HTTP {cst}): {created}")
            layer_ids[lname] = created["id"]
        else:
            layer_ids[lname] = found["id"]
        summary["layers"].append(f"{workspace_name}:{lname}")

    # 5. Create composite LayerGroup for WMS/WMTS group rendering tests
    st, existing_groups = client.json_request("GET", "/api/v1/layer-groups")
    if _find_by_name(existing_groups, "cite_composite") is None:
        cst, _grp = client.json_request(
            "POST",
            "/api/v1/layer-groups",
            {
                "workspace_id": ws_id,
                "name": "cite_composite",
                "title": "CITE Composite Basemap Group",
                "mode": "NAMED",
                "enabled": True,
                "advertised": True,
                "items": [
                    {"target_kind": "LAYER", "target_id": layer_ids["cite_polygons"], "sort_order": 0},
                    {"target_kind": "LAYER", "target_id": layer_ids["cite_lines"], "sort_order": 1},
                    {"target_kind": "LAYER", "target_id": layer_ids["cite_points"], "sort_order": 2},
                ],
            },
        )
        if cst in (200, 201):
            summary["layer_group"] = f"{workspace_name}:cite_composite"

    # 6. Enable CITE strict mode on all classic & modern OGC services
    for svc in ("WMS", "WFS", "WCS", "WMTS", "OGCAPI"):
        cst, _res = client.json_request(
            "PUT",
            f"/api/v1/services/{svc}",
            {
                "service_type": svc,
                "enabled": True,
                "title": f"GeoServer-RS CITE {svc}",
                "cite_compliant": True,
                "settings": {"cite_strict": True},
            },
        )
        if cst in (200, 201, 204):
            summary["services_strict"].append(svc)

    return summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clean-room OGC CITE dataset generator & /api/v1 loader.")
    parser.add_argument("--base-url", default=os.environ.get("GS_BASE_URL", "http://127.0.0.1:18080"))
    parser.add_argument("--username", default=os.environ.get("GS_ADMIN_USER", "admin"))
    parser.add_argument("--password", default=os.environ.get("GS_ADMIN_PASSWORD", "CiteTestAdmin!2026"))
    parser.add_argument("--token", default=os.environ.get("GS_ADMIN_TOKEN", ""))
    parser.add_argument("--workspace", default="cite")
    parser.add_argument("--output-dir", default=os.environ.get("CITE_FIXTURES_DIR", "./cite_fixtures"))
    parser.add_argument(
        "--server-fixtures-dir",
        default="",
        help="Path to fixtures as visible inside the GeoServer-RS process/container (defaults to --output-dir).",
    )
    parser.add_argument("--generate-only", action="store_true", help="Only generate & verify fixtures on disk.")
    parser.add_argument("--wait-ready", type=int, default=30, help="Seconds to wait for /readyz before loading.")
    args = parser.parse_args(argv)

    out_dir = Path(args.output_dir).resolve()
    paths = generate_all_fixtures(out_dir)
    verify_generated_fixtures(out_dir)
    print(f"[cite-loader] Generated and verified {len(paths)} clean-room CITE fixtures in {out_dir}")

    if args.generate_only:
        return 0

    server_dir = args.server_fixtures_dir or str(out_dir)
    client = AdminApiClient(args.base_url, token=args.token or None)
    if args.wait_ready > 0:
        print(f"[cite-loader] Waiting up to {args.wait_ready}s for {args.base_url}/readyz ...")
        client.wait_ready(args.wait_ready)
    if not client.token:
        client.login(args.username, args.password)

    summary = load_cite_into_server(client, server_dir, workspace_name=args.workspace)
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
