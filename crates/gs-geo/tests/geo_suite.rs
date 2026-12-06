//! Comprehensive unit and property-based test suite for `gs-geo` (`GEO-01`..`GEO-16`).

use geo::Contains;
use geo_types::{
    coord, line_string, polygon, Coord, Geometry, GeometryCollection, Line, LineString,
    MultiLineString, MultiPoint, MultiPolygon, Point, Polygon, Rect, Triangle,
};
use gs_geo::*;
use gs_kernel::{BBox2D, CancellationToken, GsError};
use proptest::prelude::*;
use std::f64::consts::PI;

fn approx_eq(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn sample_polygon_with_hole() -> Polygon<f64> {
    Polygon::new(
        line_string![
            (x: 0.0, y: 0.0),
            (x: 10.0, y: 0.0),
            (x: 10.0, y: 10.0),
            (x: 0.0, y: 10.0),
            (x: 0.0, y: 0.0),
        ],
        vec![line_string![
            (x: 2.0, y: 2.0),
            (x: 2.0, y: 8.0),
            (x: 8.0, y: 8.0),
            (x: 8.0, y: 2.0),
            (x: 2.0, y: 2.0),
        ]],
    )
}

fn sample_all_geometries() -> Vec<Geometry<f64>> {
    let pt = Geometry::Point(Point::new(116.3974, 39.9093));
    let ls = Geometry::LineString(line_string![
        (x: 0.0, y: 0.0),
        (x: 1.5, y: 2.5),
        (x: 4.0, y: 1.0),
    ]);
    let poly = Geometry::Polygon(sample_polygon_with_hole());
    let mpt = Geometry::MultiPoint(MultiPoint(vec![
        Point::new(1.0, 2.0),
        Point::new(3.0, 4.0),
        Point::new(-5.5, 6.25),
    ]));
    let mls = Geometry::MultiLineString(MultiLineString(vec![
        line_string![(x: 0.0, y: 0.0), (x: 2.0, y: 2.0)],
        line_string![(x: 3.0, y: 1.0), (x: 5.0, y: 4.0), (x: 7.0, y: 2.0)],
    ]));
    let mpoly = Geometry::MultiPolygon(MultiPolygon(vec![
        polygon![
            (x: 0.0, y: 0.0),
            (x: 2.0, y: 0.0),
            (x: 2.0, y: 2.0),
            (x: 0.0, y: 2.0),
            (x: 0.0, y: 0.0),
        ],
        polygon![
            (x: 5.0, y: 5.0),
            (x: 8.0, y: 5.0),
            (x: 8.0, y: 8.0),
            (x: 5.0, y: 8.0),
            (x: 5.0, y: 5.0),
        ],
    ]));
    let gc = Geometry::GeometryCollection(GeometryCollection(vec![pt.clone(), ls.clone()]));
    vec![pt, ls, poly, mpt, mls, mpoly, gc]
}

// ============================================================================
// GEO-01: Unified Geometry Model & Z/M Retention
// ============================================================================

#[test]
fn geo01_model_types_zm_retention_and_serde_compat() {
    let ls = Geometry::LineString(line_string![
        (x: 10.0, y: 20.0),
        (x: 30.0, y: 40.0),
    ]);
    let gs = GsGeometry::with_zm(
        ls.clone(),
        Some(4326),
        CoordDimension::Xyzm,
        vec![100.5, 200.25],
        vec![1.0, 2.5],
    )
    .unwrap();

    assert_eq!(gs.geometry_type(), GeometryType::LineString);
    assert_eq!(gs.vertex_count(), 2);
    assert_eq!(gs.bbox(), BBox2D::new(10.0, 20.0, 30.0, 40.0));
    let coords = gs.coords_zm();
    assert_eq!(coords.len(), 2);
    assert_eq!(coords[0], CoordZm::xyzm(10.0, 20.0, 100.5, 1.0));
    assert_eq!(coords[1], CoordZm::xyzm(30.0, 40.0, 200.25, 2.5));

    // Policies
    let kept_z = gs.apply_zm_policy(ZmRetentionPolicy::KeepZDropM).unwrap();
    assert_eq!(kept_z.dimension, CoordDimension::Xyz);
    assert_eq!(kept_z.z_values, vec![100.5, 200.25]);
    assert!(kept_z.m_values.is_empty());

    let stripped = gs.apply_zm_policy(ZmRetentionPolicy::StripZm).unwrap();
    assert_eq!(stripped.dimension, CoordDimension::Xy);
    assert!(stripped.z_values.is_empty());
    assert_eq!(stripped.srid, Some(4326));

    assert!(gs.apply_zm_policy(ZmRetentionPolicy::RejectZm).is_err());
    assert!(stripped
        .apply_zm_policy(ZmRetentionPolicy::RejectZm)
        .is_ok());

    // Mismatched Z count rejected
    assert!(GsGeometry::with_z(ls.clone(), None, vec![1.0]).is_err());

    // Normalize non-OGC geo_types variants
    let rect = Geometry::Rect(Rect::new(coord!(x: 0.0, y: 0.0), coord!(x: 2.0, y: 3.0)));
    assert_eq!(GeometryType::of_geometry(&rect), GeometryType::Polygon);
    assert!(matches!(
        normalize_ogc_geometry(&rect),
        Geometry::Polygon(_)
    ));

    let tri = Geometry::Triangle(Triangle::new(
        coord!(x: 0.0, y: 0.0),
        coord!(x: 1.0, y: 0.0),
        coord!(x: 0.0, y: 1.0),
    ));
    assert!(matches!(normalize_ogc_geometry(&tri), Geometry::Polygon(_)));

    let line = Geometry::Line(Line::new(coord!(x: 0.0, y: 0.0), coord!(x: 1.0, y: 1.0)));
    assert!(matches!(
        normalize_ogc_geometry(&line),
        Geometry::LineString(_)
    ));

    // Serde JSON backward compatibility when z_values / m_values are omitted
    let legacy_json = serde_json::json!({
        "geom": ls,
        "srid": 4326,
        "dimension": "XY"
    });
    let deserialized: GsGeometry = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(deserialized.srid, Some(4326));
    assert!(deserialized.z_values.is_empty());
}

// ============================================================================
// GEO-02: WKB / EWKB / GeoPackage Binary / TWKB
// ============================================================================

#[test]
fn geo02_wkb_and_ewkb_all_types_le_be_zm_srid() {
    for geom in sample_all_geometries() {
        for &byte_order in &[ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            for &flavor in &[WkbFlavor::Iso, WkbFlavor::Ewkb] {
                let srid = if flavor == WkbFlavor::Ewkb {
                    Some(4326)
                } else {
                    None
                };
                let gs = GsGeometry::new(geom.clone(), srid);
                let bytes = to_wkb_gs(&gs, WkbWriteOptions { byte_order, flavor });
                let decoded = from_wkb_gs(&bytes).unwrap();
                assert_eq!(decoded.geom, geom);
                assert_eq!(decoded.srid, srid);
                assert_eq!(decoded.dimension, CoordDimension::Xy);
            }
        }
    }

    // 3D XYZ, XYM, XYZM with SRID in both LE and BE EWKB + ISO WKB
    let ls = Geometry::LineString(line_string![
        (x: 1.25, y: 2.5),
        (x: 3.75, y: 4.125),
        (x: -10.0, y: 20.0),
    ]);
    for dim in [
        CoordDimension::Xyz,
        CoordDimension::Xym,
        CoordDimension::Xyzm,
    ] {
        let z = if dim.has_z() {
            vec![10.0, 20.5, 30.25]
        } else {
            vec![]
        };
        let m = if dim.has_m() {
            vec![100.0, 200.0, 300.5]
        } else {
            vec![]
        };
        let gs = GsGeometry::with_zm(ls.clone(), Some(4490), dim, z, m).unwrap();

        for byte_order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let ewkb = to_ewkb_gs(&gs, byte_order);
            let dec = from_wkb_gs(&ewkb).unwrap();
            assert_eq!(dec, gs);

            let iso = to_wkb_gs(
                &gs,
                WkbWriteOptions {
                    byte_order,
                    flavor: WkbFlavor::Iso,
                },
            );
            let dec_iso = from_wkb_gs(&iso).unwrap();
            assert_eq!(dec_iso.geom, gs.geom);
            assert_eq!(dec_iso.dimension, dim);
            assert_eq!(dec_iso.z_values, gs.z_values);
            assert_eq!(dec_iso.m_values, gs.m_values);
            assert_eq!(dec_iso.srid, None);
        }
    }

    // Hex EWKB round-trip
    let pt_gs = GsGeometry::with_z(
        Geometry::Point(Point::new(121.47, 31.23)),
        Some(4326),
        vec![15.5],
    )
    .unwrap();
    let hex = to_ewkb_hex(&pt_gs);
    let from_hex = from_ewkb_hex(&hex).unwrap();
    assert_eq!(from_hex, pt_gs);
    let from_prefixed = from_ewkb_hex(&format!("\\x{hex}")).unwrap();
    assert_eq!(from_prefixed, pt_gs);
}

#[test]
fn geo02_gpkg_binary_and_twkb_round_trip() {
    for geom in sample_all_geometries() {
        let gs = GsGeometry::new(geom.clone(), Some(4326));
        for include_env in [false, true] {
            let gpkg = to_gpkg_binary(&gs, include_env);
            let dec = from_gpkg_binary(&gpkg).unwrap();
            assert_eq!(dec.geom, geom);
            assert_eq!(dec.srid, Some(4326));
        }

        // TWKB round-trip with precision=5, bbox & size enabled
        let opts = TwkbWriteOptions {
            xy_precision: 5,
            z_precision: 2,
            m_precision: 2,
            include_bbox: true,
            include_size: true,
        };
        let twkb = to_twkb_gs(&gs, opts).unwrap();
        let dec_twkb = from_twkb_gs(&twkb).unwrap();
        assert_eq!(dec_twkb.geometry_type(), gs.geometry_type());
        assert_eq!(dec_twkb.vertex_count(), gs.vertex_count());
    }

    // TWKB 4D XYZM round-trip
    let ls = Geometry::LineString(line_string![
        (x: 116.123, y: 39.456),
        (x: 116.789, y: 39.987),
    ]);
    let gs = GsGeometry::with_zm(
        ls,
        None,
        CoordDimension::Xyzm,
        vec![50.25, 75.5],
        vec![1.5, 9.75],
    )
    .unwrap();
    let twkb = to_twkb_gs(
        &gs,
        TwkbWriteOptions {
            xy_precision: 3,
            z_precision: 2,
            m_precision: 2,
            include_bbox: true,
            include_size: true,
        },
    )
    .unwrap();
    let dec = from_twkb_gs(&twkb).unwrap();
    assert_eq!(dec.dimension, CoordDimension::Xyzm);
    assert!(approx_eq(dec.z_values[0], 50.25, 1e-6));
    assert!(approx_eq(dec.m_values[1], 9.75, 1e-6));
}

#[test]
fn geo02_wkb_rejects_crafted_oom_counts() {
    // Little-endian LineString claiming 0xFFFF_FFFF points in a 9-byte buffer
    let malicious = [
        0x01u8, // LE
        0x02, 0x00, 0x00, 0x00, // LineString
        0xFF, 0xFF, 0xFF, 0xFF, // 4 billion points!
    ];
    assert!(from_wkb(&malicious).is_err());

    // Little-endian GeometryCollection claiming 1_000_000 children
    let malicious_gc = [0x01u8, 0x07, 0x00, 0x00, 0x00, 0x40, 0x42, 0x0F, 0x00];
    assert!(from_wkb(&malicious_gc).is_err());
}

// ============================================================================
// GEO-03: WKT / EWKT
// ============================================================================

#[test]
fn geo03_wkt_and_ewkt_round_trip_with_zm() {
    for geom in sample_all_geometries() {
        let wkt_str = to_wkt(&geom);
        let parsed = from_wkt(&wkt_str).unwrap();
        assert_eq!(parsed, geom);
    }

    let ewkt = "SRID=4490;LINESTRING ZM (116.4 39.9 50.5 1.25, 117.2 39.1 12.0 3.75)";
    let gs = from_wkt_gs(ewkt).unwrap();
    assert_eq!(gs.srid, Some(4490));
    assert_eq!(gs.dimension, CoordDimension::Xyzm);
    assert_eq!(gs.z_values, vec![50.5, 12.0]);
    assert_eq!(gs.m_values, vec![1.25, 3.75]);

    let emitted = to_ewkt(&gs);
    let reparsed = from_wkt_gs(&emitted).unwrap();
    assert_eq!(reparsed, gs);

    // Empty point WKT
    let empty = from_wkt_gs("POINT EMPTY").unwrap();
    assert!(empty.is_empty());
    assert_eq!(to_wkt_gs(&empty), "POINT EMPTY");
}

// ============================================================================
// GEO-04: GeoJSON Geometry Codec
// ============================================================================

#[test]
fn geo04_geojson_round_trip_zm_bbox_and_rhr() {
    for geom in sample_all_geometries() {
        let s = to_geojson(&geom);
        let parsed = from_geojson(&s).unwrap();
        assert_eq!(parsed, geom);
    }

    // 3D XYZ GeoJSON + 6-element bbox
    let ls = Geometry::LineString(line_string![
        (x: 10.123456, y: 20.654321),
        (x: 15.0, y: 25.0),
    ]);
    let gs = GsGeometry::with_z(ls, None, vec![100.0, 250.5]).unwrap();
    let val = to_geojson_value(
        &gs,
        GeoJsonWriteOptions {
            enforce_right_hand_rule: false,
            include_bbox: true,
            precision: Some(4),
        },
    );
    let bbox = val.get("bbox").unwrap().as_array().unwrap();
    assert_eq!(bbox.len(), 6);
    assert_eq!(bbox[2].as_f64().unwrap(), 100.0);
    assert_eq!(bbox[5].as_f64().unwrap(), 250.5);

    let dec = from_geojson_value(&val).unwrap();
    assert_eq!(dec.dimension, CoordDimension::Xyz);
    assert_eq!(dec.z_values, vec![100.0, 250.5]);

    // Right-hand rule flips CW exterior ring to CCW while keeping Z ordinates aligned
    let cw_poly = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 0.0, y: 10.0),
        (x: 10.0, y: 10.0),
        (x: 10.0, y: 0.0),
        (x: 0.0, y: 0.0),
    ]);
    assert!(planar_signed_area(&cw_poly) < 0.0);
    let cw_poly_z = GsGeometry::with_z(cw_poly, None, vec![1.0, 2.0, 3.0, 4.0, 1.0]).unwrap();
    let rhr_json = to_geojson_gs(
        &cw_poly_z,
        GeoJsonWriteOptions {
            enforce_right_hand_rule: true,
            include_bbox: false,
            precision: None,
        },
    );
    let rhr_gs = from_geojson_gs(&rhr_json).unwrap();
    assert!(planar_signed_area(&rhr_gs.geom) > 0.0);
    assert_eq!(rhr_gs.z_values, vec![1.0, 4.0, 3.0, 2.0, 1.0]);
}

// ============================================================================
// GEO-05: GML 2 / 3.1 / 3.2 Streaming Codec
// ============================================================================

#[test]
fn geo05_gml_2_31_32_round_trip_axis_order_and_xxe_rejection() {
    for geom in sample_all_geometries() {
        for version in [GmlVersion::Gml2, GmlVersion::Gml31, GmlVersion::Gml32] {
            let gs = GsGeometry::new(geom.clone(), Some(4326));
            let opts = GmlWriteOptions {
                version,
                ..Default::default()
            };
            let xml = to_gml_gs(&gs, &opts).unwrap();
            if version == GmlVersion::Gml32 {
                assert!(xml.contains("gml:id="));
                assert!(xml.contains(GML_32_NS));
            }
            let dec = from_gml_gs(&xml).unwrap();
            assert_eq!(dec.geom, geom, "failed round-trip for {version:?}");
            assert_eq!(dec.srid, Some(4326));
        }
    }

    // 3D GML 3.2 with North-East axis order swap
    let pt = GsGeometry::with_z(
        Geometry::Point(Point::new(116.4, 39.9)),
        Some(4326),
        vec![43.5],
    )
    .unwrap();
    let xml = to_gml_gs(
        &pt,
        &GmlWriteOptions {
            version: GmlVersion::Gml32,
            axis_order_ne: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(xml.contains("39.9 116.4 43.5"));

    let dec = from_gml_with_options(
        &xml,
        &GmlReadOptions {
            axis_order_ne: true,
            limits: GeometryLimits::default(),
        },
    )
    .unwrap();
    assert_eq!(dec, pt);

    // GML 3.2 Envelope and GML 2 Box
    let env_xml = r#"<gml:Envelope xmlns:gml="http://www.opengis.net/gml/3.2" srsName="EPSG:3857">
        <gml:lowerCorner>0 0</gml:lowerCorner>
        <gml:upperCorner>10 20</gml:upperCorner>
    </gml:Envelope>"#;
    let env = from_gml_gs(env_xml).unwrap();
    assert_eq!(env.srid, Some(3857));
    assert!(approx_eq(planar_area(&env.geom), 200.0, 1e-9));

    // Security: reject DOCTYPE / XXE payloads
    let xxe = r#"<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
        <gml:Point xmlns:gml="http://www.opengis.net/gml"><gml:pos>1 2</gml:pos></gml:Point>"#;
    let err = from_gml(xxe).unwrap_err();
    assert!(matches!(err, GsError::Security { .. }));

    // SRID extraction from various srsName formats (and CRS:84 must NOT parse as EPSG:84)
    assert_eq!(parse_srid_from_srs_name("EPSG:4326"), Some(4326));
    assert_eq!(
        parse_srid_from_srs_name("urn:ogc:def:crs:EPSG::4490"),
        Some(4490)
    );
    assert_eq!(
        parse_srid_from_srs_name("http://www.opengis.net/def/crs/EPSG/0/3857"),
        Some(3857)
    );
    assert_eq!(
        parse_srid_from_srs_name("http://www.opengis.net/gml/srs/epsg.xml#4326"),
        Some(4326)
    );
    assert_eq!(parse_srid_from_srs_name("CRS:84"), None);
    assert_eq!(parse_srid_from_srs_name("OGC:CRS84"), None);
}

#[test]
fn spatial_ops_trait_is_object_safe() {
    let ops: Box<dyn SpatialOps> = Box::new(DefaultSpatialOps::default());
    let poly = Geometry::Polygon(sample_polygon_with_hole());
    assert!(ops.is_valid(&poly));
    assert!(approx_eq(ops.planar_area(&poly), 64.0, 1e-9));
    assert!(ops.label_anchor(&poly).is_some());
}

// ============================================================================
// GEO-06: Validity Check & Self-Intersection Repair
// ============================================================================

#[test]
fn geo06_validity_check_and_bowtie_repair() {
    let valid = Geometry::Polygon(sample_polygon_with_hole());
    let report = validate_geometry(&valid);
    assert!(report.is_valid);
    assert!(report.errors.is_empty());

    // Self-intersecting bowtie polygon
    let bowtie = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 10.0, y: 10.0),
        (x: 10.0, y: 0.0),
        (x: 0.0, y: 10.0),
        (x: 0.0, y: 0.0),
    ]);
    let bad_report = validate_geometry(&bowtie);
    assert!(!bad_report.is_valid);
    assert!(!bad_report.errors.is_empty());

    let repaired = repair_geometry(&bowtie).unwrap();
    assert!(is_valid_geometry(&repaired));
    // Two triangles each with base 10 and height 5 -> area = 2 * 25 = 50
    assert!(approx_eq(planar_area(&repaired), 50.0, 1e-6));

    // Polygon with protruding spike
    let spiked = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 10.0, y: 0.0),
        (x: 15.0, y: 5.0),
        (x: 10.0, y: 0.0),
        (x: 10.0, y: 10.0),
        (x: 0.0, y: 10.0),
        (x: 0.0, y: 0.0),
    ]);
    let repaired_spike = repair_geometry(&spiked).unwrap();
    assert!(is_valid_geometry(&repaired_spike));
    assert!(approx_eq(planar_area(&repaired_spike), 100.0, 1e-6));
}

// ============================================================================
// GEO-07: Topology-Preserving Simplification
// ============================================================================

#[test]
fn geo07_topology_preserving_simplification() {
    let ops = DefaultSpatialOps::default();

    // Dense wavy line with 101 points
    let coords: Vec<Coord<f64>> = (0..=100)
        .map(|i| {
            let x = i as f64;
            let y = (x * 0.2).sin() * 0.05;
            Coord { x, y }
        })
        .collect();
    let line = Geometry::LineString(LineString::new(coords));
    let simp = ops.simplify_preserve_topology(&line, 1.0).unwrap();
    assert!(geometry_vertex_count(&simp) < geometry_vertex_count(&line));
    assert!(geometry_vertex_count(&simp) >= 2);

    // Dense circle polygon with interior hole remains valid after simplification
    let circle_pts: Vec<Coord<f64>> = (0..=64)
        .map(|i| {
            let a = 2.0 * PI * (i as f64 / 64.0);
            Coord {
                x: 10.0 * a.cos(),
                y: 10.0 * a.sin(),
            }
        })
        .collect();
    let hole_pts: Vec<Coord<f64>> = (0..=32)
        .map(|i| {
            let a = -2.0 * PI * (i as f64 / 32.0);
            Coord {
                x: 3.0 * a.cos(),
                y: 3.0 * a.sin(),
            }
        })
        .collect();
    let poly = Geometry::Polygon(Polygon::new(
        LineString::new(circle_pts),
        vec![LineString::new(hole_pts)],
    ));
    let simp_poly = ops.simplify_preserve_topology(&poly, 0.5).unwrap();
    assert!(is_valid_geometry(&simp_poly));
    assert!(geometry_vertex_count(&simp_poly) < geometry_vertex_count(&poly));

    // Negative tolerance rejected
    assert!(ops.simplify_preserve_topology(&poly, -1.0).is_err());
}

// ============================================================================
// GEO-08 & GEO-09: Clipping & Boolean Operations (`i_overlay`)
// ============================================================================

#[test]
fn geo08_bbox_tile_and_polygon_clipping() {
    let ops = DefaultSpatialOps::default();
    let bbox = BBox2D::new(0.0, 0.0, 5.0, 5.0).unwrap();

    // Points
    assert!(ops
        .clip_to_bbox(&Geometry::Point(Point::new(2.5, 2.5)), bbox)
        .unwrap()
        .is_some());
    assert!(ops
        .clip_to_bbox(&Geometry::Point(Point::new(6.0, 2.5)), bbox)
        .unwrap()
        .is_none());

    // Line entering, leaving, and re-entering the BBOX -> produces 2 clipped segments
    let zigzag = Geometry::LineString(line_string![
        (x: -2.0, y: 1.0),
        (x: 7.0, y: 1.0),
        (x: 7.0, y: 4.0),
        (x: -2.0, y: 4.0),
    ]);
    let clipped_line = ops.clip_to_bbox(&zigzag, bbox).unwrap().unwrap();
    match &clipped_line {
        Geometry::MultiLineString(mls) => {
            assert_eq!(mls.0.len(), 2);
            assert!(approx_eq(planar_length(&clipped_line), 10.0, 1e-9));
        }
        other => panic!("expected MultiLineString, got {other:?}"),
    }

    // Polygon with hole clipped to half-box [0,0,5,10]
    let poly = Geometry::Polygon(sample_polygon_with_hole()); // 10x10 - 6x6 = 64
    let half = BBox2D::new(0.0, 0.0, 5.0, 10.0).unwrap();
    let clipped_poly = ops.clip_to_bbox(&poly, half).unwrap().unwrap();
    assert!(is_valid_geometry(&clipped_poly));
    // Half of symmetric polygon = 32
    assert!(approx_eq(planar_area(&clipped_poly), 32.0, 1e-6));

    // Tile clip with buffer expands clip area
    let tile_clipped = clip_to_tile(&poly, BBox2D::new(0.0, 0.0, 4.0, 10.0).unwrap(), 1.0)
        .unwrap()
        .unwrap();
    assert!(approx_eq(planar_area(&tile_clipped), 32.0, 1e-6));

    // Line clipped against polygon with hole
    let through_hole = Geometry::LineString(line_string![
        (x: -5.0, y: 5.0),
        (x: 15.0, y: 5.0),
    ]);
    let clipped_by_poly = clip_to_polygon(&through_hole, &sample_polygon_with_hole())
        .unwrap()
        .unwrap();
    // Inside [0,2] and [8,10] -> total length 4.0
    assert!(approx_eq(planar_length(&clipped_by_poly), 4.0, 1e-6));
}

#[test]
fn geo09_boolean_intersect_union_difference_xor_and_unary_union() {
    let ops = DefaultSpatialOps::default();
    let a = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 4.0, y: 0.0),
        (x: 4.0, y: 4.0),
        (x: 0.0, y: 4.0),
        (x: 0.0, y: 0.0),
    ]);
    let b = Geometry::Polygon(polygon![
        (x: 2.0, y: 2.0),
        (x: 6.0, y: 2.0),
        (x: 6.0, y: 6.0),
        (x: 2.0, y: 6.0),
        (x: 2.0, y: 2.0),
    ]);

    let inter = ops.intersect(&a, &b).unwrap().unwrap();
    let uni = ops.union(&a, &b).unwrap().unwrap();
    let diff = ops.difference(&a, &b).unwrap().unwrap();
    let sym = ops.sym_difference(&a, &b).unwrap().unwrap();

    assert!(approx_eq(planar_area(&inter), 4.0, 1e-6));
    assert!(approx_eq(planar_area(&uni), 28.0, 1e-6));
    assert!(approx_eq(planar_area(&diff), 12.0, 1e-6));
    assert!(approx_eq(planar_area(&sym), 24.0, 1e-6));

    for g in [&inter, &uni, &diff, &sym] {
        assert!(is_valid_geometry(g));
    }

    // Unary union dissolves 2x2 touching squares into 1 single square of area 4
    let squares = vec![
        Geometry::Polygon(bbox_to_polygon(BBox2D::new(0.0, 0.0, 1.0, 1.0).unwrap())),
        Geometry::Polygon(bbox_to_polygon(BBox2D::new(1.0, 0.0, 2.0, 1.0).unwrap())),
        Geometry::Polygon(bbox_to_polygon(BBox2D::new(0.0, 1.0, 1.0, 2.0).unwrap())),
        Geometry::Polygon(bbox_to_polygon(BBox2D::new(1.0, 1.0, 2.0, 2.0).unwrap())),
    ];
    let dissolved = unary_union_geometries(&squares).unwrap().unwrap();
    assert!(matches!(dissolved, Geometry::Polygon(_)));
    assert!(approx_eq(planar_area(&dissolved), 4.0, 1e-6));
}

// ============================================================================
// GEO-10: Buffer Approximation
// ============================================================================

#[test]
fn geo10_buffer_point_line_and_polygon_erosion() {
    let ops = DefaultSpatialOps::default();

    // Point buffer -> circle of radius 3.0 -> area ≈ 9π ≈ 28.274
    let pt = Geometry::Point(Point::new(5.0, 5.0));
    let circle = ops.buffer(&pt, 3.0, 16).unwrap();
    assert!(is_valid_geometry(&circle));
    assert!(approx_eq(planar_area(&circle), PI * 9.0, 0.15));

    // Line buffer with flat cap -> rectangle of length 10, width 2 -> area = 20
    let line = Geometry::LineString(line_string![(x: 0.0, y: 0.0), (x: 10.0, y: 0.0)]);
    let flat_buf = buffer_with_options(
        &line,
        BufferOptions {
            distance: 1.0,
            quadrant_segments: 8,
            cap_style: BufferCapStyle::Flat,
            join_style: BufferJoinStyle::Bevel,
        },
    )
    .unwrap();
    assert!(approx_eq(planar_area(&flat_buf), 20.0, 0.05));

    // Polygon negative buffer (erosion): 10x10 eroded by -2 -> 6x6 = 36
    let sq = Geometry::Polygon(bbox_to_polygon(BBox2D::new(0.0, 0.0, 10.0, 10.0).unwrap()));
    let eroded = ops.buffer(&sq, -2.0, 8).unwrap();
    assert!(approx_eq(planar_area(&eroded), 36.0, 0.1));
}

// ============================================================================
// GEO-11: Label Anchor (Centroid, Interior Point, Polylabel)
// ============================================================================

#[test]
fn geo11_polylabel_inside_concave_c_shape_and_donut() {
    let ops = DefaultSpatialOps::default();

    // Concave C-shaped polygon whose geometric centroid lies OUTSIDE in the hollow bay
    let c_poly = polygon![
        (x: 0.0, y: 0.0),
        (x: 10.0, y: 0.0),
        (x: 10.0, y: 2.0),
        (x: 2.0, y: 2.0),
        (x: 2.0, y: 8.0),
        (x: 10.0, y: 8.0),
        (x: 10.0, y: 10.0),
        (x: 0.0, y: 10.0),
        (x: 0.0, y: 0.0),
    ];
    let c_geom = Geometry::Polygon(c_poly.clone());
    let cent = centroid(&c_geom).unwrap();
    assert!(
        !c_poly.contains(&Point(cent)),
        "centroid should be outside C-shape"
    );

    let anchor = ops.label_anchor(&c_geom).unwrap();
    assert!(
        c_poly.contains(&Point(anchor)),
        "polylabel anchor {anchor:?} must be strictly inside C-shape"
    );

    // Donut polygon whose centroid (5, 5) sits in the center hole
    let donut = sample_polygon_with_hole();
    let donut_geom = Geometry::Polygon(donut.clone());
    let donut_cent = centroid(&donut_geom).unwrap();
    assert!(!donut.contains(&Point(donut_cent)));

    let donut_anchor = ops.label_anchor(&donut_geom).unwrap();
    assert!(
        donut.contains(&Point(donut_anchor)),
        "polylabel anchor {donut_anchor:?} must avoid hole"
    );

    // LineString midpoint
    let line = Geometry::LineString(line_string![(x: 0.0, y: 0.0), (x: 10.0, y: 0.0)]);
    let line_anchor = ops.label_anchor(&line).unwrap();
    assert!(approx_eq(line_anchor.x, 5.0, 1e-6));
    assert!(approx_eq(line_anchor.y, 0.0, 1e-6));
}

// ============================================================================
// GEO-12: Planar & WGS84 Ellipsoidal Area / Length
// ============================================================================

#[test]
fn geo12_planar_and_wgs84_ellipsoidal_measurements() {
    // London to Paris geodesic length ≈ 343,923 m
    let london_paris = Geometry::LineString(line_string![
        (x: -0.1278, y: 51.5074),
        (x: 2.3522, y: 48.8566),
    ]);
    let dist_m = ellipsoidal_length(&london_paris);
    assert!(approx_eq(dist_m, 343_923.0, 50.0));

    // 1° x 1° box at equator: ~12,308,778,361 m² regardless of CCW or CW ring orientation!
    let ccw_deg = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 1.0, y: 0.0),
        (x: 1.0, y: 1.0),
        (x: 0.0, y: 1.0),
        (x: 0.0, y: 0.0),
    ]);
    let cw_deg = Geometry::Polygon(polygon![
        (x: 0.0, y: 0.0),
        (x: 0.0, y: 1.0),
        (x: 1.0, y: 1.0),
        (x: 1.0, y: 0.0),
        (x: 0.0, y: 0.0),
    ]);
    let area_ccw = ellipsoidal_area(&ccw_deg);
    let area_cw = ellipsoidal_area(&cw_deg);
    assert!(approx_eq(area_ccw, 12_308_778_361.0, 1_000_000.0));
    assert!(approx_eq(area_ccw, area_cw, 1.0));
}

// ============================================================================
// GEO-13: Batch Coordinate Transformation
// ============================================================================

#[test]
fn geo13_batch_transform_and_helpers() {
    let geoms = sample_all_geometries();
    let mut batch_calls = 0usize;
    let transformed = transform_geometry_batch(&geoms, |coords| {
        batch_calls += 1;
        for c in coords.iter_mut() {
            c.x = c.x * 2.0 + 10.0;
            c.y -= 5.0;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        batch_calls, 1,
        "entire batch should transform in one slice call"
    );

    for (orig, got) in geoms.iter().zip(transformed.iter()) {
        let single = transform_geometry(orig, |c| {
            Ok(Coord {
                x: c.x * 2.0 + 10.0,
                y: c.y - 5.0,
            })
        })
        .unwrap();
        assert_eq!(&single, got);
    }

    // Preserves Z/M & updates SRID
    let gs_list = vec![GsGeometry::with_z(
        Geometry::Point(Point::new(1.0, 2.0)),
        Some(4326),
        vec![99.5],
    )
    .unwrap()];
    let out = transform_gs_geometry_batch(&gs_list, Some(3857), |coords| {
        coords[0].x += 100.0;
        Ok(())
    })
    .unwrap();
    assert_eq!(out[0].srid, Some(3857));
    assert_eq!(out[0].z_values, vec![99.5]);
    assert_eq!(out[0].geom, Geometry::Point(Point::new(101.0, 2.0)));

    // Axis swap & rounding
    let p = Geometry::Point(Point::new(116.123456, 39.987654));
    assert_eq!(
        swap_xy(&p),
        Geometry::Point(Point::new(39.987654, 116.123456))
    );
    assert_eq!(
        round_coordinates(&p, 3),
        Geometry::Point(Point::new(116.123, 39.988))
    );
}

// ============================================================================
// GEO-14: R-tree SpatialIndex<T> & LabelCollisionIndex
// ============================================================================

#[test]
fn geo14_rtree_spatial_index_and_label_collision() {
    let mut entries = Vec::with_capacity(100);
    for row in 0..10 {
        for col in 0..10 {
            let id = row * 10 + col;
            let bbox = BBox2D::new(
                col as f64 * 10.0,
                row as f64 * 10.0,
                col as f64 * 10.0 + 8.0,
                row as f64 * 10.0 + 8.0,
            )
            .unwrap();
            entries.push((bbox, id));
        }
    }
    let mut idx = SpatialIndex::from_bboxes(entries);
    assert_eq!(idx.len(), 100);
    assert_eq!(idx.bounds(), BBox2D::new(0.0, 0.0, 98.0, 98.0));

    let hits = idx.query_bbox(BBox2D::new(0.0, 0.0, 15.0, 15.0).unwrap());
    assert_eq!(hits.len(), 4);

    let contained = idx.query_contained_in(BBox2D::new(0.0, 0.0, 9.0, 9.0).unwrap());
    assert_eq!(contained, vec![&0]);

    let at_pt = idx.query_point(4.0, 4.0);
    assert_eq!(at_pt, vec![&0]);

    assert_eq!(idx.nearest_neighbor(95.0, 95.0), Some(&99));
    assert_eq!(idx.nearest_k(0.0, 0.0, 3).len(), 3);
    assert!(!idx.within_distance(4.0, 4.0, 5.0).is_empty());

    let removed = idx.retain_entries(|e| e.item < 50);
    assert_eq!(removed, 50);
    assert_eq!(idx.len(), 50);

    // Label collision detector
    let mut labels = LabelCollisionIndex::new();
    let b1 = BBox2D::new(0.0, 0.0, 40.0, 12.0).unwrap();
    let b2 = BBox2D::new(35.0, 5.0, 75.0, 17.0).unwrap(); // overlaps b1
    let b3 = BBox2D::new(50.0, 0.0, 90.0, 12.0).unwrap(); // disjoint
    assert!(labels.try_place(b1, 2.0));
    assert!(!labels.try_place(b2, 2.0));
    assert!(labels.try_place(b3, 2.0));
    assert_eq!(labels.len(), 2);
}

// ============================================================================
// GEO-15: Curved Geometry Linearization
// ============================================================================

#[test]
fn geo15_curve_linearization_accuracy_and_wkt_wkb() {
    // Semi-circle centered at (500_000, 4_500_000) with radius 100 (large UTM coords!)
    let cx = 500_000.0;
    let cy = 4_500_000.0;
    let r = 100.0;
    let cs = CircularString::new(vec![
        Coord { x: cx - r, y: cy },
        Coord { x: cx, y: cy + r },
        Coord { x: cx + r, y: cy },
    ])
    .unwrap();
    let lin =
        linearize_circular_string(&cs, LinearizationOptions::with_max_chord_error(0.01)).unwrap();
    assert!(lin.0.len() >= 16);
    for c in &lin.0 {
        let dist = (c.x - cx).hypot(c.y - cy);
        assert!(
            approx_eq(dist, r, 1e-6),
            "linearized vertex off-circle: dist={dist}"
        );
    }

    // Closed full-circle encoding (p0 == p2, p1 antipode) via curved WKT
    let full_circle = from_wkt("CURVEPOLYGON(CIRCULARSTRING(0 0, 10 0, 0 0))").unwrap();
    assert!(is_valid_geometry(&full_circle));
    // Circle diameter 10 -> radius 5 -> area ≈ 25π ≈ 78.54
    assert!(approx_eq(planar_area(&full_circle), 25.0 * PI, 0.5));

    // CompoundCurve + CurvePolygon WKT
    let cc = from_wkt("COMPOUNDCURVE((0 0, 0 5), CIRCULARSTRING(0 5, 5 10, 10 5), (10 5, 10 0))")
        .unwrap();
    assert!(geometry_vertex_count(&cc) > 10);

    // ISO WKB CircularString (type code 8)
    let mut wkb_cs = Vec::new();
    wkb_cs.push(1u8); // LE
    wkb_cs.extend_from_slice(&8u32.to_le_bytes()); // CircularString
    wkb_cs.extend_from_slice(&3u32.to_le_bytes());
    for (x, y) in [(0.0f64, 0.0f64), (1.0, 1.0), (2.0, 0.0)] {
        wkb_cs.extend_from_slice(&x.to_le_bytes());
        wkb_cs.extend_from_slice(&y.to_le_bytes());
    }
    let decoded_arc = from_wkb(&wkb_cs).unwrap();
    assert!(matches!(decoded_arc, Geometry::LineString(ref ls) if ls.0.len() >= 10));
}

// ============================================================================
// GEO-16: Oversized Geometry Guardrails & Chunked Subdivision
// ============================================================================

#[test]
fn geo16_guardrails_subdivision_and_cancellation() {
    // Construct a 512-vertex circular polygon
    let n = 512usize;
    let mut ring = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let a = 2.0 * PI * (i as f64 / n as f64);
        ring.push(Coord {
            x: 100.0 * a.cos(),
            y: 100.0 * a.sin(),
        });
    }
    let big_poly = Geometry::Polygon(Polygon::new(LineString::new(ring), Vec::new()));
    let orig_area = planar_area(&big_poly);

    // Guardrail rejects when limit < 513
    let tight = GeometryLimits {
        max_vertices: 200,
        ..Default::default()
    };
    assert!(check_geometry_limits(&big_poly, &tight).is_err());

    // Payload byte limit
    let small_bytes = GeometryLimits {
        max_encoded_bytes: 16,
        ..Default::default()
    };
    assert!(matches!(
        from_wkt_with_limits("LINESTRING(0 0, 1 1, 2 2, 3 3)", &small_bytes),
        Err(GsError::PayloadTooLarge { .. })
    ));

    // Subdivide into chunks with <= 64 vertices each, conserving total area!
    let chunks = subdivide_geometry(&big_poly, 64, 10).unwrap();
    assert!(chunks.len() >= 4);
    let mut sum_area = 0.0;
    for chunk in &chunks {
        assert!(geometry_vertex_count(chunk) <= 64);
        sum_area += planar_area(chunk);
    }
    assert!(approx_eq(sum_area, orig_area, 1e-2));

    // Cancellation token aborts chunked processing immediately
    let token = CancellationToken::new();
    token.cancel();
    let res = process_in_chunks(
        &big_poly,
        &GeometryLimits {
            max_vertices_per_chunk: 64,
            ..Default::default()
        },
        Some(&token),
        |g| Ok(planar_area(g)),
    );
    assert!(matches!(res, Err(GsError::Cancelled)));
}

// ============================================================================
// Property-Based Round-Trip & Invariant Tests (`proptest`)
// ============================================================================

fn finite_coord_strategy() -> impl Strategy<Value = (f64, f64)> {
    ((-179.0f64..179.0f64), (-89.0f64..89.0f64))
        .prop_map(|(x, y)| ((x * 1e4).round() / 1e4, (y * 1e4).round() / 1e4))
}

proptest! {
    #[test]
    fn prop_point_zm_roundtrip_all_codecs(
        (x, y) in finite_coord_strategy(),
        z in -1000.0f64..9000.0f64,
        m in 0.0f64..10000.0f64,
        srid in prop::option::of(1i32..100_000i32),
        be in any::<bool>(),
    ) {
        let z = (z * 100.0).round() / 100.0;
        let m = (m * 100.0).round() / 100.0;
        let gs = GsGeometry::with_zm(
            Geometry::Point(Point::new(x, y)),
            srid,
            CoordDimension::Xyzm,
            vec![z],
            vec![m],
        ).unwrap();

        // EWKB LE/BE
        let order = if be { ByteOrder::BigEndian } else { ByteOrder::LittleEndian };
        let ewkb = to_ewkb_gs(&gs, order);
        let dec_ewkb = from_wkb_gs(&ewkb).unwrap();
        prop_assert_eq!(&dec_ewkb, &gs);

        // EWKT
        let ewkt = to_ewkt(&gs);
        let dec_ewkt = from_wkt_gs(&ewkt).unwrap();
        prop_assert_eq!(&dec_ewkt, &gs);

        // GeoJSON (4D position)
        let gj = to_geojson_gs(&gs, GeoJsonWriteOptions::default());
        let dec_gj = from_geojson_gs(&gj).unwrap();
        prop_assert_eq!(&dec_gj.geom, &gs.geom);
        prop_assert_eq!(&dec_gj.z_values, &gs.z_values);
        prop_assert_eq!(&dec_gj.m_values, &gs.m_values);

        // GML 3.2
        let gml = to_gml_gs(&gs, &GmlWriteOptions::default()).unwrap();
        let dec_gml = from_gml_gs(&gml).unwrap();
        prop_assert_eq!(&dec_gml.geom, &gs.geom);
        prop_assert_eq!(&dec_gml.z_values, &gs.z_values);
        prop_assert_eq!(&dec_gml.m_values, &gs.m_values);
        prop_assert_eq!(dec_gml.srid, gs.srid);

        // TWKB
        let twkb = to_twkb_gs(&gs, TwkbWriteOptions {
            xy_precision: 4,
            z_precision: 2,
            m_precision: 2,
            include_bbox: true,
            include_size: true,
        }).unwrap();
        let dec_twkb = from_twkb_gs(&twkb).unwrap();
        prop_assert_eq!(dec_twkb.dimension, CoordDimension::Xyzm);
        if let Geometry::Point(p) = dec_twkb.geom {
            prop_assert!((p.x() - x).abs() <= 1e-4);
            prop_assert!((p.y() - y).abs() <= 1e-4);
        } else {
            prop_assert!(false, "expected Point");
        }
        prop_assert!((dec_twkb.z_values[0] - z).abs() <= 1e-2);
        prop_assert!((dec_twkb.m_values[0] - m).abs() <= 1e-2);
    }

    #[test]
    fn prop_linestring_roundtrip_wkb_wkt_geojson_gml(
        pts in prop::collection::vec(finite_coord_strategy(), 2..20)
    ) {
        let coords: Vec<Coord<f64>> = pts.into_iter().map(|(x, y)| Coord { x, y }).collect();
        let geom = Geometry::LineString(LineString::new(coords));

        prop_assert_eq!(&from_wkb(&to_wkb(&geom)).unwrap(), &geom);
        prop_assert_eq!(&from_wkt(&to_wkt(&geom)).unwrap(), &geom);
        prop_assert_eq!(&from_geojson(&to_geojson(&geom)).unwrap(), &geom);
        let gml = to_gml(&geom, &GmlWriteOptions::default()).unwrap();
        prop_assert_eq!(&from_gml(&gml).unwrap(), &geom);
    }

    #[test]
    fn prop_polygon_roundtrip_all_codecs(
        x0 in -150.0f64..150.0f64,
        y0 in -70.0f64..70.0f64,
        w in 0.5f64..20.0f64,
        h in 0.5f64..20.0f64,
    ) {
        let x0 = (x0 * 1e4).round() / 1e4;
        let y0 = (y0 * 1e4).round() / 1e4;
        let x1 = ((x0 + w) * 1e4).round() / 1e4;
        let y1 = ((y0 + h) * 1e4).round() / 1e4;
        let bbox = BBox2D::new(x0, y0, x1, y1).unwrap();
        let geom = Geometry::Polygon(bbox_to_polygon(bbox));

        prop_assert_eq!(&from_wkb(&to_wkb(&geom)).unwrap(), &geom);
        prop_assert_eq!(&from_wkt(&to_wkt(&geom)).unwrap(), &geom);
        prop_assert_eq!(&from_geojson(&to_geojson(&geom)).unwrap(), &geom);
        for version in [GmlVersion::Gml2, GmlVersion::Gml31, GmlVersion::Gml32] {
            let xml = to_gml(&geom, &GmlWriteOptions { version, ..Default::default() }).unwrap();
            prop_assert_eq!(&from_gml(&xml).unwrap(), &geom);
        }
        let twkb = to_twkb(&geom).unwrap();
        let dec = from_twkb(&twkb).unwrap();
        prop_assert!((planar_area(&dec) - planar_area(&geom)).abs() <= 1e-3);
    }

    #[test]
    fn prop_boolean_inclusion_exclusion_and_clip_area_bound(
        ax0 in -50.0f64..20.0f64,
        ay0 in -50.0f64..20.0f64,
        aw in 1.0f64..30.0f64,
        ah in 1.0f64..30.0f64,
        bx0 in -50.0f64..20.0f64,
        by0 in -50.0f64..20.0f64,
        bw in 1.0f64..30.0f64,
        bh in 1.0f64..30.0f64,
    ) {
        let ba = BBox2D::new(ax0, ay0, ax0 + aw, ay0 + ah).unwrap();
        let bb = BBox2D::new(bx0, by0, bx0 + bw, by0 + bh).unwrap();
        let pa = Geometry::Polygon(bbox_to_polygon(ba));
        let pb = Geometry::Polygon(bbox_to_polygon(bb));

        let area_a = planar_area(&pa);
        let area_b = planar_area(&pb);
        let area_inter = boolean_intersect(&pa, &pb).unwrap().map_or(0.0, |g| planar_area(&g));
        let area_union = boolean_union(&pa, &pb).unwrap().map_or(0.0, |g| planar_area(&g));
        let area_clip = clip_to_bbox(&pa, bb).unwrap().map_or(0.0, |g| planar_area(&g));

        // Inclusion-exclusion principle: Area(A ∪ B) + Area(A ∩ B) == Area(A) + Area(B)
        prop_assert!((area_union + area_inter - (area_a + area_b)).abs() <= 1e-4);
        // Clipping to B equals intersecting with B and never exceeds Area(A)
        prop_assert!((area_clip - area_inter).abs() <= 1e-4);
        prop_assert!(area_clip <= area_a + 1e-6);
    }
}
