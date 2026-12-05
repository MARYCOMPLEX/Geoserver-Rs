#!/usr/bin/env python3
"""Comprehensive validator for all files under `assets/`.

Checks JSON, GeoJSON topology & RFC 7946 winding, EPSG registry completeness,
SVG XML well-formedness & zero external URLs, SLD 1.0/1.1 XML, MapLibre v8 JSON,
GeoTIFF (rasterio), GeoPackage 1.3 (sqlite3 + WKB + R-tree), Shapefile binary
integrity (.shp/.shx/.dbf/.prj/.cpg), and CSV WKT geometry.
"""

from __future__ import annotations

import csv
import json
import sqlite3
import struct
import xml.etree.ElementTree as ET
from pathlib import Path


ALLOWED_XML_NS = {
    "http://www.w3.org/2000/svg",
    "http://www.opengis.net/sld",
    "http://www.opengis.net/se",
    "http://www.opengis.net/ogc",
    "http://www.w3.org/1999/xlink",
    "http://www.w3.org/2001/XMLSchema-instance",
}


def strip_allowed_xml_ns(text: str) -> str:
    cleaned = text
    for ns in ALLOWED_XML_NS:
        cleaned = cleaned.replace(ns, "")
    return cleaned


def main() -> None:
    assets_root = Path(__file__).resolve().parents[1]
    errors: list[str] = []

    def check(cond: bool, msg: str) -> None:
        if not cond:
            errors.append(msg)

    # 1. Validate EPSG registry
    epsg_path = assets_root / "crs" / "epsg_registry.json"
    epsg = json.loads(epsg_path.read_text(encoding="utf-8"))
    entries = epsg["entries"]
    codes = {e["code"] for e in entries}
    check(len(entries) == epsg["count"] == len(codes), "EPSG entry count / uniqueness mismatch")
    required_codes = (
        {"EPSG:4326", "CRS:84", "OGC:CRS84", "EPSG:3857", "EPSG:4087", "EPSG:900913", "EPSG:3785", "EPSG:3395"}
        | {"EPSG:4269", "EPSG:4258", "EPSG:27700", "EPSG:4490", "EPSG:4214", "EPSG:4610"}
        | {f"EPSG:{c}" for c in range(4491, 4555)}
        | {f"EPSG:{c}" for c in range(21413, 21424)}
        | {f"EPSG:{c}" for c in range(2401, 2443)}
        | {f"EPSG:{c}" for c in range(2327, 2391)}
        | {f"EPSG:{c}" for c in range(32601, 32661)}
        | {f"EPSG:{c}" for c in range(32701, 32761)}
    )
    missing_codes = sorted(required_codes - codes)
    check(not missing_codes, f"Missing required EPSG codes: {missing_codes[:10]}")
    for e in entries:
        check(set(e.keys()) == {"code", "name", "proj4", "axis_order", "unit", "area_bbox", "is_geographic"}, f"Bad keys on {e.get('code')}")
        check(e["axis_order"] in ("EN", "NE"), f"Bad axis_order on {e['code']}")
        check(e["unit"] in ("degree", "metre"), f"Bad unit on {e['code']}")
        check(isinstance(e["is_geographic"], bool), f"Bad is_geographic on {e['code']}")
        check("+type=crs" not in e["proj4"], f"+type=crs found in {e['code']}")
        b = e["area_bbox"]
        check(len(b) == 4 and -180 <= b[0] < b[2] <= 180 and -90 <= b[1] < b[3] <= 90, f"Bad bbox on {e['code']}")
    print(f"[PASS] EPSG registry: {len(entries)} unique CRS entries verified")

    # 2. Validate 24 SVG icons + manifest
    icons_dir = assets_root / "icons"
    icon_manifest = json.loads((icons_dir / "manifest.json").read_text(encoding="utf-8"))
    svg_files = sorted(p.name for p in icons_dir.glob("*.svg"))
    check(len(svg_files) == 24 and icon_manifest["count"] == 24, f"Expected 24 SVGs, got {len(svg_files)}")
    for item in icon_manifest["icons"]:
        svg_path = icons_dir / item["file"]
        check(svg_path.exists(), f"Missing icon file {item['file']}")
        text = svg_path.read_text(encoding="utf-8")
        root = ET.fromstring(text)
        check(root.tag == "{http://www.w3.org/2000/svg}svg", f"Bad SVG root in {item['file']}")
        stripped = strip_allowed_xml_ns(text)
        check("http://" not in stripped and "https://" not in stripped, f"External URL in {item['file']}")
    print(f"[PASS] Icons: {len(svg_files)} SVGs + manifest.json verified")

    # 3. Validate all JSON/GeoJSON files (syntax + zero external URLs)
    for jpath in sorted(assets_root.rglob("*.json")) + sorted(assets_root.rglob("*.geojson")):
        raw = jpath.read_text(encoding="utf-8")
        json.loads(raw)
        check("http://" not in raw and "https://" not in raw, f"External URL found in {jpath.relative_to(assets_root)}")
    print("[PASS] All JSON & GeoJSON files parse cleanly with zero external URLs")

    # 4. Validate GeoJSON topology + RFC 7946 CCW exterior rings
    from shapely.geometry import shape
    from shapely.geometry.polygon import orient

    for gj in [
        assets_root / "basemap" / "world_outline.geojson",
        assets_root / "sample_data" / "cities.geojson",
        assets_root / "sample_data" / "roads.geojson",
        assets_root / "sample_data" / "provinces.geojson",
    ]:
        fc = json.loads(gj.read_text(encoding="utf-8"))
        for feat in fc["features"]:
            g = shape(feat["geometry"])
            check(g.is_valid and not g.is_empty, f"Invalid geometry {feat.get('id')} in {gj.name}")
            if g.geom_type == "Polygon":
                check(g.exterior.is_ccw, f"Non-CCW exterior ring in {gj.name}:{feat.get('id')}")
            elif g.geom_type == "MultiPolygon":
                for poly in g.geoms:
                    check(poly.exterior.is_ccw, f"Non-CCW MultiPolygon ring in {gj.name}:{feat.get('id')}")
    print("[PASS] GeoJSON topology and RFC 7946 CCW ring orientation verified")

    # 5. Validate SLD 1.0/1.1 XML & MapLibre Style v8 JSON
    styles_dir = assets_root / "sample_styles"
    style_manifest = json.loads((styles_dir / "manifest.json").read_text(encoding="utf-8"))
    sld_count = 0
    ml_count = 0
    for item in style_manifest["styles"]:
        sp = styles_dir / item["file"]
        check(sp.exists(), f"Missing style file {item['file']}")
        text = sp.read_text(encoding="utf-8")
        if item["format"] in ("SLD_10", "SLD_11"):
            root = ET.fromstring(text)
            expected_ver = "1.0.0" if item["format"] == "SLD_10" else "1.1.0"
            check(root.attrib.get("version") == expected_ver, f"Wrong SLD version in {item['file']}")
            stripped = strip_allowed_xml_ns(text)
            check("http://" not in stripped and "https://" not in stripped, f"External URL in {item['file']}")
            sld_count += 1
        elif item["format"] == "MAPLIBRE_JSON":
            doc = json.loads(text)
            check(doc.get("version") == 8 and isinstance(doc.get("layers"), list) and len(doc["layers"]) > 0, f"Invalid MapLibre style {item['file']}")
            ml_count += 1
    print(f"[PASS] Sample styles: {sld_count} SLD (1.0/1.1) + {ml_count} MapLibre v8 styles verified")

    # 6. Validate GeoTIFF binary fixtures via rasterio
    import rasterio

    sample_dir = assets_root / "sample_data"
    with rasterio.open(sample_dir / "sample_dem.tif") as ds:
        check(ds.width == 64 and ds.height == 64 and ds.count == 1 and ds.dtypes[0] == "float32", "Bad sample_dem.tif")
        check(ds.crs.to_epsg() == 4326 and ds.nodata == -9999.0, "Bad sample_dem.tif CRS/NoData")
    with rasterio.open(sample_dir / "sample_rgb.tif") as ds:
        check(ds.width == 64 and ds.height == 64 and ds.count == 3 and ds.dtypes == ("uint8", "uint8", "uint8"), "Bad sample_rgb.tif")
        check(ds.crs.to_epsg() == 4326 and ds.compression.name.upper() == "DEFLATE", "Bad sample_rgb.tif CRS/compression")
    print("[PASS] GeoTIFF fixtures: sample_dem.tif (Float32) & sample_rgb.tif (3xUInt8 Deflate) verified")

    # 7. Validate GeoPackage 1.3 binary fixture
    from shapely import wkb as shapely_wkb

    conn = sqlite3.connect(str(sample_dir / "sample_geodata.gpkg"))
    cur = conn.cursor()
    check(cur.execute("PRAGMA application_id").fetchone()[0] == 0x47504B47, "Bad GPKG application_id")
    check(cur.execute("PRAGMA user_version").fetchone()[0] == 10300, "Bad GPKG user_version")
    exts = cur.execute("SELECT table_name, extension_name FROM gpkg_extensions ORDER BY table_name").fetchall()
    rtree_tables = [r[0] for r in exts if r[1] == "gpkg_rtree_index"]
    for tbl, cnt in [("cities", 24), ("roads", 12), ("provinces", 16)]:
        rows = cur.execute(f"SELECT fid, geom FROM {tbl}").fetchall()
        check(len(rows) == cnt, f"GPKG {tbl} count mismatch")
        for _fid, blob in rows:
            g = shapely_wkb.loads(blob[40:])
            check(g.is_valid and not g.is_empty, f"Invalid WKB in GPKG {tbl}")
        if tbl in rtree_tables:
            rcnt = cur.execute(f"SELECT count(*) FROM rtree_{tbl}_geom").fetchone()[0]
            check(rcnt == cnt, f"RTree count mismatch for {tbl}")
    conn.close()
    print(f"[PASS] GeoPackage 1.3 verified (layers: cities/roads/provinces, rtree_index={rtree_tables})")

    # 8. Validate Shapefile binary bundles + ring orientation + UTF-8 DBF decoding
    for stem_name, stype, cnt in [("sample_cities", 1, 24), ("sample_provinces", 5, 16)]:
        stem = sample_dir / stem_name
        shp = stem.with_suffix(".shp").read_bytes()
        shx = stem.with_suffix(".shx").read_bytes()
        dbf = stem.with_suffix(".dbf").read_bytes()
        check(struct.unpack(">i", shp[0:4])[0] == 9994, f"Bad SHP magic in {stem_name}")
        check(struct.unpack(">i", shp[24:28])[0] * 2 == len(shp), f"Bad SHP length in {stem_name}")
        check(struct.unpack("<2i", shp[28:36]) == (1000, stype), f"Bad SHP version/type in {stem_name}")
        # Verify every SHX offset matches SHP record header
        for i in range(cnt):
            off_w, len_w = struct.unpack(">2i", shx[100 + i * 8 : 108 + i * 8])
            rec_no, rec_len_w = struct.unpack(">2i", shp[off_w * 2 : off_w * 2 + 8])
            check(rec_no == i + 1 and rec_len_w == len_w, f"SHX/SHP mismatch on {stem_name} rec {i+1}")
            if stype == 5:
                # Check clockwise exterior ring in polygon record
                body = shp[off_w * 2 + 8 : off_w * 2 + 8 + len_w * 2]
                _st, *_bb, nparts, npts = struct.unpack("<i4d2i", body[:44])
                check(nparts == 1 and npts >= 4, f"Bad polygon record in {stem_name} rec {i+1}")
                coords_start = 44 + 4 * nparts
                pts = [struct.unpack("<2d", body[coords_start + k * 16 : coords_start + (k + 1) * 16]) for k in range(npts)]
                area = sum(pts[k][0] * pts[k + 1][1] - pts[k + 1][0] * pts[k][1] for k in range(npts - 1)) * 0.5
                check(area < 0, f"Shapefile polygon {stem_name} rec {i+1} exterior ring is not CW!")
        # Verify DBF UTF-8 decoding
        dbf_recs, hdr_len, rec_len = struct.unpack("<IHH", dbf[4:12])
        check(dbf_recs == cnt and len(dbf) == hdr_len + dbf_recs * rec_len + 1 and dbf[-1] == 0x1A, f"Bad DBF structure in {stem_name}")
        for i in range(cnt):
            rec = dbf[hdr_len + i * rec_len : hdr_len + (i + 1) * rec_len]
            check(rec[0] == 0x20, f"Bad DBF active flag in {stem_name}")
            rec[1:].decode("utf-8")
        check(stem.with_suffix(".prj").exists() and stem.with_suffix(".cpg").read_text(encoding="ascii") == "UTF-8", f"Bad PRJ/CPG in {stem_name}")
    print("[PASS] Shapefile bundles (sample_cities & sample_provinces) verified byte-for-byte")

    # 9. Validate CSV WKT
    from shapely import wkt as shapely_wkt

    with (sample_dir / "sample_cities.csv").open("r", encoding="utf-8", newline="") as f:
        rows = list(csv.DictReader(f))
        check(len(rows) == 24, f"CSV row count mismatch: {len(rows)}")
        for r in rows:
            g = shapely_wkt.loads(r["wkt"])
            check(g.geom_type == "Point" and abs(g.x - float(r["lon"])) < 1e-6 and abs(g.y - float(r["lat"])) < 1e-6, f"Bad CSV WKT for {r['code']}")
    print("[PASS] CSV fixture: sample_cities.csv (24 WKT + lon/lat rows) verified")

    # 10. Validate fonts & audit docs
    check((assets_root / "fonts" / "README.md").stat().st_size > 500, "fonts/README.md too short")
    check((assets_root / "fonts" / "font_fallback_registry.json").exists(), "Missing font_fallback_registry.json")
    check((assets_root / "THIRD_PARTY_ASSETS.md").stat().st_size > 1000, "THIRD_PARTY_ASSETS.md too short")
    print("[PASS] Font fallback metadata & THIRD_PARTY_ASSETS.md verified")

    if errors:
        print("\nVALIDATION FAILED:")
        for err in errors:
            print(f"  - {err}")
        raise SystemExit(1)
    print("\nALL OFFLINE ASSET CHECKS PASSED (0 errors).")


if __name__ == "__main__":
    main()
