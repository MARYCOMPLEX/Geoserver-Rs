#!/usr/bin/env python3
"""Deterministic clean-room generator for GeoServer-RS cartographic SVG icons.

Generates 24 crisp, original geometric & cartographic SVGs (MIT / CC0-1.0)
in `assets/icons/` alongside `assets/icons/manifest.json`, and validates
every SVG as well-formed XML with zero external references.
"""

from __future__ import annotations

import json
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

SVG_NS = "http://www.w3.org/2000/svg"

ICONS: list[dict[str, Any]] = [
    {
        "id": "marker-circle",
        "title": "Circle Marker",
        "title_zh": "圆形点标",
        "category": "marker",
        "tags": ["point", "circle", "marker", "basic"],
        "default_color": "#2563EB",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="12" r="9" fill="#2563EB" stroke="#FFFFFF" stroke-width="2"/>'
            '<circle cx="12" cy="12" r="3" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "marker-pin",
        "title": "Map Pin",
        "title_zh": "图钉定位点",
        "category": "marker",
        "tags": ["point", "pin", "location", "marker"],
        "default_color": "#DC2626",
        "anchor": [0.5, 0.92],
        "body": (
            '<path d="M12 2C7.58 2 4 5.58 4 10c0 5.25 8 12 8 12s8-6.75 8-12c0-4.42-3.58-8-8-8z" '
            'fill="#DC2626" stroke="#FFFFFF" stroke-width="1.5" stroke-linejoin="round"/>'
            '<circle cx="12" cy="10" r="3" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "marker-square",
        "title": "Square Marker",
        "title_zh": "方形测点",
        "category": "marker",
        "tags": ["point", "square", "survey", "marker"],
        "default_color": "#0D9488",
        "anchor": [0.5, 0.5],
        "body": (
            '<rect x="4" y="4" width="16" height="16" rx="2" fill="#0D9488" '
            'stroke="#FFFFFF" stroke-width="2"/>'
            '<rect x="9.5" y="9.5" width="5" height="5" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "marker-diamond",
        "title": "Diamond Marker",
        "title_zh": "菱形点标",
        "category": "marker",
        "tags": ["point", "diamond", "marker", "poi"],
        "default_color": "#7C3AED",
        "anchor": [0.5, 0.5],
        "body": (
            '<polygon points="12,2 22,12 12,22 2,12" fill="#7C3AED" '
            'stroke="#FFFFFF" stroke-width="1.8" stroke-linejoin="round"/>'
            '<polygon points="12,8 16,12 12,16 8,12" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "marker-triangle",
        "title": "Triangulation Station",
        "title_zh": "三角测量控制点",
        "category": "marker",
        "tags": ["point", "triangle", "geodetic", "control"],
        "default_color": "#EA580C",
        "anchor": [0.5, 0.65],
        "body": (
            '<polygon points="12,3 21.5,19.5 2.5,19.5" fill="#EA580C" '
            'stroke="#FFFFFF" stroke-width="1.8" stroke-linejoin="round"/>'
            '<circle cx="12" cy="14" r="2.2" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "marker-star",
        "title": "Star Marker",
        "title_zh": "星形标注点",
        "category": "marker",
        "tags": ["point", "star", "highlight", "landmark"],
        "default_color": "#D97706",
        "anchor": [0.5, 0.5],
        "body": (
            '<polygon points="12,2.5 14.9,8.4 21.4,9.3 16.7,13.9 17.8,20.4 12,17.3 '
            '6.2,20.4 7.3,13.9 2.6,9.3 9.1,8.4" fill="#D97706" '
            'stroke="#FFFFFF" stroke-width="1.4" stroke-linejoin="round"/>'
        ),
    },
    {
        "id": "city",
        "title": "City",
        "title_zh": "城市",
        "category": "settlement",
        "tags": ["city", "urban", "settlement", "town"],
        "default_color": "#1E293B",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="12" r="8" fill="#FFFFFF" stroke="#1E293B" stroke-width="2.2"/>'
            '<circle cx="12" cy="12" r="4" fill="#1E293B"/>'
        ),
    },
    {
        "id": "capital",
        "title": "Capital City",
        "title_zh": "首都/省会",
        "category": "settlement",
        "tags": ["capital", "city", "admin", "star"],
        "default_color": "#B91C1C",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="12" r="9.5" fill="#FFFFFF" stroke="#B91C1C" stroke-width="2"/>'
            '<polygon points="12,5 13.9,9.3 18.6,9.8 15,12.9 16.1,17.5 12,15.1 '
            '7.9,17.5 9,12.9 5.4,9.8 10.1,9.3" fill="#B91C1C"/>'
        ),
    },
    {
        "id": "port",
        "title": "Port / Harbor",
        "title_zh": "港口码头",
        "category": "transport",
        "tags": ["port", "harbor", "maritime", "anchor"],
        "default_color": "#0369A1",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="5.5" r="2.2" fill="none" stroke="#0369A1" stroke-width="2"/>'
            '<line x1="12" y1="7.7" x2="12" y2="19.5" stroke="#0369A1" stroke-width="2.2" stroke-linecap="round"/>'
            '<line x1="7.5" y1="10.5" x2="16.5" y2="10.5" stroke="#0369A1" stroke-width="2.2" stroke-linecap="round"/>'
            '<path d="M5 14.5c0 3.8 3.1 6.5 7 6.5s7-2.7 7-6.5" fill="none" stroke="#0369A1" stroke-width="2.2" stroke-linecap="round"/>'
            '<polygon points="5,13 3,16 7,15.5" fill="#0369A1"/>'
            '<polygon points="19,13 21,16 17,15.5" fill="#0369A1"/>'
        ),
    },
    {
        "id": "airport",
        "title": "Airport",
        "title_zh": "机场",
        "category": "transport",
        "tags": ["airport", "aviation", "flight", "transport"],
        "default_color": "#1D4ED8",
        "anchor": [0.5, 0.5],
        "body": (
            '<path d="M12 2.5l1.6 6.2 7.4 3.3v2l-7.4-1.4v4.4l2.9 2v1.5L12 19.3l-4.5 1.2V19l2.9-2v-4.4L3 14v-2l7.4-3.3L12 2.5z" '
            'fill="#1D4ED8" stroke="#FFFFFF" stroke-width="0.9" stroke-linejoin="round"/>'
        ),
    },
    {
        "id": "railway",
        "title": "Railway Station",
        "title_zh": "铁路车站",
        "category": "transport",
        "tags": ["railway", "train", "station", "transit"],
        "default_color": "#334155",
        "anchor": [0.5, 0.5],
        "body": (
            '<rect x="6" y="3.5" width="12" height="13" rx="2.5" fill="#334155"/>'
            '<rect x="8" y="5.5" width="8" height="4.5" rx="0.8" fill="#E2E8F0"/>'
            '<circle cx="9" cy="13.5" r="1.2" fill="#F8FAFC"/>'
            '<circle cx="15" cy="13.5" r="1.2" fill="#F8FAFC"/>'
            '<line x1="8.5" y1="16.5" x2="6" y2="20.5" stroke="#334155" stroke-width="2" stroke-linecap="round"/>'
            '<line x1="15.5" y1="16.5" x2="18" y2="20.5" stroke="#334155" stroke-width="2" stroke-linecap="round"/>'
            '<line x1="7" y1="19" x2="17" y2="19" stroke="#334155" stroke-width="1.6"/>'
        ),
    },
    {
        "id": "highway",
        "title": "Highway Shield",
        "title_zh": "高速公路盾标",
        "category": "transport",
        "tags": ["highway", "road", "shield", "route"],
        "default_color": "#15803D",
        "anchor": [0.5, 0.5],
        "body": (
            '<path d="M4 5.5C4 4.4 4.9 3.5 6 3.5h12c1.1 0 2 .9 2 2v8.2c0 3.7-3.4 6.4-8 7.8-4.6-1.4-8-4.1-8-7.8V5.5z" '
            'fill="#15803D" stroke="#FFFFFF" stroke-width="1.6"/>'
            '<rect x="5" y="4.5" width="14" height="3.2" fill="#DC2626"/>'
            '<line x1="8" y1="12.5" x2="16" y2="12.5" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"/>'
            '<line x1="10" y1="16" x2="14" y2="16" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round"/>'
        ),
    },
    {
        "id": "mountain",
        "title": "Mountain Peak",
        "title_zh": "山峰高程点",
        "category": "nature",
        "tags": ["mountain", "peak", "terrain", "elevation"],
        "default_color": "#57534E",
        "anchor": [0.5, 0.8],
        "body": (
            '<polygon points="2.5,19.5 10.5,5.5 16.5,15.5 19,12 22,19.5" '
            'fill="#57534E" stroke="#FFFFFF" stroke-width="1.2" stroke-linejoin="round"/>'
            '<polygon points="10.5,5.5 12.8,9.5 11.2,10.5 10.3,9.2 8.7,10.4 8.1,9.6" fill="#FFFFFF"/>'
        ),
    },
    {
        "id": "tree",
        "title": "Forest / Tree",
        "title_zh": "林地树木",
        "category": "nature",
        "tags": ["tree", "forest", "vegetation", "woodland"],
        "default_color": "#16A34A",
        "anchor": [0.5, 0.88],
        "body": (
            '<polygon points="12,2.5 18.5,11 14.8,11 19.5,17 4.5,17 9.2,11 5.5,11" '
            'fill="#16A34A" stroke="#FFFFFF" stroke-width="1" stroke-linejoin="round"/>'
            '<rect x="10.4" y="17" width="3.2" height="4.5" rx="0.5" fill="#78350F"/>'
        ),
    },
    {
        "id": "water",
        "title": "Water / Hydrology",
        "title_zh": "水文站点",
        "category": "nature",
        "tags": ["water", "hydrology", "spring", "river"],
        "default_color": "#0284C7",
        "anchor": [0.5, 0.6],
        "body": (
            '<path d="M12 2.8C12 2.8 5.5 10.2 5.5 14.7A6.5 6.5 0 0 0 18.5 14.7C18.5 10.2 12 2.8 12 2.8z" '
            'fill="#0284C7" stroke="#FFFFFF" stroke-width="1.4" stroke-linejoin="round"/>'
            '<path d="M9.5 15a2.5 2.5 0 0 0 2.5 2.5" fill="none" stroke="#E0F2FE" stroke-width="1.6" stroke-linecap="round"/>'
        ),
    },
    {
        "id": "hospital",
        "title": "Hospital",
        "title_zh": "医院",
        "category": "poi",
        "tags": ["hospital", "medical", "health", "emergency"],
        "default_color": "#DC2626",
        "anchor": [0.5, 0.5],
        "body": (
            '<rect x="3" y="3" width="18" height="18" rx="3.5" fill="#FFFFFF" '
            'stroke="#DC2626" stroke-width="2"/>'
            '<rect x="10" y="6.5" width="4" height="11" rx="0.6" fill="#DC2626"/>'
            '<rect x="6.5" y="10" width="11" height="4" rx="0.6" fill="#DC2626"/>'
        ),
    },
    {
        "id": "school",
        "title": "School / University",
        "title_zh": "学校教育",
        "category": "poi",
        "tags": ["school", "education", "university", "campus"],
        "default_color": "#4F46E5",
        "anchor": [0.5, 0.5],
        "body": (
            '<polygon points="12,4 22,9 12,14 2,9" fill="#4F46E5"/>'
            '<path d="M6.5 11.8v4.5c0 1.4 2.5 2.7 5.5 2.7s5.5-1.3 5.5-2.7v-4.5L12 14.8l-5.5-3z" fill="#6366F1"/>'
            '<line x1="20" y1="10" x2="20" y2="16.5" stroke="#4F46E5" stroke-width="1.8" stroke-linecap="round"/>'
            '<circle cx="20" cy="17.2" r="1.2" fill="#4F46E5"/>'
        ),
    },
    {
        "id": "building",
        "title": "Civic Building",
        "title_zh": "公共建筑",
        "category": "poi",
        "tags": ["building", "government", "landmark", "civic"],
        "default_color": "#475569",
        "anchor": [0.5, 0.85],
        "body": (
            '<rect x="5" y="4" width="14" height="16.5" rx="1" fill="#475569"/>'
            '<rect x="7.5" y="6.5" width="2.5" height="2.5" fill="#F8FAFC"/>'
            '<rect x="14" y="6.5" width="2.5" height="2.5" fill="#F8FAFC"/>'
            '<rect x="7.5" y="11" width="2.5" height="2.5" fill="#F8FAFC"/>'
            '<rect x="14" y="11" width="2.5" height="2.5" fill="#F8FAFC"/>'
            '<rect x="10.2" y="15.5" width="3.6" height="5" fill="#CBD5E1"/>'
        ),
    },
    {
        "id": "park",
        "title": "Park / Reserve",
        "title_zh": "公园保护区",
        "category": "nature",
        "tags": ["park", "reserve", "green", "recreation"],
        "default_color": "#059669",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="12" r="9.5" fill="#ECFDF5" stroke="#059669" stroke-width="1.8"/>'
            '<path d="M12 6c-3.2 0-5 2.4-5 5.2 0 2.2 1.6 3.8 4 4.1V18h2v-2.7c2.4-.3 4-1.9 4-4.1C17 8.4 15.2 6 12 6z" fill="#059669"/>'
        ),
    },
    {
        "id": "danger",
        "title": "Hazard / Warning",
        "title_zh": "危险警示",
        "category": "hazard",
        "tags": ["danger", "hazard", "warning", "alert"],
        "default_color": "#EAB308",
        "anchor": [0.5, 0.65],
        "body": (
            '<polygon points="12,2.5 22,20 2,20" fill="#EAB308" stroke="#1E293B" stroke-width="1.6" stroke-linejoin="round"/>'
            '<rect x="11" y="8.5" width="2" height="6" rx="0.8" fill="#1E293B"/>'
            '<circle cx="12" cy="17" r="1.2" fill="#1E293B"/>'
        ),
    },
    {
        "id": "compass",
        "title": "North Arrow / Compass",
        "title_zh": "指北针",
        "category": "cartography",
        "tags": ["compass", "north-arrow", "decoration", "orientation"],
        "default_color": "#0F172A",
        "anchor": [0.5, 0.5],
        "body": (
            '<circle cx="12" cy="12" r="9.5" fill="#FFFFFF" stroke="#0F172A" stroke-width="1.6"/>'
            '<polygon points="12,3.5 15,12 12,10.2 9,12" fill="#DC2626"/>'
            '<polygon points="12,20.5 15,12 12,13.8 9,12" fill="#0F172A"/>'
            '<circle cx="12" cy="12" r="1.3" fill="#FFFFFF" stroke="#0F172A" stroke-width="0.9"/>'
        ),
    },
    {
        "id": "scalebar",
        "title": "Scalebar",
        "title_zh": "比例尺",
        "category": "cartography",
        "tags": ["scalebar", "measure", "decoration", "cartography"],
        "default_color": "#0F172A",
        "anchor": [0.5, 0.5],
        "body": (
            '<rect x="2" y="9.5" width="20" height="5" fill="#FFFFFF" stroke="#0F172A" stroke-width="1.5"/>'
            '<rect x="2" y="9.5" width="5" height="5" fill="#0F172A"/>'
            '<rect x="12" y="9.5" width="5" height="5" fill="#0F172A"/>'
            '<line x1="2" y1="6.5" x2="2" y2="9.5" stroke="#0F172A" stroke-width="1.5"/>'
            '<line x1="12" y1="7" x2="12" y2="9.5" stroke="#0F172A" stroke-width="1.5"/>'
            '<line x1="22" y1="6.5" x2="22" y2="9.5" stroke="#0F172A" stroke-width="1.5"/>'
        ),
    },
    {
        "id": "camera",
        "title": "Observation Sensor",
        "title_zh": "观测点/监控",
        "category": "poi",
        "tags": ["camera", "sensor", "observation", "viewpoint"],
        "default_color": "#0891B2",
        "anchor": [0.5, 0.5],
        "body": (
            '<path d="M4 8.5c0-1.1.9-2 2-2h2.2l1.2-2h5.2l1.2 2H18c1.1 0 2 .9 2 2v8.5c0 1.1-.9 2-2 2H6c-1.1 0-2-.9-2-2V8.5z" fill="#0891B2"/>'
            '<circle cx="12" cy="12.8" r="3.6" fill="#FFFFFF"/>'
            '<circle cx="12" cy="12.8" r="1.8" fill="#0891B2"/>'
        ),
    },
    {
        "id": "factory",
        "title": "Industrial Facility",
        "title_zh": "工业设施",
        "category": "poi",
        "tags": ["factory", "industry", "energy", "facility"],
        "default_color": "#64748B",
        "anchor": [0.5, 0.85],
        "body": (
            '<path d="M3 20V11l5 3v-3l5 3v-3l4 2.4V5h3v15H3z" fill="#64748B" '
            'stroke="#FFFFFF" stroke-width="0.9" stroke-linejoin="round"/>'
            '<rect x="6" y="16" width="2.2" height="2" fill="#F8FAFC"/>'
            '<rect x="10" y="16" width="2.2" height="2" fill="#F8FAFC"/>'
            '<rect x="14" y="16" width="2.2" height="2" fill="#F8FAFC"/>'
        ),
    },
]


def main() -> None:
    icons_dir = Path(__file__).resolve().parents[1] / "icons"
    icons_dir.mkdir(parents=True, exist_ok=True)

    manifest_items: list[dict[str, Any]] = []
    for item in ICONS:
        svg_text = (
            f'<svg xmlns="{SVG_NS}" viewBox="0 0 24 24" width="24" height="24" '
            f'role="img" aria-label="{item["title"]}">\n'
            f'  {item["body"]}\n'
            f"</svg>\n"
        )
        # Strict XML validation
        root = ET.fromstring(svg_text)
        assert root.tag == f"{{{SVG_NS}}}svg", f"Bad root tag in {item['id']}"
        assert "http://" not in svg_text.replace(SVG_NS, "") and "https://" not in svg_text, (
            f"Unexpected external URL in {item['id']}"
        )

        filename = f"{item['id']}.svg"
        (icons_dir / filename).write_text(svg_text, encoding="utf-8")

        manifest_items.append(
            {
                "id": item["id"],
                "file": filename,
                "title": item["title"],
                "title_zh": item["title_zh"],
                "category": item["category"],
                "tags": item["tags"],
                "viewBox": "0 0 24 24",
                "width": 24,
                "height": 24,
                "default_color": item["default_color"],
                "anchor": item["anchor"],
                "license": "CC0-1.0 OR MIT",
            }
        )

    manifest = {
        "schema_version": "1.0",
        "generated_by": "assets/scripts/generate_icons.py",
        "license": "CC0-1.0 OR MIT",
        "description": "Clean-room original geometric and cartographic SVG symbol set for GeoServer-RS",
        "count": len(manifest_items),
        "icons": manifest_items,
    }
    manifest_path = icons_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Generated {len(manifest_items)} validated SVG icons + {manifest_path}")


if __name__ == "__main__":
    main()
