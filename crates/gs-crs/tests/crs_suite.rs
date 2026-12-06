//! Comprehensive integration and property test suite for `gs-crs` (`CRS-01`..`CRS-21`).

use geo_types::{Coord, Geometry, LineString, Point, Polygon, Rect};
use gs_crs::{
    apply_domain_policy_wgs84, check_wgs84_bbox_in_domain, check_wgs84_coord_in_domain,
    compress_registry_definitions, convert_linear_units, decompress_registry_definitions,
    from_internal_en_bbox, from_internal_en_coord, normalize_longitude, parse_wkt,
    parse_wkt_to_definition, round_bbox, round_coord, round_f64, round_geometry,
    scale_denominator_ogc, scale_denominator_to_zoom, split_antimeridian_bbox,
    split_antimeridian_linestring, swap_bbox, swap_coord, swap_geometry, to_esri_wkt1,
    to_internal_en_bbox, to_internal_en_coord, to_wkt1, to_wkt2, validate_2d_crs_ref,
    validate_2d_proj4, validate_2d_wkt, wkt_to_proj4, zoom_to_scale_denominator, AxisOrder,
    AxisOrderPolicy, AxisOrderRules, CoordPrecision, CoordTransform, CrsDefinition,
    CrsIdentifierFormat, CrsRef, CrsRegistry, CrsSearchFilter, CrsUnit, DatumFamily,
    DomainCheckResult, HelmertParams, OfflineCrsRegistry, OgcProtocol, OutOfBoundsPolicy,
    ProjTransform, WktVersion, METERS_PER_FOOT, METERS_PER_US_SURVEY_FOOT, WGS84_SEMI_MAJOR_M,
};
use gs_kernel::BBox2D;
use proptest::prelude::*;
use std::f64::consts::PI;
use std::sync::Arc;

// ============================================================================
// 1. Embedded Offline EPSG Registry (`CRS-01`, `CRS-02`, `CRS-11`)
// ============================================================================

#[test]
fn embedded_registry_has_all_357_entries_and_all_compile_in_proj4rs() {
    let reg = OfflineCrsRegistry::new();
    assert_eq!(reg.embedded_count(), 357);

    let wgs84 = CrsRef::epsg(4326);
    let defs = reg.all_definitions();
    assert_eq!(defs.len(), 357);

    // Every single one of the 357 embedded entries must compile into a working proj4rs transform
    // and transform the center of its declared area_bbox back and forth cleanly.
    for def in &defs {
        let fwd = reg
            .get_proj_transform(&wgs84, &def.crs)
            .unwrap_or_else(|e| panic!("failed building 4326 -> {} ({}): {e}", def.crs, def.name));
        let inv = reg
            .get_proj_transform(&def.crs, &wgs84)
            .unwrap_or_else(|e| panic!("failed building {} -> 4326 ({}): {e}", def.crs, def.name));

        let area = def
            .area_bbox
            .unwrap_or_else(|| panic!("embedded CRS {} missing area_bbox", def.crs));
        let cx = 0.5 * (area.min_x + area.max_x);
        let cy = 0.5 * (area.min_y + area.max_y);
        let projected = fwd
            .transform_coord(Coord { x: cx, y: cy })
            .unwrap_or_else(|e| panic!("forward failed for {} at ({cx}, {cy}): {e}", def.crs));
        let back = inv
            .transform_coord(projected)
            .unwrap_or_else(|e| panic!("inverse failed for {} at {projected:?}: {e}", def.crs));

        let dlon = (back.x - cx).abs();
        let dlat = (back.y - cy).abs();
        assert!(
            dlon < 1e-6 && dlat < 1e-6,
            "round-trip drift for {} ({}): in=({cx},{cy}), back=({},{}), diff=({dlon},{dlat})",
            def.crs,
            def.name,
            back.x,
            back.y
        );
    }
}

#[test]
fn embedded_registry_contains_china_systems_and_all_120_utm_zones() {
    let reg = OfflineCrsRegistry::new();

    // Global & Web Mercator variants
    for raw in [
        "EPSG:4326",
        "CRS:84",
        "OGC:CRS84",
        "EPSG:3857",
        "EPSG:900913",
        "EPSG:3785",
        "EPSG:102100",
        "EPSG:3395",
        "EPSG:4087",
    ] {
        let crs = CrsRef::parse(raw).unwrap();
        assert!(reg.lookup(&crs).is_ok(), "missing {raw}");
    }
    // Also direct lookup with CRS:84 un-normalized CrsRef
    assert_eq!(
        reg.lookup(&CrsRef::new("CRS", "84")).unwrap().axis_order,
        AxisOrder::En
    );

    // CGCS2000 complete family: 4490 (geographic) + 4491..=4554 (6-deg & 3-deg GK zones)
    for code in 4490..=4554 {
        let def = reg
            .lookup(&CrsRef::epsg(code))
            .unwrap_or_else(|e| panic!("missing CGCS2000 EPSG:{code}: {e}"));
        assert!(
            def.name.contains("CGCS2000") || def.name.contains("China Geodetic"),
            "unexpected name for EPSG:{code}: {}",
            def.name
        );
    }

    // Beijing 1954 & Xian 1980 geographic + projected zones
    assert!(reg.lookup(&CrsRef::epsg(4214)).unwrap().is_geographic);
    assert!(!reg.lookup(&CrsRef::epsg(2436)).unwrap().is_geographic);
    assert!(reg.lookup(&CrsRef::epsg(4610)).unwrap().is_geographic);
    assert!(!reg.lookup(&CrsRef::epsg(2380)).unwrap().is_geographic);

    // All 120 WGS 84 UTM North (32601-32660) and South (32701-32760) zones
    for zone in 1..=60 {
        let n = reg.lookup(&CrsRef::epsg(32600 + zone)).unwrap();
        let s = reg.lookup(&CrsRef::epsg(32700 + zone)).unwrap();
        assert_eq!(n.axis_order, AxisOrder::En);
        assert_eq!(s.axis_order, AxisOrder::En);
        assert_eq!(n.unit, CrsUnit::Metre);
        assert_eq!(s.unit, CrsUnit::Metre);
    }

    // NAD27 Geographic (EPSG:4267) and NAD27 / UTM North zones 1N-22N (EPSG:26701..=26722, incl. 26713 Spearfish)
    let nad27 = reg.lookup(&CrsRef::epsg(4267)).unwrap();
    assert!(nad27.is_geographic);
    assert_eq!(nad27.axis_order, AxisOrder::Ne);
    for zone in 1..=22 {
        let utm = reg.lookup(&CrsRef::epsg(26700 + zone)).unwrap();
        assert!(!utm.is_geographic);
        assert_eq!(utm.axis_order, AxisOrder::En);
        assert_eq!(utm.unit, CrsUnit::Metre);
    }
    // Verify Spearfish (EPSG:26713) <-> WGS84 (EPSG:4326) & Web Mercator (EPSG:3857)
    let spearfish_tr = reg
        .get_proj_transform(&CrsRef::epsg(26713), &CrsRef::epsg(4326))
        .unwrap();
    let wgs = spearfish_tr
        .transform_coord(Coord {
            x: 590_000.0,
            y: 4_920_000.0,
        })
        .unwrap();
    assert!(
        wgs.x > -104.5 && wgs.x < -103.0,
        "unexpected lon: {}",
        wgs.x
    );
    assert!(wgs.y > 44.0 && wgs.y < 45.0, "unexpected lat: {}", wgs.y);
    let to_3857 = reg
        .get_proj_transform(&CrsRef::epsg(26713), &CrsRef::epsg(3857))
        .unwrap();
    let merc = to_3857
        .transform_coord(Coord {
            x: 590_000.0,
            y: 4_920_000.0,
        })
        .unwrap();
    assert!(merc.x.is_finite() && merc.y.is_finite());
}

#[test]
fn registry_gzip_compression_roundtrip() {
    let reg = OfflineCrsRegistry::new();
    let original = reg.all_definitions();
    let gz = compress_registry_definitions(&original).unwrap();
    let raw_json = serde_json::to_vec(&original).unwrap();
    assert!(
        gz.len() * 4 < raw_json.len(),
        "expected strong gzip compression: gz={} vs raw={}",
        gz.len(),
        raw_json.len()
    );
    let restored = decompress_registry_definitions(&gz).unwrap();
    assert_eq!(restored.len(), original.len());
    assert_eq!(restored, original);

    let snap = reg.export_compressed_snapshot().unwrap();
    assert_eq!(decompress_registry_definitions(&snap).unwrap().len(), 357);
}

// ============================================================================
// 2. CRS Identifier Parser (`CRS-03`)
// ============================================================================

#[test]
fn parses_all_ogc_crs_identifier_formats() {
    let cases = [
        (
            "EPSG:4326",
            CrsRef::epsg(4326),
            CrsIdentifierFormat::AuthorityCode,
            None,
        ),
        (
            "epsg:3857",
            CrsRef::epsg(3857),
            CrsIdentifierFormat::AuthorityCode,
            None,
        ),
        (
            "CRS:84",
            CrsRef::crs84(),
            CrsIdentifierFormat::AuthorityCode,
            None,
        ),
        (
            "OGC:CRS84",
            CrsRef::crs84(),
            CrsIdentifierFormat::AuthorityCode,
            None,
        ),
        (
            "CRS84",
            CrsRef::crs84(),
            CrsIdentifierFormat::AuthorityCode,
            None,
        ),
        (
            "urn:ogc:def:crs:EPSG::4326",
            CrsRef::epsg(4326),
            CrsIdentifierFormat::Urn,
            None,
        ),
        (
            "urn:ogc:def:crs:EPSG:9.9.1:4490",
            CrsRef::epsg(4490),
            CrsIdentifierFormat::Urn,
            Some("9.9.1"),
        ),
        (
            "urn:x-ogc:def:crs:EPSG:6.11.2:4527",
            CrsRef::epsg(4527),
            CrsIdentifierFormat::Urn,
            Some("6.11.2"),
        ),
        (
            "urn:ogc:def:crs:OGC:1.3:CRS84",
            CrsRef::crs84(),
            CrsIdentifierFormat::Urn,
            Some("1.3"),
        ),
        (
            "http://www.opengis.net/def/crs/EPSG/0/4326",
            CrsRef::epsg(4326),
            CrsIdentifierFormat::HttpUri,
            Some("0"),
        ),
        (
            "https://www.opengis.net/def/crs/OGC/1.3/CRS84",
            CrsRef::crs84(),
            CrsIdentifierFormat::HttpUri,
            Some("1.3"),
        ),
        (
            "http://www.opengis.net/gml/srs/epsg.xml#4326",
            CrsRef::epsg(4326),
            CrsIdentifierFormat::GmlLegacyUri,
            None,
        ),
    ];

    for (raw, expected_crs, expected_fmt, expected_ver) in cases {
        let parsed =
            CrsRef::parse_detailed(raw).unwrap_or_else(|e| panic!("failed to parse '{raw}': {e}"));
        assert_eq!(parsed.crs, expected_crs, "mismatch for '{raw}'");
        assert_eq!(parsed.format, expected_fmt, "format mismatch for '{raw}'");
        assert_eq!(
            parsed.version.as_deref(),
            expected_ver,
            "version mismatch for '{raw}'"
        );
        assert_eq!(CrsRef::parse(raw).unwrap(), expected_crs);
    }

    // Canonical serialization round-trip
    for crs in [CrsRef::epsg(4326), CrsRef::epsg(4490), CrsRef::crs84()] {
        assert_eq!(CrsRef::parse(&crs.to_urn()).unwrap(), crs);
        assert_eq!(CrsRef::parse(&crs.to_http_uri()).unwrap(), crs);
        assert_eq!(CrsRef::parse(&crs.to_gml_srs_name()).unwrap(), crs);
    }

    // Invalid identifiers rejected
    for bad in [
        "",
        "   ",
        "4326",
        "EPSG:",
        ":4326",
        "EPSG:43 26",
        "http://example.com/not-a-crs",
        "urn:ogc:def:crs:EPSG",
        "http://www.opengis.net/def/crs/EPSG/4326",
    ] {
        assert!(CrsRef::parse(bad).is_err(), "expected error for '{bad}'");
    }
}

// ============================================================================
// 3. Protocol-Aware Axis-Order Rules Table & Flips (`CRS-04`)
// ============================================================================

#[test]
fn protocol_axis_order_rules_matrix() {
    let reg = OfflineCrsRegistry::new();
    let rules = AxisOrderRules::new();
    let strict = AxisOrderRules::with_policy(AxisOrderPolicy::StrictAuthority);

    let p_4326_code = CrsRef::parse_detailed("EPSG:4326").unwrap();
    let p_4326_urn = CrsRef::parse_detailed("urn:ogc:def:crs:EPSG::4326").unwrap();
    let p_4326_uri = CrsRef::parse_detailed("http://www.opengis.net/def/crs/EPSG/0/4326").unwrap();
    let p_crs84_code = CrsRef::parse_detailed("CRS:84").unwrap();
    let p_crs84_uri =
        CrsRef::parse_detailed("http://www.opengis.net/def/crs/OGC/1.3/CRS84").unwrap();
    let p_3857 = CrsRef::parse_detailed("EPSG:3857").unwrap();
    let p_4527 = CrsRef::parse_detailed("EPSG:4527").unwrap();

    let ord_4326 = reg.lookup(&p_4326_code.crs).unwrap().axis_order;
    let ord_crs84 = reg.lookup(&p_crs84_code.crs).unwrap().axis_order;
    let ord_3857 = reg.lookup(&p_3857.crs).unwrap().axis_order;
    let ord_4527 = reg.lookup(&p_4527.crs).unwrap().axis_order;
    assert_eq!(ord_4326, AxisOrder::Ne);
    assert_eq!(ord_crs84, AxisOrder::En);
    assert_eq!(ord_3857, AxisOrder::En);
    assert_eq!(ord_4527, AxisOrder::Ne);

    // WMS 1.1.1: ALWAYS East-North
    assert_eq!(
        rules.resolve(OgcProtocol::Wms111, &p_4326_code, ord_4326),
        AxisOrder::En
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wms111, &p_4527, ord_4527),
        AxisOrder::En
    );

    // WMS 1.3.0: Honors authority order (4326=NE, 4527=NE, CRS:84=EN, 3857=EN)
    assert_eq!(
        rules.resolve(OgcProtocol::Wms130, &p_4326_code, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wms130, &p_4527, ord_4527),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wms130, &p_crs84_code, ord_crs84),
        AxisOrder::En
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wms130, &p_3857, ord_3857),
        AxisOrder::En
    );

    // WFS 1.1.0: EPSG:4326 shorthand -> EN, URN/HTTP URI -> NE
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs110, &p_4326_code, ord_4326),
        AxisOrder::En
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs110, &p_4326_urn, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs110, &p_4326_uri, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs110, &p_crs84_uri, ord_crs84),
        AxisOrder::En
    );

    // WFS 2.0.0: Interop vs Strict policy
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs200, &p_4326_code, ord_4326),
        AxisOrder::En
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs200, &p_4326_urn, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::Wfs200, &p_4326_uri, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        strict.resolve(OgcProtocol::Wfs200, &p_4326_code, ord_4326),
        AxisOrder::Ne
    );

    // WCS 2.0 & OGC API: honor authority axis order
    assert_eq!(
        rules.resolve(OgcProtocol::Wcs20, &p_4326_uri, ord_4326),
        AxisOrder::Ne
    );
    assert_eq!(
        rules.resolve(OgcProtocol::OgcApi, &p_crs84_uri, ord_crs84),
        AxisOrder::En
    );
    assert_eq!(
        rules.resolve(OgcProtocol::OgcApi, &p_4326_uri, ord_4326),
        AxisOrder::Ne
    );
}

#[test]
fn axis_aware_wms130_bbox_and_geometry_flip() {
    let reg = OfflineCrsRegistry::new();
    let tf = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();

    // WMS 1.3.0 EPSG:4326 BBOX is (min_lat, min_lon, max_lat, max_lon)
    let wms130_bbox = BBox2D::new(39.9, 116.3, 40.0, 116.5).unwrap();
    let merc_bbox = tf
        .transform_bbox_with_axes(wms130_bbox, AxisOrder::Ne, AxisOrder::En)
        .unwrap();

    // Beijing longitude ~116.3..116.5 => Web Mercator X ~12.94M..12.97M
    // Beijing latitude  ~39.9..40.0   => Web Mercator Y ~4.85M..4.87M
    assert!(merc_bbox.min_x > 12_940_000.0 && merc_bbox.max_x < 12_975_000.0);
    assert!(merc_bbox.min_y > 4_850_000.0 && merc_bbox.max_y < 4_870_000.0);

    // Geometry swap round-trip
    let poly = Geometry::Polygon(Polygon::new(
        LineString::from(vec![
            (116.0, 39.0),
            (117.0, 39.0),
            (117.0, 40.0),
            (116.0, 39.0),
        ]),
        vec![],
    ));
    assert_eq!(swap_geometry(&swap_geometry(&poly)), poly);
}

// ============================================================================
// 4. High-Precision Reprojection: 4326 <-> 3857 <-> CGCS2000 <-> UTM (`CRS-09`, `CRS-11`, `CRS-21`)
// ============================================================================

#[test]
fn exact_analytical_wgs84_web_mercator_precision() {
    let reg = OfflineCrsRegistry::new();
    let fwd = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    let inv = reg
        .get_proj_transform(&CrsRef::epsg(3857), &CrsRef::epsg(4326))
        .unwrap();

    let test_points: [(f64, f64); 6] = [
        (0.0, 0.0),
        (116.391_275_7, 39.906_217), // Beijing
        (-0.127_6, 51.507_2),        // London
        (151.209_3, -33.868_8),      // Sydney
        (-74.006_0, 40.712_8),       // New York
        (179.5, -84.0),              // Near corner
    ];

    for (lon, lat) in test_points {
        let expected_x = WGS84_SEMI_MAJOR_M * lon.to_radians();
        let expected_y = WGS84_SEMI_MAJOR_M * ((PI / 4.0) + lat.to_radians() / 2.0).tan().ln();

        let p = fwd.transform_coord(Coord { x: lon, y: lat }).unwrap();
        assert!(
            (p.x - expected_x).abs() < 1e-6 && (p.y - expected_y).abs() < 1e-6,
            "4326->3857 error at ({lon},{lat}): got ({},{}), expected ({expected_x},{expected_y})",
            p.x,
            p.y
        );

        let back = inv.transform_coord(p).unwrap();
        assert!(
            (back.x - lon).abs() < 1e-9 && (back.y - lat).abs() < 1e-9,
            "3857->4326 roundtrip drift at ({lon},{lat}): got ({},{})",
            back.x,
            back.y
        );
    }
}

#[test]
fn multi_hop_4326_3857_cgcs2000_4490_4527_utm_50n_roundtrip() {
    let reg = OfflineCrsRegistry::new();
    let c4326 = CrsRef::epsg(4326);
    let c3857 = CrsRef::epsg(3857);
    let c4490 = CrsRef::epsg(4490);
    let c4527 = CrsRef::epsg(4527);
    let c32650 = CrsRef::epsg(32650);

    // Verify exact central meridian behavior at (117.0°E, 40.0°N)
    let t_4490_4527 = reg.get_proj_transform(&c4490, &c4527).unwrap();
    let gk_cm = t_4490_4527
        .transform_coord(Coord { x: 117.0, y: 40.0 })
        .unwrap();
    assert!(
        (gk_cm.x - 39_500_000.0).abs() < 1e-6,
        "CGCS2000 zone 39 false easting should be 39,500,000 m, got {}",
        gk_cm.x
    );
    assert!(
        (gk_cm.y - 4_429_529.030_237).abs() < 1e-3,
        "meridian arc at 40N on GRS80 should be 4429529.030237 m, got {}",
        gk_cm.y
    );

    let t_4326_utm50 = reg.get_proj_transform(&c4326, &c32650).unwrap();
    let utm_cm = t_4326_utm50
        .transform_coord(Coord { x: 117.0, y: 40.0 })
        .unwrap();
    assert!(
        (utm_cm.x - 500_000.0).abs() < 1e-6,
        "UTM 50N false easting at CM 117E should be 500,000 m, got {}",
        utm_cm.x
    );
    assert!(
        (utm_cm.y - 4_427_757.218_625).abs() < 1e-3,
        "UTM 50N northing at 40N should be 4427757.218625 m, got {}",
        utm_cm.y
    );

    // 5-hop round-trip on Beijing Tiananmen coordinates
    let beijing = Coord {
        x: 116.391_275_7,
        y: 39.906_217,
    };
    let p_3857 = reg
        .transform(&c4326, &c3857)
        .unwrap()
        .transform_coord(beijing)
        .unwrap();
    let p_4490 = reg
        .transform(&c3857, &c4490)
        .unwrap()
        .transform_coord(p_3857)
        .unwrap();
    let p_4527 = reg
        .transform(&c4490, &c4527)
        .unwrap()
        .transform_coord(p_4490)
        .unwrap();
    let p_utm = reg
        .transform(&c4527, &c32650)
        .unwrap()
        .transform_coord(p_4527)
        .unwrap();
    let back = reg
        .transform(&c32650, &c4326)
        .unwrap()
        .transform_coord(p_utm)
        .unwrap();

    assert!(
        (back.x - beijing.x).abs() < 1e-7 && (back.y - beijing.y).abs() < 1e-7,
        "5-hop round-trip drift: start={beijing:?}, end={back:?}"
    );
}

#[test]
fn dashmap_caches_transform_instances() {
    let reg = OfflineCrsRegistry::new();
    assert_eq!(reg.transform_cache_len(), 0);

    let t1 = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    let t2 = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    assert_eq!(reg.transform_cache_len(), 1);
    assert!(Arc::ptr_eq(&t1, &t2), "DashMap should return cached Arc");

    // CRS:84 and OGC:CRS84 share canonical cache key
    let c1 = reg
        .get_proj_transform(&CrsRef::new("CRS", "84"), &CrsRef::epsg(3857))
        .unwrap();
    let c2 = reg
        .get_proj_transform(&CrsRef::crs84(), &CrsRef::epsg(3857))
        .unwrap();
    assert!(Arc::ptr_eq(&c1, &c2));
    assert_eq!(reg.transform_cache_len(), 2);

    reg.clear_transform_cache();
    assert_eq!(reg.transform_cache_len(), 0);
}

// ============================================================================
// 5. WKT1 (incl. ESRI .prj) & WKT2 Parser + Emitter Round-Trips (`CRS-05`..`CRS-08`)
// ============================================================================

#[test]
fn parses_esri_prj_and_ogc_wkt1_and_wkt2() {
    // ESRI Web Mercator Auxiliary Sphere .prj
    let esri_3857 = r#"PROJCS["WGS_1984_Web_Mercator_Auxiliary_Sphere",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Mercator_Auxiliary_Sphere"],PARAMETER["False_Easting",0.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",0.0],PARAMETER["Standard_Parallel_1",0.0],PARAMETER["Auxiliary_Sphere_Type",0.0],UNIT["Meter",1.0]]"#;
    let parsed = parse_wkt(esri_3857).unwrap();
    assert_eq!(parsed.version, WktVersion::Wkt1);
    assert!(!parsed.is_geographic);
    assert!(parsed.proj4.contains("+proj=merc"));
    assert!(parsed.proj4.contains("+nadgrids=@null"));

    // ESRI CGCS2000 Gauss-Kruger .prj
    let esri_cgcs = r#"PROJCS["CGCS2000_3_Degree_GK_Zone_39",GEOGCS["GCS_China_Geodetic_Coordinate_System_2000",DATUM["D_China_2000",SPHEROID["CGCS2000",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Gauss_Kruger"],PARAMETER["False_Easting",39500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",117.0],PARAMETER["Scale_Factor",1.0],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;
    let p_cgcs = parse_wkt_to_definition(esri_cgcs, Some(CrsRef::epsg(4527))).unwrap();
    let reg = OfflineCrsRegistry::new();
    let tf_parsed =
        ProjTransform::try_new(reg.lookup(&CrsRef::epsg(4490)).unwrap(), p_cgcs).unwrap();
    let tf_reg = reg
        .get_proj_transform(&CrsRef::epsg(4490), &CrsRef::epsg(4527))
        .unwrap();
    let a = tf_parsed
        .transform_coord(Coord { x: 116.4, y: 39.9 })
        .unwrap();
    let b = tf_reg.transform_coord(Coord { x: 116.4, y: 39.9 }).unwrap();
    assert!((a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);

    // WKT1 with US Survey Foot false easting conversion (must multiply into metres for PROJ +x_0)
    let wkt_usft = r#"PROJCS["NAD83 / Test State Plane (ftUS)",GEOGCS["NAD83",DATUM["North_American_Datum_1983",SPHEROID["GRS 1980",6378137,298.257222101]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",30],PARAMETER["central_meridian",-84],PARAMETER["scale_factor",0.9999],PARAMETER["false_easting",1000000],PARAMETER["false_northing",0],UNIT["US survey foot",0.3048006096012192]]"#;
    let p_ft = parse_wkt(wkt_usft).unwrap();
    assert_eq!(p_ft.unit, CrsUnit::UsSurveyFoot);
    assert!(p_ft.proj4.contains("+units=us-ft"));
    // +x_0 should be ~304800.6096 m, NOT 1000000 m
    let tf_usft = ProjTransform::try_new(
        reg.lookup(&CrsRef::epsg(4269)).unwrap(),
        p_ft.into_definition(Some(CrsRef::new("USER", "USFT")))
            .unwrap(),
    )
    .unwrap();
    let origin = tf_usft
        .transform_coord(Coord { x: -84.0, y: 30.0 })
        .unwrap();
    assert!(
        (origin.x - 1_000_000.0).abs() < 1e-3,
        "at natural origin in US Survey Feet, easting must equal 1,000,000 ftUS, got {}",
        origin.x
    );

    // WKT2 ISO 19162 parsing with BBOX, ORDER, and ID
    let wkt2_4326 = r#"GEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal"],AREA["World"],BBOX[-90,-180,90,180]],ID["EPSG",4326]]"#;
    let p2 = parse_wkt(wkt2_4326).unwrap();
    assert_eq!(p2.version, WktVersion::Wkt2);
    assert_eq!(p2.crs, Some(CrsRef::epsg(4326)));
    assert_eq!(p2.axis_order, AxisOrder::Ne);
    assert_eq!(p2.area_bbox, Some(BBox2D::world_wgs84()));
    assert!(wkt_to_proj4(wkt2_4326).unwrap().contains("+proj=longlat"));
}

#[test]
fn wkt1_and_wkt2_emit_and_reparse_coordinate_equivalence() {
    let reg = OfflineCrsRegistry::new();
    let wgs84 = reg.lookup(&CrsRef::epsg(4326)).unwrap();

    let test_cases: &[(u32, f64, f64)] = &[
        (4326, 116.4, 39.9),
        (3857, 116.4, 39.9),
        (4490, 116.4, 39.9),
        (4527, 116.4, 39.9),
        (2436, 116.4, 39.9),
        (2380, 105.2, 34.2),
        (32650, 116.4, 39.9),
        (32756, 151.2, -33.8),
        (27700, -0.12, 51.5), // Includes 7-param TOWGS84 / BOUNDCRS!
        (2154, 2.35, 48.85),  // Lambert-93 (LCC 2SP)
        (3035, 10.0, 52.0),   // LAEA Europe
        (5070, -96.0, 38.0),  // Conus Albers
        (3413, -45.0, 75.0),  // Arctic Polar Stereographic
        (3031, 0.0, -75.0),   // Antarctic Polar Stereographic
        (4087, 10.0, 20.0),   // Equidistant Cylindrical
    ];

    for &(code, lon, lat) in test_cases {
        let def = reg.lookup(&CrsRef::epsg(code)).unwrap();
        let orig_tf = ProjTransform::try_new(wgs84.clone(), def.clone()).unwrap();
        let orig_pt = orig_tf.transform_coord(Coord { x: lon, y: lat }).unwrap();

        // WKT1 round-trip
        let wkt1 = to_wkt1(&def).unwrap_or_else(|e| panic!("to_wkt1({code}) failed: {e}"));
        let p1 = parse_wkt_to_definition(&wkt1, Some(def.crs.clone()))
            .unwrap_or_else(|e| panic!("reparse wkt1({code}) failed: {e}\n{wkt1}"));
        let tf1 = ProjTransform::try_new(wgs84.clone(), p1).unwrap();
        let pt1 = tf1.transform_coord(Coord { x: lon, y: lat }).unwrap();
        assert!(
            (pt1.x - orig_pt.x).abs() < 1e-4 && (pt1.y - orig_pt.y).abs() < 1e-4,
            "WKT1 round-trip mismatch for EPSG:{code}: orig={orig_pt:?} vs wkt1={pt1:?}\nWKT1={wkt1}"
        );

        // WKT2 round-trip (including BOUNDCRS for EPSG:27700)
        let wkt2 = to_wkt2(&def).unwrap_or_else(|e| panic!("to_wkt2({code}) failed: {e}"));
        let p2 = parse_wkt_to_definition(&wkt2, Some(def.crs.clone()))
            .unwrap_or_else(|e| panic!("reparse wkt2({code}) failed: {e}\n{wkt2}"));
        let tf2 = ProjTransform::try_new(wgs84.clone(), p2).unwrap();
        let pt2 = tf2.transform_coord(Coord { x: lon, y: lat }).unwrap();
        assert!(
            (pt2.x - orig_pt.x).abs() < 1e-4 && (pt2.y - orig_pt.y).abs() < 1e-4,
            "WKT2 round-trip mismatch for EPSG:{code}: orig={orig_pt:?} vs wkt2={pt2:?}\nWKT2={wkt2}"
        );

        // ESRI WKT1 compiles cleanly for non-towgs84 projections
        if code != 27700 {
            let esri = to_esri_wkt1(&def).unwrap();
            let pe = parse_wkt_to_definition(&esri, Some(def.crs.clone())).unwrap();
            let tfe = ProjTransform::try_new(wgs84.clone(), pe).unwrap();
            let pte = tfe.transform_coord(Coord { x: lon, y: lat }).unwrap();
            assert!(
                (pte.x - orig_pt.x).abs() < 1e-4 && (pte.y - orig_pt.y).abs() < 1e-4,
                "ESRI WKT1 mismatch for EPSG:{code}: orig={orig_pt:?} vs esri={pte:?}"
            );
        }
    }
}

// ============================================================================
// 6. User Projections, 3/7-Param Helmert Overrides, and NTv2 Grids (`CRS-12`..`CRS-14`)
// ============================================================================

#[test]
fn user_projections_overlay_string_and_dir_loading() {
    let reg = OfflineCrsRegistry::new();

    let props = r#"
# Custom local transverse mercator for municipal GIS
100001=PROJCS["Custom City TM",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",114],PARAMETER["scale_factor",1],PARAMETER["false_easting",500000],PARAMETER["false_northing",0],UNIT["metre",1]]
USER:90001=+proj=tmerc +lat_0=0 +lon_0=120 +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs
"#;
    let loaded = reg.load_user_projections_str(props).unwrap();
    assert_eq!(loaded, 2);

    let d1 = reg.lookup(&CrsRef::epsg(100_001)).unwrap();
    assert_eq!(d1.name, "Custom City TM");
    let tf = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(100_001))
        .unwrap();
    let cm = tf.transform_coord(Coord { x: 114.0, y: 30.0 }).unwrap();
    assert!((cm.x - 500_000.0).abs() < 1e-6);

    // Load from temporary directory with .prj file
    let dir = tempfile::tempdir().unwrap();
    let prj_path = dir.path().join("MYLOCAL.prj");
    std::fs::write(
        &prj_path,
        r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#,
    )
    .unwrap();
    let dir_loaded = reg.load_user_projections_dir(dir.path()).unwrap();
    assert_eq!(dir_loaded, 1);
    assert!(reg.lookup(&CrsRef::new("USER", "MYLOCAL")).is_ok());
}

#[test]
fn helmert_3param_and_7param_towgs84_overrides_shift_china_datums() {
    let reg = OfflineCrsRegistry::new();
    let bj54 = CrsRef::epsg(4214);
    let bj54_gk = CrsRef::epsg(2436);
    let wgs84 = CrsRef::epsg(4326);

    // Baseline without towgs84: proj4rs performs no datum shift
    let base_pt = reg
        .transform(&bj54, &wgs84)
        .unwrap()
        .transform_coord(Coord { x: 116.4, y: 39.9 })
        .unwrap();
    assert!((base_pt.x - 116.4).abs() < 1e-9);

    // Apply 7-param Helmert override to entire Beijing54 datum family
    let seven = HelmertParams::seven_param(-24.0, 123.0, 94.0, -0.02, 0.25, 0.13, 1.1).unwrap();
    reg.set_datum_family_towgs84_override(DatumFamily::Beijing54, seven);

    // Transform cache was invalidated; lookup now carries +towgs84=...
    assert!(reg.lookup(&bj54).unwrap().proj4.contains("+towgs84="));
    assert!(reg.lookup(&bj54_gk).unwrap().proj4.contains("+towgs84="));

    let shifted_pt = reg
        .transform(&bj54, &wgs84)
        .unwrap()
        .transform_coord(Coord { x: 116.4, y: 39.9 })
        .unwrap();
    let shift_deg = ((shifted_pt.x - 116.4).powi(2) + (shifted_pt.y - 39.9).powi(2)).sqrt();
    // ~100 m shift is roughly 0.0005..0.003 degrees
    assert!(
        shift_deg > 1e-4 && shift_deg < 1e-2,
        "expected measurable Helmert datum shift, got {shift_deg} deg"
    );

    // Coordinate Frame -> Position Vector rotation sign negation check
    let cf = HelmertParams::from_coordinate_frame(10.0, 20.0, 30.0, 0.5, -0.2, 0.1, 1.5).unwrap();
    assert_eq!(
        cf,
        HelmertParams::SevenParam {
            dx: 10.0,
            dy: 20.0,
            dz: 30.0,
            rx: -0.5,
            ry: 0.2,
            rz: -0.1,
            ds_ppm: 1.5,
        }
    );

    // Per-CRS 3-param override supersedes datum family override
    let three = HelmertParams::three_param(100.0, -200.0, 50.0).unwrap();
    reg.set_towgs84_override(bj54.clone(), three).unwrap();
    assert!(reg
        .lookup(&bj54)
        .unwrap()
        .proj4
        .contains("+towgs84=100,-200,50"));
    assert!(reg.clear_towgs84_override(&bj54));
    assert!(reg.clear_datum_family_towgs84_override(DatumFamily::Beijing54));
}

/// Build a valid little-endian NTv2 (.gsb) binary grid with a constant shift `(dlat_arcsec, dlon_arcsec_west_positive)`.
fn build_synthetic_ntv2_gsb(
    s_lat_deg: f64,
    n_lat_deg: f64,
    w_lon_deg: f64,
    e_lon_deg: f64,
    step_deg: f64,
    shift_lat_arcsec: f32,
    shift_west_lon_arcsec: f32,
) -> Vec<u8> {
    fn push_rec_u32(buf: &mut Vec<u8>, tag: &str, val: u32) {
        let mut rec = [b' '; 16];
        rec[..tag.len().min(8)].copy_from_slice(&tag.as_bytes()[..tag.len().min(8)]);
        rec[8..12].copy_from_slice(&val.to_le_bytes());
        rec[12..16].copy_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&rec);
    }
    fn push_rec_str(buf: &mut Vec<u8>, tag: &str, val: &str) {
        let mut rec = [b' '; 16];
        rec[..tag.len().min(8)].copy_from_slice(&tag.as_bytes()[..tag.len().min(8)]);
        rec[8..8 + val.len().min(8)].copy_from_slice(&val.as_bytes()[..val.len().min(8)]);
        buf.extend_from_slice(&rec);
    }
    fn push_rec_f64(buf: &mut Vec<u8>, tag: &str, val: f64) {
        let mut rec = [b' '; 16];
        rec[..tag.len().min(8)].copy_from_slice(&tag.as_bytes()[..tag.len().min(8)]);
        rec[8..16].copy_from_slice(&val.to_le_bytes());
        buf.extend_from_slice(&rec);
    }

    let s_lat = s_lat_deg * 3600.0;
    let n_lat = n_lat_deg * 3600.0;
    // NTv2 stores longitudes positive-WEST (so 110°E is -110 * 3600, 120°E is -120 * 3600)
    let w_long = -w_lon_deg * 3600.0;
    let e_long = -e_lon_deg * 3600.0;
    let lat_inc = step_deg * 3600.0;
    let lon_inc = step_deg * 3600.0;

    let nrows = (((n_lat - s_lat).abs() / lat_inc + 0.5) + 1.0).floor() as usize;
    let ncols = (((e_long - w_long).abs() / lon_inc + 0.5) + 1.0).floor() as usize;
    let gs_count = (nrows * ncols) as u32;

    let mut out = Vec::new();
    // 11 overview header records (176 bytes)
    push_rec_u32(&mut out, "NUM_OREC", 11);
    push_rec_u32(&mut out, "NUM_SREC", 11);
    push_rec_u32(&mut out, "NUM_FILE", 1);
    push_rec_str(&mut out, "GS_TYPE ", "SECONDS ");
    push_rec_str(&mut out, "VERSION ", "NTv2.0  ");
    push_rec_str(&mut out, "SYSTEM_F", "LOCAL   ");
    push_rec_str(&mut out, "SYSTEM_T", "WGS84   ");
    push_rec_f64(&mut out, "MAJOR_F ", 6_378_137.0);
    push_rec_f64(&mut out, "MINOR_F ", 6_356_752.314_245);
    push_rec_f64(&mut out, "MAJOR_T ", 6_378_137.0);
    push_rec_f64(&mut out, "MINOR_T ", 6_356_752.314_245);

    // 11 subgrid header records (176 bytes)
    push_rec_str(&mut out, "SUB_NAME", "ROOTGRID");
    push_rec_str(&mut out, "PARENT  ", "NONE    ");
    push_rec_str(&mut out, "CREATED ", "20261206");
    push_rec_str(&mut out, "UPDATED ", "20261206");
    push_rec_f64(&mut out, "S_LAT   ", s_lat);
    push_rec_f64(&mut out, "N_LAT   ", n_lat);
    push_rec_f64(&mut out, "E_LONG  ", e_long);
    push_rec_f64(&mut out, "W_LONG  ", w_long);
    push_rec_f64(&mut out, "LAT_INC ", lat_inc);
    push_rec_f64(&mut out, "LON_INC ", lon_inc);
    push_rec_u32(&mut out, "GS_COUNT", gs_count);

    // gs_count shift records (16 bytes each: dlat f32, dlon f32, err_lat f32, err_lon f32)
    for _ in 0..gs_count {
        out.extend_from_slice(&shift_lat_arcsec.to_le_bytes());
        out.extend_from_slice(&shift_west_lon_arcsec.to_le_bytes());
        out.extend_from_slice(&0.0f32.to_le_bytes());
        out.extend_from_slice(&0.0f32.to_le_bytes());
    }

    // NTv2 end marker
    push_rec_str(&mut out, "END     ", "        ");
    out
}

#[test]
fn ntv2_grid_hook_loads_from_bytes_and_file_and_shifts_coordinates() {
    let reg = OfflineCrsRegistry::new();
    // Constant shift: +36 arcsec latitude (+0.01 deg), -36 arcsec west-lon (+0.01 deg east-lon)
    let gsb_bytes = build_synthetic_ntv2_gsb(35.0, 45.0, 110.0, 120.0, 2.0, 36.0, -36.0);

    // Test loading from bytes
    let info = reg
        .register_ntv2_grid_bytes("gs_test_mem.gsb", &gsb_bytes)
        .unwrap();
    assert_eq!(info.name, "gs_test_mem.gsb");
    assert_eq!(info.size_bytes, gsb_bytes.len());

    // Also test loading from disk file
    let tmp = tempfile::tempdir().unwrap();
    let gsb_path = tmp.path().join("gs_test_file.gsb");
    std::fs::write(&gsb_path, &gsb_bytes).unwrap();
    let file_info = reg
        .register_ntv2_grid_file("gs_test_file.gsb", &gsb_path)
        .unwrap();
    assert_eq!(file_info.source_path.as_deref(), Some(gsb_path.as_path()));
    assert_eq!(reg.list_ntv2_grids().len(), 2);

    // Register a custom geographic CRS and bind the NTv2 grid to it
    let custom_crs = CrsRef::new("USER", "NTV2_TEST");
    reg.register_custom_crs(CrsDefinition {
        crs: custom_crs.clone(),
        name: "Synthetic NTv2 Test Datum".to_owned(),
        proj4: "+proj=longlat +ellps=WGS84 +no_defs".to_owned(),
        axis_order: AxisOrder::En,
        unit: CrsUnit::Degree,
        area_bbox: BBox2D::new(110.0, 35.0, 120.0, 45.0),
        is_geographic: true,
    })
    .unwrap();
    reg.set_nadgrid_override(custom_crs.clone(), "gs_test_mem.gsb")
        .unwrap();

    let tf = reg
        .get_proj_transform(&custom_crs, &CrsRef::epsg(4326))
        .unwrap();
    let shifted = tf.transform_coord(Coord { x: 115.0, y: 40.0 }).unwrap();
    assert!(
        (shifted.x - 115.01).abs() < 1e-5 && (shifted.y - 40.01).abs() < 1e-5,
        "expected NTv2 shift to (115.01, 40.01), got ({}, {})",
        shifted.x,
        shifted.y
    );

    // Round-trip inverse with NTv2
    let inv = reg
        .get_proj_transform(&CrsRef::epsg(4326), &custom_crs)
        .unwrap();
    let back = inv.transform_coord(shifted).unwrap();
    assert!(
        (back.x - 115.0).abs() < 1e-5 && (back.y - 40.0).abs() < 1e-5,
        "expected NTv2 inverse back to (115.0, 40.0), got ({}, {})",
        back.x,
        back.y
    );
}

// ============================================================================
// 7. Densified BBOX, Anti-Meridian, Polar Safety, Domain, Scale, Rounding, Search
// ============================================================================

#[test]
fn densified_bbox_handles_web_mercator_world_poles_and_antimeridian() {
    let reg = OfflineCrsRegistry::new();

    // 1. World WGS84 [-180, -90, 180, 90] -> EPSG:3857 clamps poles safely instead of failing
    let tf_merc = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    let world_merc = tf_merc.transform_bbox(BBox2D::world_wgs84()).unwrap();
    assert!((world_merc.min_x + 20_037_508.342_789).abs() < 1.0);
    assert!((world_merc.max_x - 20_037_508.342_789).abs() < 1.0);
    assert!((world_merc.min_y + 20_037_508.342_789).abs() < 1.0);
    assert!((world_merc.max_y - 20_037_508.342_789).abs() < 1.0);

    // 2. North Pole enclosed in Arctic Polar Stereographic (EPSG:3413) -> EPSG:4326
    let tf_north = reg
        .get_proj_transform(&CrsRef::epsg(3413), &CrsRef::epsg(4326))
        .unwrap();
    let north_cap = BBox2D::new(-1_000_000.0, -1_000_000.0, 1_000_000.0, 1_000_000.0).unwrap();
    let north_geo = tf_north.transform_bbox(north_cap).unwrap();
    assert_eq!(north_geo.min_x, -180.0);
    assert_eq!(north_geo.max_x, 180.0);
    assert_eq!(north_geo.max_y, 90.0);
    assert!(north_geo.min_y > 70.0 && north_geo.min_y < 82.0);

    // 3. South Pole enclosed in Antarctic Polar Stereographic (EPSG:3031) -> EPSG:4326
    let tf_south = reg
        .get_proj_transform(&CrsRef::epsg(3031), &CrsRef::epsg(4326))
        .unwrap();
    let south_cap = BBox2D::new(-1_000_000.0, -1_000_000.0, 1_000_000.0, 1_000_000.0).unwrap();
    let south_geo = tf_south.transform_bbox(south_cap).unwrap();
    assert_eq!(south_geo.min_x, -180.0);
    assert_eq!(south_geo.max_x, 180.0);
    assert_eq!(south_geo.min_y, -90.0);
    assert!(south_geo.max_y < -70.0 && south_geo.max_y > -82.0);

    // 4. Anti-meridian crossing: UTM zone 60N (CM=177°E) box spanning east past 180° -> EPSG:4326
    let tf_utm60 = reg
        .get_proj_transform(&CrsRef::epsg(32660), &CrsRef::epsg(4326))
        .unwrap();
    // x=500,000 is 177°E; x=900,000 (~400 km east) crosses ~180.6° = -179.4°!
    let utm60_cross = BBox2D::new(500_000.0, 100_000.0, 900_000.0, 500_000.0).unwrap();
    let split = tf_utm60.transform_bbox_split(utm60_cross).unwrap();
    assert_eq!(
        split.len(),
        2,
        "expected anti-meridian bbox to split into 2 halves, got {split:?}"
    );
    // Eastern half ends at 180°, western half starts at -180°
    assert!((split[0].max_x - 180.0).abs() < 1e-9);
    assert!(split[0].min_x > 176.5 && split[0].min_x < 177.5);
    assert!((split[1].min_x + 180.0).abs() < 1e-9);
    assert!(split[1].max_x > -179.8 && split[1].max_x < -179.0);

    // Single-box API returns safe [-180, 180] enclosing envelope (never inverted complement)
    let single = tf_utm60.transform_bbox(utm60_cross).unwrap();
    assert_eq!(single.min_x, -180.0);
    assert_eq!(single.max_x, 180.0);

    // 5. Densification captures curved northern bulge in EPSG:5070 (Albers) -> EPSG:4326
    let tf_aea_fwd = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(5070))
        .unwrap();
    let tf_aea_inv = reg
        .get_proj_transform(&CrsRef::epsg(5070), &CrsRef::epsg(4326))
        .unwrap();
    let conus_proj = tf_aea_fwd
        .transform_bbox(BBox2D::new(-120.0, 30.0, -72.0, 48.0).unwrap())
        .unwrap();
    let back_geo = tf_aea_inv.transform_bbox(conus_proj).unwrap();
    // Corners alone at (-120, 48) and (-72, 48) bow southward relative to central meridian (-96, 48)
    assert!(back_geo.max_y >= 48.0 - 1e-3);
    assert!(back_geo.min_y <= 30.0 + 1e-3);
}

#[test]
fn antimeridian_helpers_and_geometry_transform() {
    assert_eq!(normalize_longitude(185.0), -175.0);
    assert_eq!(normalize_longitude(-185.0), 175.0);
    assert_eq!(normalize_longitude(180.0), 180.0);

    let ext = BBox2D::new(170.0, -10.0, 190.0, 10.0).unwrap();
    let parts = split_antimeridian_bbox(ext);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0], BBox2D::new(170.0, -10.0, 180.0, 10.0).unwrap());
    assert_eq!(parts[1], BBox2D::new(-180.0, -10.0, -170.0, 10.0).unwrap());

    let ls = LineString::from(vec![(175.0, 10.0), (-175.0, 20.0)]);
    let mls = split_antimeridian_linestring(&ls);
    assert_eq!(mls.0.len(), 2);
    assert_eq!(mls.0[0].0[1], Coord { x: 180.0, y: 15.0 });
    assert_eq!(mls.0[1].0[0], Coord { x: -180.0, y: 15.0 });

    // Transform Rect -> Polygon in Web Mercator
    let reg = OfflineCrsRegistry::new();
    let tf = reg
        .transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    let rect = Geometry::Rect(Rect::new(
        Coord { x: 116.0, y: 39.0 },
        Coord { x: 117.0, y: 40.0 },
    ));
    let out = tf.transform_geometry(&rect).unwrap();
    assert!(matches!(out, Geometry::Polygon(_)));
}

#[test]
fn domain_validity_and_coordinate_rounding_and_scale_denominator() {
    let reg = OfflineCrsRegistry::new();
    let bng = reg.lookup(&CrsRef::epsg(27700)).unwrap();

    // London is inside EPSG:27700 domain; Beijing is outside
    let london = Coord { x: -0.12, y: 51.5 };
    let beijing = Coord { x: 116.4, y: 39.9 };
    assert_eq!(
        check_wgs84_coord_in_domain(&bng, london),
        DomainCheckResult::WithinDomain
    );
    assert!(matches!(
        check_wgs84_coord_in_domain(&bng, beijing),
        DomainCheckResult::OutsideDomain { .. }
    ));
    assert!(matches!(
        check_wgs84_bbox_in_domain(&bng, BBox2D::new(-2.0, 51.0, 0.0, 52.0).unwrap()),
        DomainCheckResult::WithinDomain
    ));
    assert!(apply_domain_policy_wgs84(&bng, beijing, OutOfBoundsPolicy::Reject).is_err());
    let clamped =
        apply_domain_policy_wgs84(&bng, beijing, OutOfBoundsPolicy::ClampToDomain).unwrap();
    assert_eq!(
        check_wgs84_coord_in_domain(&bng, clamped),
        DomainCheckResult::WithinDomain
    );

    // Coordinate rounding (`CRS-17`)
    assert_eq!(round_f64(-0.000_000_1, 3), 0.0);
    assert!(round_f64(-0.000_000_1, 3).is_sign_positive());
    assert_eq!(
        round_coord(
            Coord {
                x: 116.391_275_7,
                y: 39.906_217_9
            },
            4
        ),
        Coord {
            x: 116.3913,
            y: 39.9062
        }
    );
    let prec = CoordPrecision::default_for_unit(CrsUnit::Metre);
    assert_eq!(prec.decimals, 3);
    let rbox = round_bbox(BBox2D::new(1.1234, 2.5678, 3.9999, 4.0001).unwrap(), 2);
    assert_eq!(rbox, BBox2D::new(1.12, 2.57, 4.0, 4.0).unwrap());
    let rgeom = round_geometry(&Geometry::Point(Point::new(1.23456, 7.89123)), 2);
    assert_eq!(rgeom, Geometry::Point(Point::new(1.23, 7.89)));

    // Unit conversion & OGC Scale Denominator (`CRS-16`, B5)
    assert!(
        (convert_linear_units(1.0, CrsUnit::Foot, CrsUnit::Metre).unwrap() - METERS_PER_FOOT).abs()
            < 1e-12
    );
    assert!(
        (convert_linear_units(1.0, CrsUnit::UsSurveyFoot, CrsUnit::Metre).unwrap()
            - METERS_PER_US_SURVEY_FOOT)
            .abs()
            < 1e-12
    );
    assert!(convert_linear_units(1.0, CrsUnit::Degree, CrsUnit::Metre).is_err());

    // Famous OGC WMTS GoogleMapsCompatible Zoom 0 scale denominator (256px, lat 0, 0.28mm)
    let z0_scale = zoom_to_scale_denominator(0.0, 256, 0.0, None).unwrap();
    assert!(
        (z0_scale - 559_082_264.028_717_8).abs() < 1e-3,
        "unexpected zoom 0 scale denominator: {z0_scale}"
    );
    let z0_back = scale_denominator_to_zoom(z0_scale, 256, 0.0, None).unwrap();
    assert!(z0_back.abs() < 1e-9);

    // 512px MapLibre tile shifts zoom by exactly 1 level relative to 256px
    let z0_512 = zoom_to_scale_denominator(0.0, 512, 0.0, None).unwrap();
    assert!((z0_512 * 2.0 - z0_scale).abs() < 1e-3);

    // Latitude factor: at 60°N cos(60°)=0.5 -> half the ground metres/px
    let z5_eq = zoom_to_scale_denominator(5.0, 256, 0.0, None).unwrap();
    let z5_60 = zoom_to_scale_denominator(5.0, 256, 60.0, None).unwrap();
    assert!((z5_60 * 2.0 - z5_eq).abs() < 1e-3);

    // Viewport scale denominator at 96 DPI vs OGC 0.28mm
    let box_1km = BBox2D::new(0.0, 0.0, 1000.0, 1000.0).unwrap();
    let s_ogc = scale_denominator_ogc(box_1km, 1000, 1000, CrsUnit::Metre, None, None).unwrap();
    assert!((s_ogc - (1.0 / 0.00028)).abs() < 1e-6);
    let s_96 =
        scale_denominator_ogc(box_1km, 1000, 1000, CrsUnit::Metre, Some(96.0), None).unwrap();
    assert!((s_96 - (1.0 / (0.0254 / 96.0))).abs() < 1e-6);

    // Geographic degree viewport scale denominator is smaller at 60°N than at equator
    let box_eq = BBox2D::new(0.0, -0.5, 1.0, 0.5).unwrap();
    let box_hi = BBox2D::new(0.0, 59.5, 1.0, 60.5).unwrap();
    let sc_eq = scale_denominator_ogc(box_eq, 256, 256, CrsUnit::Degree, None, None).unwrap();
    let sc_hi = scale_denominator_ogc(box_hi, 256, 256, CrsUnit::Degree, None, None).unwrap();
    assert!(sc_hi < sc_eq);
}

#[test]
fn crs_search_api_by_code_name_and_bbox() {
    let reg = OfflineCrsRegistry::new();

    // Exact code match ranks first
    let res = reg.search("4527", 5);
    assert!(!res.is_empty());
    assert_eq!(res[0].crs, CrsRef::epsg(4527));

    // Name search
    let cgcs = reg.search("CGCS2000", 100);
    assert!(cgcs.len() >= 64);

    // BBox-filtered search around Beijing (116.4, 39.9) includes CGCS2000 zone 39 & UTM 50N, excludes UK 27700
    let beijing_hits = reg.search_filtered(&CrsSearchFilter {
        intersects_bbox: BBox2D::new(116.2, 39.8, 116.6, 40.0),
        is_geographic: Some(false),
        limit: 200,
        ..CrsSearchFilter::default()
    });
    assert!(beijing_hits.iter().any(|d| d.crs == CrsRef::epsg(4527)));
    assert!(beijing_hits.iter().any(|d| d.crs == CrsRef::epsg(32650)));
    assert!(!beijing_hits.iter().any(|d| d.crs == CrsRef::epsg(27700)));
}

// ============================================================================
// 8. Explicit 3D / Vertical Datum Rejection (`CRS-18`, Risk R1)
// ============================================================================

#[test]
fn explicitly_rejects_vertical_datum_3d_and_compound_crs() {
    let reg = OfflineCrsRegistry::new();
    let wgs84 = CrsRef::epsg(4326);

    // Known 3D geographic, geocentric, vertical datum, and compound EPSG codes
    for code in [4979, 4978, 4480, 4479, 5773, 3855, 5703, 5737, 7405, 9518] {
        let crs = CrsRef::epsg(code);
        assert!(
            validate_2d_crs_ref(&crs).is_err(),
            "expected 2D guard to reject EPSG:{code}"
        );
        assert!(
            reg.lookup(&crs).is_err(),
            "lookup must reject vertical/3D EPSG:{code}"
        );
        let err = reg
            .transform(&wgs84, &crs)
            .err()
            .expect("transform must reject vertical/3D CRS");
        let msg = err.to_string().to_ascii_lowercase();
        assert!(
            msg.contains("3d") || msg.contains("vertical"),
            "error for EPSG:{code} must explain 3D/vertical rejection, got: {msg}"
        );
    }

    // OGC CRS84h (3D ellipsoidal height)
    let crs84h = CrsRef::parse("OGC:CRS84h").unwrap();
    assert!(reg.lookup(&crs84h).is_err());
    assert!(reg.transform(&wgs84, &crs84h).is_err());

    // Compound CRS HTTP URI & URN rejected at parse time
    assert!(CrsRef::parse(
        "http://www.opengis.net/def/crs-compound?1=http://www.opengis.net/def/crs/EPSG/0/4326&2=http://www.opengis.net/def/crs/EPSG/0/5773"
    )
    .is_err());
    assert!(CrsRef::parse("urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::5773").is_err());

    // PROJ strings requesting vertical/geocentric processing
    for bad_proj in [
        "+proj=longlat +datum=WGS84 +geoidgrids=egm96_15.gtx +no_defs",
        "+proj=tmerc +lat_0=0 +lon_0=117 +datum=WGS84 +vunits=m +no_defs",
        "+proj=tmerc +lat_0=0 +lon_0=117 +datum=WGS84 +vto_meter=1 +no_defs",
        "+proj=geocent +datum=WGS84 +units=m +no_defs",
        "+proj=vgridshift +grids=egm08_25.gtx",
    ] {
        assert!(
            validate_2d_proj4(bad_proj).is_err(),
            "expected PROJ vertical guard to reject '{bad_proj}'"
        );
    }

    // WKT1 & WKT2 vertical / compound / geocentric / 3D definitions
    for bad_wkt in [
        r#"COMPD_CS["WGS 84 + EGM96",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],VERT_CS["EGM96 height",VERT_DATUM["EGM96 geoid",2005],UNIT["metre",1]]]"#,
        r#"VERT_CS["EGM96 height",VERT_DATUM["EGM96 geoid",2005],UNIT["metre",1]]"#,
        r#"GEOCCS["WGS 84 (geocentric)",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["metre",1]]"#,
        r#"COMPOUNDCRS["WGS 84 + EGM2008",GEOGCRS["WGS 84",DATUM["WGS 84",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,2]],VERTCRS["EGM2008 height",VDATUM["EGM2008 geoid"],CS[vertical,1]]]"#,
        r#"GEOGCRS["WGS 84 (3D)",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,3],AXIS["lat",north,ORDER[1]],AXIS["lon",east,ORDER[2]],AXIS["h",up,ORDER[3]],ID["EPSG",4979]]"#,
    ] {
        assert!(validate_2d_wkt(bad_wkt).is_err());
        assert!(parse_wkt(bad_wkt).is_err());
    }

    // Explicit 3D coordinate transformation method always rejects
    let tf = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    assert!(tf.transform_coord_3d(116.4, 39.9, 50.0).is_err());
}

#[test]
fn wkt2_boundcrs_coordinate_frame_and_grad_primem() {
    // Coordinate Frame Rotation (method 9607) negates rotation angles into PROJ Position Vector
    let cf_wkt2 = r#"BOUNDCRS[SOURCECRS[GEOGCRS["Test Local",DATUM["Local",ELLIPSOID["Krassowsky 1940",6378245,298.3,LENGTHUNIT["metre",1]]],CS[ellipsoidal,2],AXIS["lat",north,ORDER[1]],AXIS["lon",east,ORDER[2]]]],TARGETCRS[GEOGCRS["WGS 84",DATUM["WGS 84",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,2]]],ABRIDGEDTRANSFORMATION["To WGS84",METHOD["Coordinate Frame rotation (geog2D domain)"],PARAMETER["X-axis translation",-24,LENGTHUNIT["metre",1]],PARAMETER["Y-axis translation",123,LENGTHUNIT["metre",1]],PARAMETER["Z-axis translation",94,LENGTHUNIT["metre",1]],PARAMETER["X-axis rotation",0.02,ANGLEUNIT["arc-second",0.00000484813681109536]],PARAMETER["Y-axis rotation",-0.25,ANGLEUNIT["arc-second",0.00000484813681109536]],PARAMETER["Z-axis rotation",-0.13,ANGLEUNIT["arc-second",0.00000484813681109536]],PARAMETER["Scale difference",1.1,SCALEUNIT["parts per million",0.000001]]]]"#;
    let parsed = parse_wkt(cf_wkt2).unwrap();
    assert!(
        parsed
            .proj4
            .contains("+towgs84=-24,123,94,-0.02,0.25,0.13,1.1"),
        "expected negated rotation signs in PROJ4, got: {}",
        parsed.proj4
    );

    // WKT1 GEOGCS with grad angular unit and Paris prime meridian (2.5969213 grads = 2.33722917 deg)
    let ntf_paris = r#"GEOGCS["NTF (Paris)",DATUM["Nouvelle_Triangulation_Francaise_Paris",SPHEROID["Clarke 1880 (IGN)",6378249.2,293.4660212936269]],PRIMEM["Paris",2.5969213],UNIT["grad",0.01570796326794897]]"#;
    let p_ntf = parse_wkt(ntf_paris).unwrap();
    assert!(
        p_ntf.proj4.contains("+pm=2.33722917"),
        "expected Paris PM converted from grads to ~2.33722917 deg, got: {}",
        p_ntf.proj4
    );
}

#[test]
fn batch_transform_coords_and_all_geometry_variants() {
    use geo_types::{
        GeometryCollection, Line, MultiLineString, MultiPoint, MultiPolygon, Triangle,
    };

    let reg = OfflineCrsRegistry::new();
    let fwd = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857))
        .unwrap();
    let inv = reg
        .get_proj_transform(&CrsRef::epsg(3857), &CrsRef::epsg(4326))
        .unwrap();

    // Batch in-place transform + round-trip
    let orig = vec![
        Coord { x: 116.4, y: 39.9 },
        Coord {
            x: 121.47,
            y: 31.23,
        },
        Coord { x: -0.12, y: 51.5 },
    ];
    let mut pts = orig.clone();
    fwd.transform_coords_in_place(&mut pts).unwrap();
    inv.transform_coords_in_place(&mut pts).unwrap();
    for (a, b) in orig.iter().zip(pts.iter()) {
        assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    }

    // Non-finite rejection on identity transform
    let id = reg
        .get_proj_transform(&CrsRef::epsg(4326), &CrsRef::crs84())
        .unwrap();
    assert!(id.is_identity());
    assert!(id
        .transform_coord(Coord {
            x: f64::NAN,
            y: 0.0
        })
        .is_err());
    let mut bad_batch = vec![Coord {
        x: f64::INFINITY,
        y: 0.0,
    }];
    assert!(id.transform_coords_in_place(&mut bad_batch).is_err());

    // All Geometry<f64> variants round-trip
    let outer = LineString::from(vec![
        (116.0, 39.0),
        (117.0, 39.0),
        (117.0, 40.0),
        (116.0, 40.0),
        (116.0, 39.0),
    ]);
    let hole = LineString::from(vec![
        (116.3, 39.3),
        (116.7, 39.3),
        (116.7, 39.7),
        (116.3, 39.7),
        (116.3, 39.3),
    ]);
    let poly = Polygon::new(outer.clone(), vec![hole]);

    let collection = Geometry::GeometryCollection(GeometryCollection::new_from(vec![
        Geometry::Point(Point::new(116.4, 39.9)),
        Geometry::Line(Line::new(
            Coord { x: 116.0, y: 39.0 },
            Coord { x: 117.0, y: 40.0 },
        )),
        Geometry::LineString(outer),
        Geometry::Polygon(poly.clone()),
        Geometry::MultiPoint(MultiPoint::new(vec![
            Point::new(116.1, 39.1),
            Point::new(116.2, 39.2),
        ])),
        Geometry::MultiLineString(MultiLineString::new(vec![LineString::from(vec![
            (116.0, 39.0),
            (116.5, 39.5),
        ])])),
        Geometry::MultiPolygon(MultiPolygon::new(vec![poly])),
        Geometry::Triangle(Triangle::new(
            Coord { x: 116.0, y: 39.0 },
            Coord { x: 117.0, y: 39.0 },
            Coord { x: 116.5, y: 40.0 },
        )),
    ]));

    let proj_gc = fwd.transform_geometry(&collection).unwrap();
    let back_gc = inv.transform_geometry(&proj_gc).unwrap();
    assert!(matches!(back_gc, Geometry::GeometryCollection(ref gc) if gc.0.len() == 8));
}

#[test]
fn proj_reference_batch_accuracy_regression() {
    // Authoritative geodetic benchmark points (`CRS-21`)
    let reg = OfflineCrsRegistry::new();
    let wgs84 = CrsRef::epsg(4326);

    // 1. ETRS89 / LAEA Europe (EPSG:3035) natural origin (10°E, 52°N) -> exact (4321000, 3210000)
    let p3035 = reg
        .transform(&wgs84, &CrsRef::epsg(3035))
        .unwrap()
        .transform_coord(Coord { x: 10.0, y: 52.0 })
        .unwrap();
    assert!((p3035.x - 4_321_000.0).abs() < 1e-4);
    assert!((p3035.y - 3_210_000.0).abs() < 1e-4);

    // 2. RGF93 / Lambert-93 (EPSG:2154) natural origin (3°E, 46.5°N) -> exact (700000, 6600000)
    let p2154 = reg
        .transform(&wgs84, &CrsRef::epsg(2154))
        .unwrap()
        .transform_coord(Coord { x: 3.0, y: 46.5 })
        .unwrap();
    assert!((p2154.x - 700_000.0).abs() < 1e-4);
    assert!((p2154.y - 6_600_000.0).abs() < 1e-4);

    // 3. NAD83 / CONUS Albers (EPSG:5070) natural origin (-96°, 23°N) -> exact (0, 0)
    let p5070 = reg
        .transform(&wgs84, &CrsRef::epsg(5070))
        .unwrap()
        .transform_coord(Coord { x: -96.0, y: 23.0 })
        .unwrap();
    assert!(p5070.x.abs() < 1e-4);
    assert!(p5070.y.abs() < 1e-4);

    // 4. OSGB36 / British National Grid (EPSG:27700) Greenwich Observatory (-0.001475, 51.477811)
    //    Well-known OSGB36 National Grid coordinate ~ (538885 E, 177328 N) within a few metres (7-param Helmert)
    let p27700 = reg
        .transform(&wgs84, &CrsRef::epsg(27700))
        .unwrap()
        .transform_coord(Coord {
            x: -0.001_475,
            y: 51.477_811,
        })
        .unwrap();
    assert!(
        (p27700.x - 538_885.0).abs() < 15.0 && (p27700.y - 177_328.0).abs() < 15.0,
        "unexpected Greenwich OSGB36 BNG: {p27700:?}"
    );

    // 5. WGS 84 / UTM zone 56S (EPSG:32756) at CM 153°E, Equator (0°) -> exact (500000, 10000000)
    let p32756 = reg
        .transform(&wgs84, &CrsRef::epsg(32756))
        .unwrap()
        .transform_coord(Coord { x: 153.0, y: 0.0 })
        .unwrap();
    assert!((p32756.x - 500_000.0).abs() < 1e-6);
    assert!((p32756.y - 10_000_000.0).abs() < 1e-6);

    // 6. CGCS2000 6-degree GK zone 20 (EPSG:4498, CM=117°E, x_0=20500000) at (117°E, 0°) -> exact (20500000, 0)
    let p4498 = reg
        .transform(&CrsRef::epsg(4490), &CrsRef::epsg(4498))
        .unwrap()
        .transform_coord(Coord { x: 117.0, y: 0.0 })
        .unwrap();
    assert!((p4498.x - 20_500_000.0).abs() < 1e-6);
    assert!(p4498.y.abs() < 1e-6);
}

// ============================================================================
// 9. Property Tests (`proptest`, ARCHITECTURE.md §10)
// ============================================================================

proptest! {
    #[test]
    fn prop_axis_swap_is_involutive(x in -180.0f64..180.0, y in -90.0f64..90.0) {
        let c = Coord { x, y };
        prop_assert_eq!(swap_coord(swap_coord(c)), c);
        prop_assert_eq!(
            from_internal_en_coord(to_internal_en_coord(c, AxisOrder::Ne), AxisOrder::Ne),
            c
        );
        let b = BBox2D::new(x.min(x + 1.0), y.min(y + 1.0), x.max(x + 1.0), y.max(y + 1.0)).unwrap();
        prop_assert_eq!(swap_bbox(swap_bbox(b)), b);
        prop_assert_eq!(
            from_internal_en_bbox(to_internal_en_bbox(b, AxisOrder::Ne), AxisOrder::Ne),
            b
        );
    }

    #[test]
    fn prop_wgs84_web_mercator_roundtrip(lon in -179.9f64..179.9, lat in -85.0f64..85.0) {
        let reg = OfflineCrsRegistry::new();
        let fwd = reg.get_proj_transform(&CrsRef::epsg(4326), &CrsRef::epsg(3857)).unwrap();
        let inv = reg.get_proj_transform(&CrsRef::epsg(3857), &CrsRef::epsg(4326)).unwrap();

        let p = fwd.transform_coord(Coord { x: lon, y: lat }).unwrap();
        let back = inv.transform_coord(p).unwrap();
        prop_assert!((back.x - lon).abs() < 1e-8);
        prop_assert!((back.y - lat).abs() < 1e-8);
    }

    #[test]
    fn prop_cgcs2000_zone39_roundtrip(lon in 115.5f64..118.5, lat in 18.0f64..53.0) {
        let reg = OfflineCrsRegistry::new();
        let fwd = reg.get_proj_transform(&CrsRef::epsg(4490), &CrsRef::epsg(4527)).unwrap();
        let inv = reg.get_proj_transform(&CrsRef::epsg(4527), &CrsRef::epsg(4490)).unwrap();

        let p = fwd.transform_coord(Coord { x: lon, y: lat }).unwrap();
        let back = inv.transform_coord(p).unwrap();
        prop_assert!((back.x - lon).abs() < 1e-8);
        prop_assert!((back.y - lat).abs() < 1e-8);
    }

    #[test]
    fn prop_zoom_scale_denominator_roundtrip(
        zoom in 0.0f64..22.0,
        lat in -80.0f64..80.0,
        dpi in 72.0f64..300.0
    ) {
        let s = zoom_to_scale_denominator(zoom, 256, lat, Some(dpi)).unwrap();
        let z = scale_denominator_to_zoom(s, 256, lat, Some(dpi)).unwrap();
        prop_assert!((z - zoom).abs() < 1e-9);
    }
}
