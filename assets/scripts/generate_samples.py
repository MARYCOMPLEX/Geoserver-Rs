#!/usr/bin/env python3
"""Deterministic clean-room generator for GeoServer-RS offline basemap,
vector GeoJSON datasets, and binary GeoTIFF / GeoPackage / Shapefile / CSV fixtures.

Uses ONLY the Python standard library to generate every file cleanly from
mathematical and cartographic scratch (Clean-Room D-11).
Run with `--verify` to additionally validate generated GeoTIFF via `rasterio`,
GeoJSON topology via `shapely`, GeoPackage via `sqlite3`, and Shapefile byte layout.
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import sqlite3
import struct
import zlib
from pathlib import Path
from typing import Any


# ---------------------------------------------------------------------------
# Geometry winding & bbox helpers
# ---------------------------------------------------------------------------

def ring_signed_area(ring: list[list[float]]) -> float:
    """Shoelace signed area: positive = CCW (RFC 7946 exterior), negative = CW (Shapefile exterior)."""
    area = 0.0
    for i in range(len(ring) - 1):
        x1, y1 = ring[i]
        x2, y2 = ring[i + 1]
        area += (x1 * y2) - (x2 * y1)
    return 0.5 * area


def ensure_closed_ccw(coords: list[list[float]]) -> list[list[float]]:
    ring = [[round(float(x), 4), round(float(y), 4)] for x, y in coords]
    if ring[0] != ring[-1]:
        ring.append(list(ring[0]))
    if ring_signed_area(ring) < 0:
        ring.reverse()
    return ring


def ensure_closed_cw(coords: list[list[float]]) -> list[list[float]]:
    ring = [[round(float(x), 4), round(float(y), 4)] for x, y in coords]
    if ring[0] != ring[-1]:
        ring.append(list(ring[0]))
    if ring_signed_area(ring) > 0:
        ring.reverse()
    return ring


def geom_bbox(geom: dict[str, Any]) -> tuple[float, float, float, float]:
    gtype = geom["type"]
    pts: list[list[float]] = []
    if gtype == "Point":
        pts = [geom["coordinates"]]
    elif gtype == "LineString":
        pts = geom["coordinates"]
    elif gtype == "Polygon":
        for ring in geom["coordinates"]:
            pts.extend(ring)
    elif gtype == "MultiPolygon":
        for poly in geom["coordinates"]:
            for ring in poly:
                pts.extend(ring)
    else:
        raise ValueError(f"Unsupported geometry type: {gtype}")
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    return (min(xs), min(ys), max(xs), max(ys))


def collection_bbox(features: list[dict[str, Any]]) -> list[float]:
    bxs = [geom_bbox(f["geometry"]) for f in features]
    return [
        round(min(b[0] for b in bxs), 4),
        round(min(b[1] for b in bxs), 4),
        round(max(b[2] for b in bxs), 4),
        round(max(b[3] for b in bxs), 4),
    ]


# ---------------------------------------------------------------------------
# 1. Clean-room World + China Simplified Basemap (`assets/basemap/world_outline.geojson`)
# ---------------------------------------------------------------------------

def build_world_outline() -> dict[str, Any]:
    # Clean simplified continental landmass polygons + China administrative outline
    # Authored from scratch using coarse geographic cardinal coordinates (non-self-intersecting).
    raw_regions: list[dict[str, Any]] = [
        {
            "id": "continent-asia",
            "name": "Asia",
            "name_zh": "亚洲",
            "continent": "Asia",
            "iso_a2": "AS",
            "category": "continent",
            "area_km2": 44579000,
            "population": 4750000000,
            "elevation": 950.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [26.0, 40.0], [36.0, 36.5], [35.0, 31.0], [43.5, 12.6],
                    [59.5, 22.5], [67.0, 24.8], [77.5, 8.1], [88.0, 21.8],
                    [98.0, 16.0], [103.8, 1.3], [109.2, 12.2], [108.0, 21.5],
                    [114.2, 22.3], [121.8, 31.2], [122.5, 37.5], [126.5, 35.0],
                    [129.5, 38.0], [135.0, 44.0], [142.0, 54.0], [160.0, 56.0],
                    [170.0, 66.0], [140.0, 72.5], [105.0, 77.0], [72.0, 72.0],
                    [60.0, 68.0], [58.0, 52.0], [49.0, 46.0], [40.0, 43.0],
                ]
            ],
        },
        {
            "id": "country-china",
            "name": "China",
            "name_zh": "中国",
            "continent": "Asia",
            "iso_a2": "CN",
            "category": "country",
            "area_km2": 9596961,
            "population": 1409670000,
            "elevation": 1840.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [73.8, 39.5], [78.5, 35.2], [85.0, 28.2], [92.0, 27.8],
                    [97.5, 28.2], [98.0, 24.0], [101.2, 21.5], [106.5, 22.0],
                    [109.8, 20.2], [114.2, 22.3], [118.2, 24.5], [121.9, 31.0],
                    [120.5, 35.8], [122.6, 37.4], [118.0, 39.0], [121.5, 39.0],
                    [124.2, 40.0], [130.5, 42.5], [134.8, 48.2], [127.0, 50.2],
                    [122.5, 53.4], [119.5, 49.5], [116.0, 45.0], [105.0, 42.0],
                    [96.0, 43.0], [87.5, 49.0], [80.0, 45.0], [75.0, 41.5],
                ],
                # Taiwan Island
                [[120.1, 22.0], [121.6, 22.6], [122.0, 25.2], [120.9, 24.8]],
                # Hainan Island
                [[108.7, 18.4], [110.5, 18.6], [111.0, 20.0], [109.2, 19.9]],
            ],
        },
        {
            "id": "continent-europe",
            "name": "Europe",
            "name_zh": "欧洲",
            "continent": "Europe",
            "iso_a2": "EU",
            "category": "continent",
            "area_km2": 10180000,
            "population": 742000000,
            "elevation": 340.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [-9.5, 37.0], [-5.5, 36.0], [3.5, 43.0], [10.0, 44.0],
                    [16.0, 38.0], [18.5, 40.5], [14.0, 45.5], [23.5, 37.5],
                    [28.5, 41.2], [38.0, 45.0], [50.0, 47.0], [59.0, 68.0],
                    [41.0, 68.5], [28.0, 71.0], [16.0, 68.5], [5.0, 60.5],
                    [8.5, 54.0], [2.0, 51.0], [-4.8, 48.2], [-9.2, 43.0],
                ],
                # Great Britain
                [[-5.5, 50.2], [1.7, 51.4], [-1.8, 55.8], [-3.2, 58.6], [-5.8, 57.5], [-4.8, 52.0]],
            ],
        },
        {
            "id": "continent-africa",
            "name": "Africa",
            "name_zh": "非洲",
            "continent": "Africa",
            "iso_a2": "AF",
            "category": "continent",
            "area_km2": 30370000,
            "population": 1460000000,
            "elevation": 750.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [-17.5, 14.7], [-12.0, 7.5], [-5.0, 4.8], [9.2, 4.0],
                    [12.0, -6.0], [14.5, -22.5], [18.5, -34.4], [28.0, -33.0],
                    [35.0, -24.0], [40.5, -11.0], [51.2, 11.8], [43.0, 12.5],
                    [34.5, 28.0], [32.3, 31.2], [20.0, 32.5], [10.5, 37.2],
                    [-5.8, 35.8], [-13.0, 27.5],
                ],
                # Madagascar
                [[44.0, -25.2], [47.2, -24.8], [49.8, -15.5], [49.2, -12.0], [44.2, -19.5]],
            ],
        },
        {
            "id": "continent-north-america",
            "name": "North America",
            "name_zh": "北美洲",
            "continent": "North America",
            "iso_a2": "NA",
            "category": "continent",
            "area_km2": 24709000,
            "population": 602000000,
            "elevation": 720.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [-166.0, 60.0], [-152.0, 59.5], [-136.0, 57.5], [-124.5, 48.0],
                    [-122.4, 37.8], [-117.1, 32.5], [-105.0, 20.0], [-83.0, 9.0],
                    [-78.0, 9.5], [-88.0, 21.5], [-97.0, 22.0], [-96.0, 29.0],
                    [-81.0, 25.2], [-75.5, 35.5], [-70.0, 42.0], [-60.0, 46.5],
                    [-55.5, 52.0], [-65.0, 60.0], [-82.0, 63.0], [-95.0, 69.0],
                    [-128.0, 70.5], [-156.5, 71.2], [-166.0, 66.0],
                ],
                # Greenland
                [[-44.0, 60.0], [-22.0, 70.0], [-18.0, 81.5], [-46.0, 83.0], [-70.0, 77.0], [-53.0, 66.0]],
            ],
        },
        {
            "id": "continent-south-america",
            "name": "South America",
            "name_zh": "南美洲",
            "continent": "South America",
            "iso_a2": "SA",
            "category": "continent",
            "area_km2": 17840000,
            "population": 439000000,
            "elevation": 590.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [-78.0, 9.0], [-80.5, -3.5], [-71.0, -18.0], [-73.5, -42.0],
                    [-68.0, -55.0], [-64.5, -42.0], [-53.5, -34.0], [-41.0, -22.5],
                    [-34.8, -7.5], [-49.0, 0.0], [-61.0, 10.5], [-71.5, 11.8],
                ]
            ],
        },
        {
            "id": "continent-oceania",
            "name": "Oceania",
            "name_zh": "大洋洲",
            "continent": "Oceania",
            "iso_a2": "OC",
            "category": "continent",
            "area_km2": 8525989,
            "population": 45000000,
            "elevation": 340.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                # Australia
                [
                    [114.0, -22.0], [115.0, -34.0], [129.0, -32.0], [140.5, -38.0],
                    [150.0, -37.5], [153.5, -28.0], [145.5, -16.0], [142.5, -11.0],
                    [136.5, -12.2], [129.0, -14.8], [122.0, -18.0],
                ],
                # New Zealand
                [[167.0, -46.0], [171.5, -44.5], [178.0, -37.5], [173.0, -35.0], [172.0, -41.5]],
            ],
        },
        {
            "id": "continent-antarctica",
            "name": "Antarctica",
            "name_zh": "南极洲",
            "continent": "Antarctica",
            "iso_a2": "AQ",
            "category": "continent",
            "area_km2": 14200000,
            "population": 4000,
            "elevation": 2300.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [
                    [-175.0, -78.0], [-110.0, -73.0], [-60.0, -64.0], [-20.0, -72.0],
                    [30.0, -70.0], [80.0, -68.0], [140.0, -67.0], [175.0, -72.0],
                    [175.0, -84.0], [0.0, -84.5], [-175.0, -84.0],
                ]
            ],
        },
        {
            "id": "island-japan",
            "name": "Japan Archipelago",
            "name_zh": "日本列岛",
            "continent": "Asia",
            "iso_a2": "JP",
            "category": "island",
            "area_km2": 377975,
            "population": 124000000,
            "elevation": 438.0,
            "timestamp": "2025-01-01T00:00:00Z",
            "rings": [
                [[130.5, 31.5], [135.5, 34.0], [140.8, 35.6], [141.8, 41.2], [139.5, 40.5], [136.5, 36.8], [130.0, 33.5]],
                [[140.2, 41.8], [145.5, 43.3], [144.2, 45.2], [141.3, 45.0]],
            ],
        },
    ]

    features: list[dict[str, Any]] = []
    for r in raw_regions:
        rings = [ensure_closed_ccw(ring) for ring in r["rings"]]
        geom: dict[str, Any] = (
            {"type": "Polygon", "coordinates": [rings[0]]}
            if len(rings) == 1
            else {"type": "MultiPolygon", "coordinates": [[ring] for ring in rings]}
        )
        features.append(
            {
                "type": "Feature",
                "id": r["id"],
                "properties": {
                    "code": r["iso_a2"],
                    "name": r["name"],
                    "name_zh": r["name_zh"],
                    "continent": r["continent"],
                    "category": r["category"],
                    "area_km2": r["area_km2"],
                    "population": r["population"],
                    "elevation": r["elevation"],
                    "timestamp": r["timestamp"],
                },
                "geometry": geom,
            }
        )

    return {
        "type": "FeatureCollection",
        "name": "world_outline",
        "bbox": collection_bbox(features),
        "features": features,
    }


# ---------------------------------------------------------------------------
# 2. Sample Chinese Provinces (`assets/sample_data/provinces.geojson`)
# ---------------------------------------------------------------------------

def build_provinces() -> dict[str, Any]:
    # 16 clean non-overlapping simplified polygonal administrative regions across China
    # Ideal for WMS choropleth, WFS GetFeature, CQL2 filtering, spatial ACL fences, and labeling.
    specs: list[dict[str, Any]] = [
        ("CN-BJ", "Beijing", "北京市", "Beijing", "北京", "North", "municipality", 21860000, 16410, 4376.1, 43.5, "public", "2025-06-01T00:00:00Z",
         [[115.4, 39.4], [117.5, 39.4], [117.5, 41.0], [115.4, 41.0]]),
        ("CN-TJ", "Tianjin", "天津市", "Tianjin", "天津", "North", "municipality", 13640000, 11966, 1673.7, 5.0, "public", "2025-06-01T00:00:00Z",
         [[117.5, 38.6], [118.1, 38.6], [118.1, 40.2], [117.5, 40.2]]),
        ("CN-HE", "Hebei", "河北省", "Shijiazhuang", "石家庄", "North", "province", 73930000, 188800, 4394.4, 210.0, "public", "2025-05-15T00:00:00Z",
         [[113.5, 36.2], [117.5, 36.2], [117.5, 39.4], [115.4, 39.4], [115.4, 41.0], [117.5, 41.0], [119.5, 40.2], [118.8, 42.2], [114.2, 41.8], [113.5, 39.0]]),
        ("CN-SX", "Shanxi", "山西省", "Taiyuan", "太原", "North", "province", 34660000, 156700, 2569.8, 1150.0, "public", "2025-05-15T00:00:00Z",
         [[110.3, 35.0], [113.5, 35.0], [113.5, 40.6], [110.8, 40.4], [110.3, 37.5]]),
        ("CN-SD", "Shandong", "山东省", "Jinan", "济南", "East", "province", 101230000, 157900, 9206.9, 120.0, "public", "2025-04-01T00:00:00Z",
         [[115.2, 34.6], [119.4, 34.8], [122.6, 37.4], [118.2, 38.2], [115.2, 36.2]]),
        ("CN-HA", "Henan", "河南省", "Zhengzhou", "郑州", "Central", "province", 98150000, 167000, 5913.2, 260.0, "public", "2025-07-01T00:00:00Z",
         [[110.4, 32.0], [115.2, 32.0], [115.2, 36.2], [113.5, 36.2], [113.5, 35.0], [110.4, 35.0]]),
        ("CN-SN", "Shaanxi", "陕西省", "Xi'an", "西安", "Northwest", "province", 39520000, 205600, 3378.6, 1120.0, "public", "2025-04-15T00:00:00Z",
         [[106.0, 32.0], [110.3, 32.0], [110.3, 39.5], [107.2, 38.8], [106.0, 35.0]]),
        ("CN-HB", "Hubei", "湖北省", "Wuhan", "武汉", "Central", "province", 58380000, 185900, 5580.4, 320.0, "public", "2025-07-01T00:00:00Z",
         [[108.6, 29.2], [115.8, 29.2], [115.8, 32.0], [108.6, 32.0]]),
        ("CN-JS", "Jiangsu", "江苏省", "Nanjing", "南京", "East", "province", 85260000, 107200, 12822.2, 18.0, "public", "2025-08-01T00:00:00Z",
         [[116.5, 31.0], [120.9, 31.0], [121.8, 32.2], [119.4, 34.8], [116.5, 34.6]]),
        ("CN-SH", "Shanghai", "上海市", "Shanghai", "上海", "East", "municipality", 24870000, 6340, 4721.9, 4.0, "public", "2025-08-01T00:00:00Z",
         [[120.9, 30.7], [122.0, 30.7], [122.0, 31.8], [120.9, 31.8]]),
        ("CN-ZJ", "Zhejiang", "浙江省", "Hangzhou", "杭州", "East", "province", 66270000, 105500, 8255.3, 280.0, "public", "2025-08-01T00:00:00Z",
         [[118.2, 27.2], [121.8, 27.6], [122.0, 30.7], [118.2, 31.0]]),
        ("CN-SC", "Sichuan", "四川省", "Chengdu", "成都", "Southwest", "province", 83680000, 486000, 6013.3, 2150.0, "public", "2025-03-01T00:00:00Z",
         [[98.0, 26.5], [105.5, 26.5], [105.5, 33.8], [98.0, 33.5]]),
        ("CN-CQ", "Chongqing", "重庆市", "Chongqing", "重庆", "Southwest", "municipality", 31910000, 82400, 3014.6, 480.0, "public", "2025-03-01T00:00:00Z",
         [[105.5, 28.4], [108.6, 28.4], [108.6, 32.0], [105.5, 32.0]]),
        ("CN-GD", "Guangdong", "广东省", "Guangzhou", "广州", "South", "province", 127060000, 179800, 13567.3, 160.0, "public", "2025-09-01T00:00:00Z",
         [[109.8, 20.5], [117.0, 22.8], [116.5, 25.4], [111.5, 25.4], [109.8, 22.8]]),
        ("CN-YN", "Yunnan", "云南省", "Kunming", "昆明", "Southwest", "province", 46730000, 394100, 3002.1, 1980.0, "restricted", "2025-02-01T00:00:00Z",
         [[97.8, 21.3], [105.8, 22.4], [105.5, 26.5], [98.0, 26.5]]),
        ("CN-XJ", "Xinjiang", "新疆维吾尔自治区", "Urumqi", "乌鲁木齐", "Northwest", "autonomous_region", 25980000, 1664900, 1912.6, 1450.0, "restricted", "2025-01-15T00:00:00Z",
         [[74.0, 35.5], [95.5, 36.0], [96.0, 44.5], [87.5, 49.0], [79.5, 44.8], [74.0, 39.5]]),
    ]

    features: list[dict[str, Any]] = []
    for (
        code, name, name_zh, cap, cap_zh, region, cat, pop, area, gdp, elev, tier, ts, coords
    ) in specs:
        features.append(
            {
                "type": "Feature",
                "id": code,
                "properties": {
                    "code": code,
                    "name": name,
                    "name_zh": name_zh,
                    "capital": cap,
                    "capital_zh": cap_zh,
                    "region": region,
                    "category": cat,
                    "population": pop,
                    "area_km2": area,
                    "gdp_billion_cny": gdp,
                    "elevation": elev,
                    "access_tier": tier,
                    "timestamp": ts,
                },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [ensure_closed_ccw(coords)],
                },
            }
        )

    return {
        "type": "FeatureCollection",
        "name": "provinces",
        "bbox": collection_bbox(features),
        "features": features,
    }


# ---------------------------------------------------------------------------
# 3. Sample World & China Major Cities (`assets/sample_data/cities.geojson`)
# ---------------------------------------------------------------------------

def build_cities() -> dict[str, Any]:
    specs: list[tuple[Any, ...]] = [
        ("BJ", "Beijing", "北京", "China", "中国", "capital", 21860000, 43.5, True, "capital", "public", "2025-01-10T08:00:00Z", 116.4074, 39.9042),
        ("SH", "Shanghai", "上海", "China", "中国", "megacity", 24870000, 4.0, False, "port", "public", "2025-02-14T08:00:00Z", 121.4737, 31.2304),
        ("ZZ", "Zhengzhou", "郑州", "China", "中国", "provincial_capital", 12830000, 110.0, False, "city", "public", "2025-03-20T08:00:00Z", 113.6254, 34.7466),
        ("WH", "Wuhan", "武汉", "China", "中国", "provincial_capital", 13770000, 27.0, False, "city", "public", "2025-04-05T08:00:00Z", 114.3054, 30.5928),
        ("XA", "Xi'an", "西安", "China", "中国", "provincial_capital", 13080000, 405.0, False, "city", "public", "2025-05-12T08:00:00Z", 108.9398, 34.3416),
        ("CD", "Chengdu", "成都", "China", "中国", "provincial_capital", 21400000, 500.0, False, "city", "public", "2025-06-18T08:00:00Z", 104.0668, 30.5728),
        ("CQ", "Chongqing", "重庆", "China", "中国", "megacity", 31910000, 244.0, False, "city", "public", "2025-07-01T08:00:00Z", 106.5516, 29.5630),
        ("GZ", "Guangzhou", "广州", "China", "中国", "provincial_capital", 18830000, 21.0, False, "port", "public", "2025-07-22T08:00:00Z", 113.2644, 23.1291),
        ("SZ", "Shenzhen", "深圳", "China", "中国", "megacity", 17790000, 18.0, False, "port", "public", "2025-08-15T08:00:00Z", 114.0579, 22.5431),
        ("HZ", "Hangzhou", "杭州", "China", "中国", "provincial_capital", 12520000, 19.0, False, "city", "public", "2025-09-01T08:00:00Z", 120.1551, 30.2741),
        ("NJ", "Nanjing", "南京", "China", "中国", "provincial_capital", 9550000, 20.0, False, "city", "public", "2025-09-10T08:00:00Z", 118.7969, 32.0603),
        ("HRB", "Harbin", "哈尔滨", "China", "中国", "provincial_capital", 9400000, 150.0, False, "city", "public", "2025-10-01T08:00:00Z", 126.5350, 45.8038),
        ("URC", "Urumqi", "乌鲁木齐", "China", "中国", "provincial_capital", 4090000, 800.0, False, "city", "restricted", "2025-10-15T08:00:00Z", 87.6168, 43.8256),
        ("LXA", "Lhasa", "拉萨", "China", "中国", "provincial_capital", 868000, 3656.0, False, "mountain", "restricted", "2025-11-01T08:00:00Z", 91.1721, 29.6525),
        ("KM", "Kunming", "昆明", "China", "中国", "provincial_capital", 8680000, 1892.0, False, "city", "public", "2025-11-15T08:00:00Z", 102.8329, 24.8801),
        ("HK", "Hong Kong", "香港", "China", "中国", "port", 7530000, 32.0, False, "port", "public", "2025-12-01T08:00:00Z", 114.1694, 22.3193),
        ("TYO", "Tokyo", "东京", "Japan", "日本", "capital", 14090000, 40.0, True, "capital", "public", "2024-06-01T00:00:00Z", 139.6917, 35.6895),
        ("SIN", "Singapore", "新加坡", "Singapore", "新加坡", "port", 5920000, 15.0, True, "port", "public", "2024-07-01T00:00:00Z", 103.8198, 1.3521),
        ("LON", "London", "伦敦", "United Kingdom", "英国", "capital", 8980000, 11.0, True, "capital", "public", "2024-08-01T00:00:00Z", -0.1276, 51.5072),
        ("PAR", "Paris", "巴黎", "France", "法国", "capital", 2160000, 35.0, True, "capital", "public", "2024-09-01T00:00:00Z", 2.3522, 48.8566),
        ("NYC", "New York", "纽约", "United States", "美国", "megacity", 8336000, 10.0, False, "port", "public", "2024-10-01T00:00:00Z", -74.0060, 40.7128),
        ("SFO", "San Francisco", "旧金山", "United States", "美国", "port", 808000, 16.0, False, "port", "public", "2024-11-01T00:00:00Z", -122.4194, 37.7749),
        ("SYD", "Sydney", "悉尼", "Australia", "澳大利亚", "port", 5312000, 19.0, False, "port", "public", "2024-12-01T00:00:00Z", 151.2093, -33.8688),
        ("CAI", "Cairo", "开罗", "Egypt", "埃及", "capital", 10100000, 23.0, True, "capital", "public", "2024-05-01T00:00:00Z", 31.2357, 30.0444),
    ]

    features: list[dict[str, Any]] = []
    for (
        code, name, name_zh, country, country_zh, cat, pop, elev, is_cap, icon, tier, ts, lon, lat
    ) in specs:
        features.append(
            {
                "type": "Feature",
                "id": f"city-{code.lower()}",
                "properties": {
                    "code": code,
                    "name": name,
                    "name_zh": name_zh,
                    "country": country,
                    "country_zh": country_zh,
                    "category": cat,
                    "population": pop,
                    "elevation": elev,
                    "is_capital": is_cap,
                    "icon": icon,
                    "access_tier": tier,
                    "timestamp": ts,
                },
                "geometry": {
                    "type": "Point",
                    "coordinates": [round(lon, 4), round(lat, 4)],
                },
            }
        )

    return {
        "type": "FeatureCollection",
        "name": "cities",
        "bbox": collection_bbox(features),
        "features": features,
    }


# ---------------------------------------------------------------------------
# 4. Sample Transport Corridors / Roads (`assets/sample_data/roads.geojson`)
# ---------------------------------------------------------------------------

def build_roads() -> dict[str, Any]:
    specs: list[tuple[Any, ...]] = [
        ("G1", "G1 Beijing-Harbin Expressway", "G1 京哈高速", "expressway", 6, 120, 1240.0, 95.0, 48000000, "asphalt", "2025-01-01T00:00:00Z",
         [[116.4074, 39.9042], [119.5996, 39.9354], [123.4315, 41.8057], [125.3235, 43.8171], [126.5350, 45.8038]]),
        ("G2", "G2 Beijing-Shanghai Expressway", "G2 京沪高速", "expressway", 8, 120, 1218.0, 35.0, 115000000, "asphalt", "2025-02-01T00:00:00Z",
         [[116.4074, 39.9042], [117.2009, 39.0842], [117.1201, 36.6512], [118.7969, 32.0603], [120.5853, 31.2989], [121.4737, 31.2304]]),
        ("G4-N", "G4 Beijing-Wuhan Corridor", "G4 京港澳高速(北段)", "expressway", 8, 120, 1152.0, 115.0, 92000000, "asphalt", "2025-03-01T00:00:00Z",
         [[116.4074, 39.9042], [114.5149, 38.0428], [113.6254, 34.7466], [114.0854, 32.1470], [114.3054, 30.5928]]),
        ("G4-S", "G4 Wuhan-Shenzhen Corridor", "G4 京港澳高速(南段)", "expressway", 6, 120, 1085.0, 90.0, 88000000, "asphalt", "2025-03-15T00:00:00Z",
         [[114.3054, 30.5928], [112.9388, 28.2282], [113.2644, 23.1291], [114.0579, 22.5431]]),
        ("G5", "G5 Beijing-Kunming Expressway", "G5 京昆高速", "expressway", 6, 120, 2716.0, 820.0, 74000000, "asphalt", "2025-04-01T00:00:00Z",
         [[116.4074, 39.9042], [112.5489, 37.8706], [108.9398, 34.3416], [104.0668, 30.5728], [102.8329, 24.8801]]),
        ("G30-E", "G30 Lianyungang-Xi'an Corridor", "G30 连霍高速(东段)", "expressway", 6, 120, 1040.0, 210.0, 63000000, "asphalt", "2025-04-20T00:00:00Z",
         [[119.2216, 34.5967], [117.1848, 34.2618], [113.6254, 34.7466], [112.4540, 34.6197], [108.9398, 34.3416]]),
        ("G30-W", "G30 Silk Road West Corridor", "G30 连霍高速(西段)", "expressway", 4, 120, 2540.0, 1380.0, 24000000, "asphalt", "2025-05-01T00:00:00Z",
         [[108.9398, 34.3416], [103.8343, 36.0611], [98.4944, 39.7325], [93.5149, 42.8185], [87.6168, 43.8256]]),
        ("G50", "G50 Shanghai-Chongqing Expressway", "G50 沪渝高速", "expressway", 6, 120, 1768.0, 195.0, 86000000, "asphalt", "2025-05-20T00:00:00Z",
         [[121.4737, 31.2304], [120.1551, 30.2741], [117.0635, 30.5435], [114.3054, 30.5928], [111.2865, 30.6919], [106.5516, 29.5630]]),
        ("G60", "G60 Shanghai-Kunming Expressway", "G60 沪昆高速", "expressway", 6, 120, 2370.0, 560.0, 79000000, "asphalt", "2025-06-01T00:00:00Z",
         [[121.4737, 31.2304], [120.1551, 30.2741], [115.8582, 28.6829], [112.9388, 28.2282], [106.6302, 26.6477], [102.8329, 24.8801]]),
        ("G80", "G80 Guangzhou-Kunming Expressway", "G80 广昆高速", "expressway", 4, 110, 1511.0, 690.0, 42000000, "asphalt", "2025-06-20T00:00:00Z",
         [[113.2644, 23.1291], [108.3665, 22.8170], [106.6182, 23.9024], [102.8329, 24.8801]]),
        ("G318", "G318 Chengdu-Lhasa Highway", "G318 川藏公路", "national", 2, 70, 2142.0, 3450.0, 8500000, "asphalt", "2025-07-10T00:00:00Z",
         [[104.0668, 30.5728], [101.9625, 30.0497], [99.1100, 30.0050], [94.3615, 29.6491], [91.1721, 29.6525]]),
        ("S101", "Central Plains Ring Road", "中原城市群联络线", "regional", 4, 100, 420.0, 145.0, 26000000, "concrete", "2025-08-01T00:00:00Z",
         [[113.6254, 34.7466], [114.3076, 34.7973], [113.8526, 34.0355], [112.4540, 34.6197], [113.6254, 34.7466]]),
    ]

    features: list[dict[str, Any]] = []
    for (
        code, name, name_zh, cat, lanes, speed, length_km, elev, pop, surface, ts, coords
    ) in specs:
        features.append(
            {
                "type": "Feature",
                "id": f"road-{code.lower()}",
                "properties": {
                    "code": code,
                    "name": name,
                    "name_zh": name_zh,
                    "category": cat,
                    "lanes": lanes,
                    "speed_limit_kmh": speed,
                    "length_km": length_km,
                    "elevation": elev,
                    "population": pop,
                    "surface": surface,
                    "timestamp": ts,
                },
                "geometry": {
                    "type": "LineString",
                    "coordinates": [[round(x, 4), round(y, 4)] for x, y in coords],
                },
            }
        )

    return {
        "type": "FeatureCollection",
        "name": "roads",
        "bbox": collection_bbox(features),
        "features": features,
    }


# ---------------------------------------------------------------------------
# 5. Offline Basemap MapLibre Style JSON (`assets/basemap/basemap_style.json`)
# ---------------------------------------------------------------------------

def build_basemap_style() -> dict[str, Any]:
    return {
        "version": 8,
        "name": "GeoServer-RS Offline Basemap",
        "metadata": {
            "geoserver-rs:offline": True,
            "geoserver-rs:license": "Apache-2.0 OR MIT",
        },
        "sources": {
            "world_outline": {
                "type": "geojson",
                "data": "/assets/basemap/world_outline.geojson",
            }
        },
        "layers": [
            {
                "id": "ocean-background",
                "type": "background",
                "paint": {"background-color": "#CFE2F3"},
            },
            {
                "id": "continents-fill",
                "type": "fill",
                "source": "world_outline",
                "filter": ["!=", ["get", "category"], "country"],
                "paint": {
                    "fill-color": "#EEF2EC",
                    "fill-outline-color": "#94A3B8",
                },
            },
            {
                "id": "china-highlight-fill",
                "type": "fill",
                "source": "world_outline",
                "filter": ["==", ["get", "code"], "CN"],
                "paint": {
                    "fill-color": "#FEF9E7",
                    "fill-opacity": 0.9,
                },
            },
            {
                "id": "china-highlight-outline",
                "type": "line",
                "source": "world_outline",
                "filter": ["==", ["get", "code"], "CN"],
                "paint": {
                    "line-color": "#64748B",
                    "line-width": 1.4,
                },
            },
        ],
    }


# ---------------------------------------------------------------------------
# 6. Pure-Stdlib GeoTIFF Writers (Float32 DEM + Deflate RGB)
# ---------------------------------------------------------------------------

def _dem_elevation(lon: float, lat: float) -> float:
    """Deterministic smooth synthetic terrain surface (Central China 110E-118E, 31N-39N).

    Simulates west-to-east topographic descent from Qinling/Taihang highlands (~2100 m)
    toward North China Plain (~60 m) with realistic harmonic ridges.
    """
    nx = (lon - 110.0) / 8.0  # 0..1 west->east
    ny = (lat - 31.0) / 8.0   # 0..1 south->north
    west_highland = 1650.0 * ((1.0 - nx) ** 1.65)
    ridge1 = 380.0 * math.exp(-((nx - 0.25) ** 2 / 0.03 + (ny - 0.42) ** 2 / 0.04))
    ridge2 = 290.0 * math.exp(-((nx - 0.35) ** 2 / 0.025 + (ny - 0.78) ** 2 / 0.035))
    undulation = 85.0 * math.sin(nx * 4.0 * math.pi) * math.cos(ny * 3.0 * math.pi)
    base = 65.0 + west_highland + ridge1 + ridge2 + undulation
    return round(max(12.0, base), 2)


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
    """Writes a strictly standards-compliant Little-Endian Classic GeoTIFF."""
    minx, miny, maxx, maxy = bbox
    scale_x = (maxx - minx) / width
    scale_y = (maxy - miny) / height

    # Prepare tag values; store out-of-line payloads cleanly after IFD
    # TIFF IFD entry format: <HHII (tag, type, count, value_or_offset)
    # Types: 2=ASCII, 3=SHORT, 4=LONG, 12=DOUBLE
    entries: list[tuple[int, int, int, bytes]] = []

    def add_short_scalar(tag: int, val: int) -> None:
        entries.append((tag, 3, 1, struct.pack("<HH", val, 0)))

    def add_long_scalar(tag: int, val: int) -> None:
        entries.append((tag, 4, 1, struct.pack("<I", val)))

    def add_shorts(tag: int, vals: list[int]) -> None:
        raw = struct.pack(f"<{len(vals)}H", *vals)
        entries.append((tag, 3, len(vals), raw))

    def add_longs(tag: int, vals: list[int]) -> None:
        raw = struct.pack(f"<{len(vals)}I", *vals)
        entries.append((tag, 4, len(vals), raw))

    def add_doubles(tag: int, vals: list[float]) -> None:
        raw = struct.pack(f"<{len(vals)}d", *vals)
        entries.append((tag, 12, len(vals), raw))

    def add_ascii(tag: int, text: str) -> None:
        raw = text.encode("ascii") + b"\x00"
        entries.append((tag, 2, len(raw), raw))

    # Build strip data payload first so offsets are known after computing header+IFD+extra
    num_strips = len(strips)
    strip_counts = [len(s) for s in strips]

    # GeoKeyDirectoryTag (34735): Geographic WGS84 PixelIsArea
    geokeys = [
        1, 1, 0, 3,
        1024, 0, 1, 2,          # GTModelTypeGeoKey = ModelTypeGeographic
        1025, 0, 1, 1,          # GTRasterTypeGeoKey = RasterPixelIsArea
        2048, 0, 1, epsg_code,  # GeographicTypeGeoKey = EPSG:4326
    ]

    add_long_scalar(256, width)
    add_long_scalar(257, height)
    if samples_per_pixel == 1:
        add_short_scalar(258, bits_per_sample)
    else:
        add_shorts(258, [bits_per_sample] * samples_per_pixel)
    add_short_scalar(259, compression)
    add_short_scalar(262, photometric)
    # Placeholder for 273 StripOffsets (replaced once offsets computed)
    add_longs(273, [0] * num_strips)
    add_short_scalar(277, samples_per_pixel)
    add_long_scalar(278, rows_per_strip)
    add_longs(279, strip_counts)
    add_short_scalar(284, 1)  # PlanarConfiguration = Chunky
    if samples_per_pixel == 1:
        add_short_scalar(339, sample_format)
    else:
        add_shorts(339, [sample_format] * samples_per_pixel)
    add_doubles(33550, [scale_x, scale_y, 0.0])
    add_doubles(33922, [0.0, 0.0, 0.0, minx, maxy, 0.0])
    add_shorts(34735, geokeys)
    if nodata_str is not None:
        add_ascii(42113, nodata_str)

    # Sort strictly ascending by tag ID (required by TIFF 6.0 spec)
    entries.sort(key=lambda e: e[0])

    # Layout:
    # [0..8) TIFF Header (II, 42, ifd_offset=8)
    # [8 .. 8 + 2 + 12*N + 4) IFD
    # [extra_start .. data_start) out-of-line tag values (padded to even bytes)
    # [data_start ..) strip data blobs
    ifd_offset = 8
    ifd_size = 2 + 12 * len(entries) + 4
    extra_offset = ifd_offset + ifd_size

    # Calculate total size of out-of-line payloads
    extra_chunks: list[tuple[int, bytes]] = []
    cursor = extra_offset
    out_of_line_offsets: dict[int, int] = {}
    for tag, _ftype, _cnt, raw in entries:
        if len(raw) > 4:
            if cursor % 2 == 1:
                cursor += 1
            out_of_line_offsets[tag] = cursor
            extra_chunks.append((cursor, raw))
            cursor += len(raw)

    if cursor % 4 != 0:
        cursor += 4 - (cursor % 4)
    data_start = cursor

    # Compute exact StripOffsets
    strip_offsets: list[int] = []
    scur = data_start
    for s in strips:
        strip_offsets.append(scur)
        scur += len(s)

    # Patch tag 273 payload with real strip offsets
    patched_entries: list[tuple[int, int, int, bytes]] = []
    for tag, ftype, cnt, raw in entries:
        if tag == 273:
            raw = struct.pack(f"<{len(strip_offsets)}I", *strip_offsets)
        patched_entries.append((tag, ftype, cnt, raw))

    # Assemble binary buffer
    buf = bytearray()
    buf.extend(struct.pack("<2sHI", b"II", 42, ifd_offset))
    buf.extend(struct.pack("<H", len(patched_entries)))
    for tag, ftype, cnt, raw in patched_entries:
        if len(raw) <= 4:
            val_field = raw.ljust(4, b"\x00")
            buf.extend(struct.pack("<HHI", tag, ftype, cnt) + val_field)
        else:
            buf.extend(struct.pack("<HHII", tag, ftype, cnt, out_of_line_offsets[tag]))
    buf.extend(struct.pack("<I", 0))  # Next IFD offset = 0

    for tag, _ftype, _cnt, raw in patched_entries:
        if len(raw) > 4:
            target_off = out_of_line_offsets[tag]
            if len(buf) < target_off:
                buf.extend(b"\x00" * (target_off - len(buf)))
            buf.extend(raw)

    if len(buf) < data_start:
        buf.extend(b"\x00" * (data_start - len(buf)))

    for s in strips:
        buf.extend(s)

    path.write_bytes(bytes(buf))


def generate_sample_rasters(sample_dir: Path) -> dict[str, Any]:
    width, height = 64, 64
    rows_per_strip = 16
    bbox = (110.0, 31.0, 118.0, 39.0)
    minx, miny, maxx, maxy = bbox
    dx = (maxx - minx) / width
    dy = (maxy - miny) / height
    nodata = -9999.0

    # Build Float32 DEM grid (north-up: row 0 = maxy - dy/2)
    dem_vals: list[list[float]] = []
    valid_vals: list[float] = []
    for row in range(height):
        lat = maxy - (row + 0.5) * dy
        row_arr: list[float] = []
        for col in range(width):
            lon = minx + (col + 0.5) * dx
            # Put a small 4x4 NoData block in top-right corner for NoData/Alpha tests
            if row < 4 and col >= width - 4:
                row_arr.append(nodata)
            else:
                v = _dem_elevation(lon, lat)
                row_arr.append(v)
                valid_vals.append(v)
        dem_vals.append(row_arr)

    dem_strips: list[bytes] = []
    for r0 in range(0, height, rows_per_strip):
        chunk = bytearray()
        for r in range(r0, min(r0 + rows_per_strip, height)):
            chunk.extend(struct.pack(f"<{width}f", *dem_vals[r]))
        dem_strips.append(bytes(chunk))

    dem_path = sample_dir / "sample_dem.tif"
    _write_geotiff(
        path=dem_path,
        width=width,
        height=height,
        samples_per_pixel=1,
        bits_per_sample=32,
        sample_format=3,  # IEEE float
        photometric=1,    # MinIsBlack
        compression=1,    # Uncompressed
        rows_per_strip=rows_per_strip,
        strips=dem_strips,
        bbox=bbox,
        epsg_code=4326,
        nodata_str="-9999",
    )

    # Build 3-band UInt8 Deflate-compressed RGB raster (hypsometric tint + shaded relief look)
    vmin, vmax = min(valid_vals), max(valid_vals)
    rgb_strips: list[bytes] = []
    for r0 in range(0, height, rows_per_strip):
        raw_strip = bytearray()
        for r in range(r0, min(r0 + rows_per_strip, height)):
            for c in range(width):
                val = dem_vals[r][c]
                if val == nodata:
                    raw_strip.extend(bytes((30, 80, 140)))
                else:
                    t = (val - vmin) / max(1e-6, vmax - vmin)
                    # Smooth hypsometric green -> ochre -> alpine brown -> snow white
                    if t < 0.35:
                        u = t / 0.35
                        red = int(46 + u * (162 - 46))
                        grn = int(125 + u * (190 - 125))
                        blu = int(68 + u * (96 - 68))
                    elif t < 0.75:
                        u = (t - 0.35) / 0.40
                        red = int(162 + u * (168 - 162))
                        grn = int(190 + u * (112 - 190))
                        blu = int(96 + u * (68 - 96))
                    else:
                        u = (t - 0.75) / 0.25
                        red = int(168 + u * (245 - 168))
                        grn = int(112 + u * (245 - 112))
                        blu = int(68 + u * (248 - 68))
                    raw_strip.extend(bytes((red, grn, blu)))
        rgb_strips.append(zlib.compress(bytes(raw_strip), level=6))

    rgb_path = sample_dir / "sample_rgb.tif"
    _write_geotiff(
        path=rgb_path,
        width=width,
        height=height,
        samples_per_pixel=3,
        bits_per_sample=8,
        sample_format=1,  # Unsigned int
        photometric=2,    # RGB
        compression=8,    # Deflate (zlib)
        rows_per_strip=rows_per_strip,
        strips=rgb_strips,
        bbox=bbox,
        epsg_code=4326,
        nodata_str=None,
    )

    mean_v = sum(valid_vals) / len(valid_vals)
    std_v = math.sqrt(sum((v - mean_v) ** 2 for v in valid_vals) / len(valid_vals))

    # Deterministic probe points for GetFeatureInfo / WCS tests
    probes = [
        {"name": "zhengzhou_plain", "lon": 113.625, "lat": 34.75, "row": int((maxy - 34.75) / dy), "col": int((113.625 - minx) / dx)},
        {"name": "western_highland", "lon": 111.0, "lat": 34.0, "row": int((maxy - 34.0) / dy), "col": int((111.0 - minx) / dx)},
        {"name": "nodata_corner", "lon": 117.75, "lat": 38.75, "row": int((maxy - 38.75) / dy), "col": int((117.75 - minx) / dx)},
    ]
    for p in probes:
        p["expected_dem"] = dem_vals[p["row"]][p["col"]]

    spec = {
        "schema_version": "1.0",
        "generated_by": "assets/scripts/generate_samples.py",
        "license": "Apache-2.0 OR MIT",
        "crs": "EPSG:4326",
        "bbox": [minx, miny, maxx, maxy],
        "rasters": [
            {
                "id": "sample_dem",
                "file": "sample_dem.tif",
                "title": "Synthetic Central China Digital Elevation Model",
                "title_zh": "合成中原地形数字高程模型 (DEM)",
                "width": width,
                "height": height,
                "bands": 1,
                "data_type": "Float32",
                "compression": "NONE",
                "rows_per_strip": rows_per_strip,
                "pixel_size": [dx, dy],
                "nodata": nodata,
                "valid_pixel_count": len(valid_vals),
                "nodata_pixel_count": width * height - len(valid_vals),
                "stats": {
                    "min": round(vmin, 2),
                    "max": round(vmax, 2),
                    "mean": round(mean_v, 2),
                    "stddev": round(std_v, 2),
                },
                "color_ramp": [
                    {"value": 50.0, "color": "#2E7D44", "label": "Lowland Plain (50 m)"},
                    {"value": 400.0, "color": "#A2BE60", "label": "Foothills (400 m)"},
                    {"value": 900.0, "color": "#E2C36B", "label": "Upland Basin (900 m)"},
                    {"value": 1500.0, "color": "#A87044", "label": "Mountain Slope (1500 m)"},
                    {"value": 2100.0, "color": "#F5F5F8", "label": "Alpine Peak (2100 m)"},
                ],
                "probes": probes,
            },
            {
                "id": "sample_rgb",
                "file": "sample_rgb.tif",
                "title": "Synthetic Hypsometric RGB Imagery",
                "title_zh": "合成高程分层设色 RGB 影像",
                "width": width,
                "height": height,
                "bands": 3,
                "data_type": "UInt8",
                "compression": "DEFLATE",
                "rows_per_strip": rows_per_strip,
                "pixel_size": [dx, dy],
                "band_descriptions": ["Red", "Green", "Blue"],
            },
        ],
    }

    spec_path = sample_dir / "sample_raster_spec.json"
    spec_path.write_text(json.dumps(spec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return spec


# ---------------------------------------------------------------------------
# 7. Pure-Stdlib OGC GeoPackage 1.3 Writer (`assets/sample_data/sample_geodata.gpkg`)
# ---------------------------------------------------------------------------

def _wkb_point(lon: float, lat: float) -> bytes:
    return struct.pack("<BI2d", 1, 1, lon, lat)


def _wkb_linestring(coords: list[list[float]]) -> bytes:
    out = bytearray(struct.pack("<BII", 1, 2, len(coords)))
    for x, y in coords:
        out.extend(struct.pack("<2d", x, y))
    return bytes(out)


def _wkb_polygon(rings: list[list[list[float]]]) -> bytes:
    out = bytearray(struct.pack("<BII", 1, 3, len(rings)))
    for ring in rings:
        out.extend(struct.pack("<I", len(ring)))
        for x, y in ring:
            out.extend(struct.pack("<2d", x, y))
    return bytes(out)


def _gpkg_geom_blob(geom: dict[str, Any], srs_id: int = 4326) -> bytes:
    minx, miny, maxx, maxy = geom_bbox(geom)
    # Magic 'GP', version 0, flags=0x03 (little-endian + [minx,maxx,miny,maxy] envelope)
    header = struct.pack("<2sBBi4d", b"GP", 0, 0x03, srs_id, minx, maxx, miny, maxy)
    gtype = geom["type"]
    if gtype == "Point":
        wkb = _wkb_point(*geom["coordinates"])
    elif gtype == "LineString":
        wkb = _wkb_linestring(geom["coordinates"])
    elif gtype == "Polygon":
        wkb = _wkb_polygon(geom["coordinates"])
    else:
        raise ValueError(f"Unsupported GPKG geom type: {gtype}")
    return header + wkb


def generate_geopackage(
    path: Path,
    cities_fc: dict[str, Any],
    roads_fc: dict[str, Any],
    provinces_fc: dict[str, Any],
) -> None:
    if path.exists():
        path.unlink()

    conn = sqlite3.connect(str(path))
    cur = conn.cursor()
    cur.execute("PRAGMA application_id = 1196444487;")  # 0x47504B47 ('GPKG')
    cur.execute("PRAGMA user_version = 10300;")          # GeoPackage 1.3.0

    # Standard OGC GeoPackage core metadata tables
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
    cgcs_wkt = (
        'GEOGCS["China Geodetic Coordinate System 2000",'
        'DATUM["China_2000",SPHEROID["CGCS2000",6378137,298.257222101]],'
        'PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]'
    )
    merc_wkt = (
        'PROJCS["WGS 84 / Pseudo-Mercator",'
        'GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],'
        'PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],'
        'PROJECTION["Mercator_1SP"],PARAMETER["central_meridian",0],'
        'PARAMETER["scale_factor",1],PARAMETER["false_easting",0],'
        'PARAMETER["false_northing",0],UNIT["metre",1]]'
    )

    cur.executemany(
        "INSERT INTO gpkg_spatial_ref_sys VALUES (?, ?, ?, ?, ?, ?)",
        [
            ("Undefined cartesian SRS", -1, "NONE", -1, "undefined", "Undefined cartesian SRS"),
            ("Undefined geographic SRS", 0, "NONE", 0, "undefined", "Undefined geographic SRS"),
            ("WGS 84", 4326, "EPSG", 4326, wgs84_wkt, "WGS 84 geographic 2D"),
            ("WGS 84 / Pseudo-Mercator", 3857, "EPSG", 3857, merc_wkt, "Web Mercator"),
            ("CGCS2000", 4490, "EPSG", 4490, cgcs_wkt, "China Geodetic Coordinate System 2000"),
        ],
    )

    # Check whether SQLite RTree module is compiled in
    has_rtree = False
    try:
        cur.execute("CREATE VIRTUAL TABLE _rtree_probe USING rtree(id, minx, maxx, miny, maxy);")
        cur.execute("DROP TABLE _rtree_probe;")
        has_rtree = True
    except sqlite3.OperationalError:
        has_rtree = False

    def register_layer(name: str, desc: str, gtype: str, bbox: list[float]) -> None:
        cur.execute(
            "INSERT INTO gpkg_contents VALUES (?, 'features', ?, ?, '2025-12-01T00:00:00.000Z', ?, ?, ?, ?, 4326)",
            (name, name, desc, bbox[0], bbox[1], bbox[2], bbox[3]),
        )
        cur.execute(
            "INSERT INTO gpkg_geometry_columns VALUES (?, 'geom', ?, 4326, 0, 0)",
            (name, gtype),
        )
        if has_rtree:
            cur.execute(
                f"CREATE VIRTUAL TABLE rtree_{name}_geom USING rtree(id, minx, maxx, miny, maxy);"
            )
            cur.execute(
                "INSERT INTO gpkg_extensions VALUES (?, 'geom', 'gpkg_rtree_index', 'OGC 12-128r18 Annex F.8', 'write-only')",
                (name,),
            )

    # Layer 1: cities
    cur.execute(
        """
        CREATE TABLE cities (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT,
            name TEXT,
            name_zh TEXT,
            country TEXT,
            country_zh TEXT,
            category TEXT,
            population INTEGER,
            elevation REAL,
            is_capital INTEGER,
            icon TEXT,
            access_tier TEXT,
            timestamp TEXT
        );
        """
    )
    register_layer("cities", "Sample world and China cities", "POINT", cities_fc["bbox"])
    for idx, feat in enumerate(cities_fc["features"], start=1):
        p = feat["properties"]
        blob = _gpkg_geom_blob(feat["geometry"])
        cur.execute(
            "INSERT INTO cities VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                idx, blob, p["code"], p["name"], p["name_zh"], p["country"], p["country_zh"],
                p["category"], p["population"], p["elevation"], 1 if p["is_capital"] else 0,
                p["icon"], p["access_tier"], p["timestamp"],
            ),
        )
        if has_rtree:
            b = geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_cities_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    # Layer 2: roads
    cur.execute(
        """
        CREATE TABLE roads (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT,
            name TEXT,
            name_zh TEXT,
            category TEXT,
            lanes INTEGER,
            speed_limit_kmh INTEGER,
            length_km REAL,
            elevation REAL,
            population INTEGER,
            surface TEXT,
            timestamp TEXT
        );
        """
    )
    register_layer("roads", "Sample major Chinese highway corridors", "LINESTRING", roads_fc["bbox"])
    for idx, feat in enumerate(roads_fc["features"], start=1):
        p = feat["properties"]
        blob = _gpkg_geom_blob(feat["geometry"])
        cur.execute(
            "INSERT INTO roads VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                idx, blob, p["code"], p["name"], p["name_zh"], p["category"],
                p["lanes"], p["speed_limit_kmh"], p["length_km"], p["elevation"],
                p["population"], p["surface"], p["timestamp"],
            ),
        )
        if has_rtree:
            b = geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_roads_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    # Layer 3: provinces
    cur.execute(
        """
        CREATE TABLE provinces (
            fid INTEGER PRIMARY KEY AUTOINCREMENT,
            geom BLOB,
            code TEXT,
            name TEXT,
            name_zh TEXT,
            capital TEXT,
            capital_zh TEXT,
            region TEXT,
            category TEXT,
            population INTEGER,
            area_km2 REAL,
            gdp_billion_cny REAL,
            elevation REAL,
            access_tier TEXT,
            timestamp TEXT
        );
        """
    )
    register_layer("provinces", "Sample simplified Chinese administrative regions", "POLYGON", provinces_fc["bbox"])
    for idx, feat in enumerate(provinces_fc["features"], start=1):
        p = feat["properties"]
        blob = _gpkg_geom_blob(feat["geometry"])
        cur.execute(
            "INSERT INTO provinces VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                idx, blob, p["code"], p["name"], p["name_zh"], p["capital"], p["capital_zh"],
                p["region"], p["category"], p["population"], p["area_km2"], p["gdp_billion_cny"],
                p["elevation"], p["access_tier"], p["timestamp"],
            ),
        )
        if has_rtree:
            b = geom_bbox(feat["geometry"])
            cur.execute("INSERT INTO rtree_provinces_geom VALUES (?, ?, ?, ?, ?)", (idx, b[0], b[2], b[1], b[3]))

    conn.commit()
    conn.close()


# ---------------------------------------------------------------------------
# 8. Pure-Stdlib ESRI Shapefile Writer (.shp, .shx, .dbf, .prj, .cpg)
# ---------------------------------------------------------------------------

ESRI_WGS84_PRJ = (
    'GEOGCS["GCS_WGS_1984",'
    'DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],'
    'PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]'
)


def _write_dbf(path: Path, fields: list[tuple[str, str, int, int]], rows: list[dict[str, Any]]) -> None:
    """Writes a standard dBASE III+ file with UTF-8 encoded text (paired with .cpg=UTF-8)."""
    num_records = len(rows)
    header_len = 32 + 32 * len(fields) + 1
    record_len = 1 + sum(f[2] for f in fields)

    buf = bytearray()
    # 32-byte DBF file header
    buf.extend(struct.pack("<BBBBIHH17sB2s", 0x03, 125, 12, 6, num_records, header_len, record_len, b"\x00" * 17, 0x00, b"\x00\x00"))

    # 32-byte field descriptors
    for name, ftype, length, dec in fields:
        name_bytes = name.encode("ascii")[:11].ljust(11, b"\x00")
        buf.extend(struct.pack("<11sc4sBB14s", name_bytes, ftype.encode("ascii"), b"\x00" * 4, length, dec, b"\x00" * 14))
    buf.append(0x0D)  # Header terminator

    # Records
    for row in rows:
        buf.append(0x20)  # Active (not deleted) flag
        for name, ftype, length, dec in fields:
            val = row.get(name, "")
            if ftype == "C":
                raw = str(val).encode("utf-8")[:length]
                # Avoid splitting a multi-byte UTF-8 sequence
                while raw:
                    try:
                        raw.decode("utf-8")
                        break
                    except UnicodeDecodeError:
                        raw = raw[:-1]
                buf.extend(raw.ljust(length, b" "))
            elif ftype == "N":
                s = f"{float(val):.{dec}f}" if dec > 0 else f"{int(round(float(val)))}"
                buf.extend(s.encode("ascii")[:length].rjust(length, b" "))
            elif ftype == "L":
                buf.extend(b"T" if val else b"F")
            else:
                raise ValueError(f"Unsupported DBF field type: {ftype}")

    buf.append(0x1A)  # EOF marker
    path.write_bytes(bytes(buf))


def _write_shp_header(shape_type: int, file_len_words: int, bbox: list[float]) -> bytes:
    return struct.pack(
        ">7i",
        9994, 0, 0, 0, 0, 0, file_len_words,
    ) + struct.pack(
        "<2i8d",
        1000, shape_type,
        bbox[0], bbox[1], bbox[2], bbox[3],
        0.0, 0.0, 0.0, 0.0,
    )


def generate_shapefiles(sample_dir: Path, cities_fc: dict[str, Any], provinces_fc: dict[str, Any]) -> None:
    # A) Point Shapefile: sample_cities.shp
    shp_records = bytearray()
    shx_records = bytearray()
    offset_words = 50  # 100-byte header = 50 16-bit words
    for idx, feat in enumerate(cities_fc["features"], start=1):
        lon, lat = feat["geometry"]["coordinates"]
        content = struct.pack("<i2d", 1, lon, lat)  # 20 bytes = 10 words
        content_words = len(content) // 2
        shp_records.extend(struct.pack(">2i", idx, content_words))
        shp_records.extend(content)
        shx_records.extend(struct.pack(">2i", offset_words, content_words))
        offset_words += 4 + content_words

    stem = sample_dir / "sample_cities"
    (stem.with_suffix(".shp")).write_bytes(
        _write_shp_header(1, 50 + len(shp_records) // 2, cities_fc["bbox"]) + bytes(shp_records)
    )
    (stem.with_suffix(".shx")).write_bytes(
        _write_shp_header(1, 50 + len(shx_records) // 2, cities_fc["bbox"]) + bytes(shx_records)
    )
    _write_dbf(
        stem.with_suffix(".dbf"),
        fields=[
            ("CODE", "C", 8, 0),
            ("NAME", "C", 24, 0),
            ("NAME_ZH", "C", 24, 0),
            ("COUNTRY", "C", 20, 0),
            ("CATEGORY", "C", 20, 0),
            ("POPULATION", "N", 12, 0),
            ("ELEVATION", "N", 10, 2),
            ("IS_CAPITAL", "L", 1, 0),
            ("TIER", "C", 12, 0),
            ("TIMESTAMP", "C", 24, 0),
        ],
        rows=[
            {
                "CODE": f["properties"]["code"],
                "NAME": f["properties"]["name"],
                "NAME_ZH": f["properties"]["name_zh"],
                "COUNTRY": f["properties"]["country"],
                "CATEGORY": f["properties"]["category"],
                "POPULATION": f["properties"]["population"],
                "ELEVATION": f["properties"]["elevation"],
                "IS_CAPITAL": f["properties"]["is_capital"],
                "TIER": f["properties"]["access_tier"],
                "TIMESTAMP": f["properties"]["timestamp"],
            }
            for f in cities_fc["features"]
        ],
    )
    stem.with_suffix(".prj").write_text(ESRI_WGS84_PRJ, encoding="ascii")
    stem.with_suffix(".cpg").write_text("UTF-8", encoding="ascii")

    # B) Polygon Shapefile: sample_provinces.shp (ESRI exterior rings MUST be clockwise!)
    p_shp = bytearray()
    p_shx = bytearray()
    offset_words = 50
    for idx, feat in enumerate(provinces_fc["features"], start=1):
        ring_cw = ensure_closed_cw(feat["geometry"]["coordinates"][0])
        b = geom_bbox(feat["geometry"])
        num_parts = 1
        num_points = len(ring_cw)
        content = bytearray(struct.pack("<i4d2i", 5, b[0], b[1], b[2], b[3], num_parts, num_points))
        content.extend(struct.pack("<i", 0))  # Part 0 starts at vertex 0
        for x, y in ring_cw:
            content.extend(struct.pack("<2d", x, y))
        content_words = len(content) // 2
        p_shp.extend(struct.pack(">2i", idx, content_words))
        p_shp.extend(content)
        p_shx.extend(struct.pack(">2i", offset_words, content_words))
        offset_words += 4 + content_words

    pstem = sample_dir / "sample_provinces"
    (pstem.with_suffix(".shp")).write_bytes(
        _write_shp_header(5, 50 + len(p_shp) // 2, provinces_fc["bbox"]) + bytes(p_shp)
    )
    (pstem.with_suffix(".shx")).write_bytes(
        _write_shp_header(5, 50 + len(p_shx) // 2, provinces_fc["bbox"]) + bytes(p_shx)
    )
    _write_dbf(
        pstem.with_suffix(".dbf"),
        fields=[
            ("CODE", "C", 8, 0),
            ("NAME", "C", 20, 0),
            ("NAME_ZH", "C", 30, 0),
            ("CAPITAL", "C", 18, 0),
            ("REGION", "C", 14, 0),
            ("CATEGORY", "C", 20, 0),
            ("POPULATION", "N", 12, 0),
            ("AREA_KM2", "N", 12, 1),
            ("ELEVATION", "N", 10, 2),
            ("TIER", "C", 12, 0),
            ("TIMESTAMP", "C", 24, 0),
        ],
        rows=[
            {
                "CODE": f["properties"]["code"],
                "NAME": f["properties"]["name"],
                "NAME_ZH": f["properties"]["name_zh"],
                "CAPITAL": f["properties"]["capital"],
                "REGION": f["properties"]["region"],
                "CATEGORY": f["properties"]["category"],
                "POPULATION": f["properties"]["population"],
                "AREA_KM2": f["properties"]["area_km2"],
                "ELEVATION": f["properties"]["elevation"],
                "TIER": f["properties"]["access_tier"],
                "TIMESTAMP": f["properties"]["timestamp"],
            }
            for f in provinces_fc["features"]
        ],
    )
    pstem.with_suffix(".prj").write_text(ESRI_WGS84_PRJ, encoding="ascii")
    pstem.with_suffix(".cpg").write_text("UTF-8", encoding="ascii")


def generate_csv(sample_dir: Path, cities_fc: dict[str, Any]) -> None:
    csv_path = sample_dir / "sample_cities.csv"
    with csv_path.open("w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(
            ["code", "name", "name_zh", "country", "category", "population", "elevation", "lon", "lat", "wkt", "timestamp"]
        )
        for feat in cities_fc["features"]:
            p = feat["properties"]
            lon, lat = feat["geometry"]["coordinates"]
            writer.writerow(
                [
                    p["code"], p["name"], p["name_zh"], p["country"], p["category"],
                    p["population"], p["elevation"], lon, lat, f"POINT ({lon} {lat})", p["timestamp"],
                ]
            )


# ---------------------------------------------------------------------------
# Verification suite
# ---------------------------------------------------------------------------

def verify_all(assets_root: Path) -> None:
    sample_dir = assets_root / "sample_data"
    basemap_dir = assets_root / "basemap"

    # 1. GeoJSON + Shapely topological validity
    from shapely.geometry import shape

    for gj_path in [
        basemap_dir / "world_outline.geojson",
        sample_dir / "cities.geojson",
        sample_dir / "roads.geojson",
        sample_dir / "provinces.geojson",
    ]:
        data = json.loads(gj_path.read_text(encoding="utf-8"))
        assert data["type"] == "FeatureCollection", f"Bad GeoJSON type in {gj_path}"
        assert len(data["features"]) > 0, f"Empty FeatureCollection in {gj_path}"
        for feat in data["features"]:
            geom = shape(feat["geometry"])
            assert geom.is_valid, f"Invalid geometry in {gj_path} feature {feat.get('id')}"
            assert not geom.is_empty, f"Empty geometry in {gj_path} feature {feat.get('id')}"
        print(f"  [OK] GeoJSON topology valid: {gj_path.name} ({len(data['features'])} features)")

    # 2. GeoTIFF verification via rasterio
    import rasterio

    spec = json.loads((sample_dir / "sample_raster_spec.json").read_text(encoding="utf-8"))
    with rasterio.open(sample_dir / "sample_dem.tif") as ds:
        assert ds.width == 64 and ds.height == 64 and ds.count == 1
        assert ds.dtypes[0] == "float32"
        assert ds.crs.to_epsg() == 4326
        assert abs(ds.bounds.left - 110.0) < 1e-6 and abs(ds.bounds.right - 118.0) < 1e-6
        assert abs(ds.bounds.bottom - 31.0) < 1e-6 and abs(ds.bounds.top - 39.0) < 1e-6
        assert ds.nodata == -9999.0
        arr = ds.read(1)
        for probe in spec["rasters"][0]["probes"]:
            actual = float(arr[probe["row"], probe["col"]])
            assert abs(actual - probe["expected_dem"]) < 1e-3, (
                f"DEM probe mismatch at {probe['name']}: {actual} vs {probe['expected_dem']}"
            )
        print(f"  [OK] GeoTIFF verified via rasterio: sample_dem.tif (Float32, EPSG:4326, bounds={tuple(ds.bounds)})")

    with rasterio.open(sample_dir / "sample_rgb.tif") as ds:
        assert ds.width == 64 and ds.height == 64 and ds.count == 3
        assert ds.dtypes == ("uint8", "uint8", "uint8")
        assert ds.crs.to_epsg() == 4326
        arr = ds.read()
        assert arr.shape == (3, 64, 64) and arr.max() > 200
        print(f"  [OK] GeoTIFF verified via rasterio: sample_rgb.tif (3xUInt8 Deflate, EPSG:4326)")

    # 3. GeoPackage verification via sqlite3 + shapely WKB parsing
    from shapely import wkb as shapely_wkb

    conn = sqlite3.connect(str(sample_dir / "sample_geodata.gpkg"))
    cur = conn.cursor()
    app_id = cur.execute("PRAGMA application_id").fetchone()[0]
    user_ver = cur.execute("PRAGMA user_version").fetchone()[0]
    assert app_id == 0x47504B47, f"Bad GPKG application_id: {hex(app_id)}"
    assert user_ver == 10300, f"Bad GPKG user_version: {user_ver}"
    tables = [r[0] for r in cur.execute("SELECT table_name FROM gpkg_contents ORDER BY table_name").fetchall()]
    assert tables == ["cities", "provinces", "roads"], f"Unexpected GPKG layers: {tables}"
    for tbl, expected_cnt in [("cities", 24), ("roads", 12), ("provinces", 16)]:
        rows = cur.execute(f"SELECT fid, geom FROM {tbl}").fetchall()
        assert len(rows) == expected_cnt, f"GPKG {tbl} count mismatch"
        for _fid, blob in rows:
            assert blob[:2] == b"GP" and blob[2] == 0 and blob[3] == 0x03
            srs = struct.unpack("<i", blob[4:8])[0]
            assert srs == 4326
            g = shapely_wkb.loads(blob[40:])
            assert g.is_valid and not g.is_empty
    conn.close()
    print("  [OK] GeoPackage 1.3 verified (header, metadata, WKB + envelopes for cities/roads/provinces)")

    # 4. Shapefile binary structure verification (.shp, .shx, .dbf, .prj, .cpg)
    for stem_name, expected_type, expected_count in [("sample_cities", 1, 24), ("sample_provinces", 5, 16)]:
        stem = sample_dir / stem_name
        shp = stem.with_suffix(".shp").read_bytes()
        shx = stem.with_suffix(".shx").read_bytes()
        dbf = stem.with_suffix(".dbf").read_bytes()
        assert struct.unpack(">i", shp[0:4])[0] == 9994
        assert struct.unpack(">i", shp[24:28])[0] * 2 == len(shp)
        assert struct.unpack("<2i", shp[28:36]) == (1000, expected_type)
        assert struct.unpack(">i", shx[24:28])[0] * 2 == len(shx)
        assert (len(shx) - 100) // 8 == expected_count
        dbf_recs, dbf_hdr_len, dbf_rec_len = struct.unpack("<IHH", dbf[4:12])
        assert dbf_recs == expected_count
        assert len(dbf) == dbf_hdr_len + dbf_recs * dbf_rec_len + 1
        assert dbf[-1] == 0x1A
        assert stem.with_suffix(".prj").exists() and stem.with_suffix(".cpg").read_text(encoding="ascii") == "UTF-8"
        print(f"  [OK] Shapefile verified: {stem_name}.shp/.shx/.dbf/.prj/.cpg ({expected_count} records, type={expected_type})")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate offline basemap & sample data fixtures.")
    parser.add_argument("--verify", action="store_true", help="Run full verification checks")
    args = parser.parse_args()

    assets_root = Path(__file__).resolve().parents[1]
    basemap_dir = assets_root / "basemap"
    sample_dir = assets_root / "sample_data"
    basemap_dir.mkdir(parents=True, exist_ok=True)
    sample_dir.mkdir(parents=True, exist_ok=True)

    world_fc = build_world_outline()
    (basemap_dir / "world_outline.geojson").write_text(
        json.dumps(world_fc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (basemap_dir / "basemap_style.json").write_text(
        json.dumps(build_basemap_style(), indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )

    cities_fc = build_cities()
    roads_fc = build_roads()
    provinces_fc = build_provinces()

    (sample_dir / "cities.geojson").write_text(
        json.dumps(cities_fc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (sample_dir / "roads.geojson").write_text(
        json.dumps(roads_fc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (sample_dir / "provinces.geojson").write_text(
        json.dumps(provinces_fc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )

    generate_sample_rasters(sample_dir)
    generate_geopackage(sample_dir / "sample_geodata.gpkg", cities_fc, roads_fc, provinces_fc)
    generate_shapefiles(sample_dir, cities_fc, provinces_fc)
    generate_csv(sample_dir, cities_fc)

    print("Generated all basemap, GeoJSON, GeoTIFF, GeoPackage, Shapefile, and CSV fixtures.")
    if args.verify:
        verify_all(assets_root)


if __name__ == "__main__":
    main()
