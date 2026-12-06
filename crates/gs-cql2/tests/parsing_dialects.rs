//! Comprehensive parsing tests across all filter dialects:
//! CQL2-Text, CQL2-JSON, Classic CQL, ECQL, OGC Filter 1.0, Filter 1.1, and FES 2.0 XML.

use chrono::{NaiveDate, TimeZone, Utc};
use geo_types::{Geometry, Point};
use gs_cql2::{
    parse_cql, parse_cql2_json, parse_cql2_text, parse_ecql, parse_fes_xml, parse_filter,
    to_cql2_json_string, to_cql2_text, to_fes20_xml, ArrayOp, BinaryOp, Expr, FilterDialect,
    Literal, ParserLimits, SpatialOp, TemporalOp,
};
use gs_kernel::BBox2D;

#[test]
fn cql2_text_logical_precedence_and_comparisons() {
    // AND binds tighter than OR; NOT binds tighter than AND
    let expr = parse_cql2_text("a = 1 OR NOT b <> 2 AND c >= 3.5").unwrap();
    let expected = Expr::binary(
        BinaryOp::Or,
        Expr::binary(
            BinaryOp::Eq,
            Expr::property("a"),
            Expr::literal(Literal::Int(1)),
        ),
        Expr::binary(
            BinaryOp::And,
            Expr::Not(Box::new(Expr::binary(
                BinaryOp::Neq,
                Expr::property("b"),
                Expr::literal(Literal::Int(2)),
            ))),
            Expr::binary(
                BinaryOp::Gte,
                Expr::property("c"),
                Expr::literal(Literal::Float(3.5)),
            ),
        ),
    );
    assert_eq!(expr, expected);

    // != synonym for <>
    let neq = parse_cql2_text("x != 'O''Brien'").unwrap();
    assert_eq!(
        neq,
        Expr::binary(
            BinaryOp::Neq,
            Expr::property("x"),
            Expr::literal(Literal::String("O'Brien".to_owned()))
        )
    );
}

#[test]
fn cql2_text_like_ilike_between_in_isnull() {
    let like = parse_cql2_text(r"name LIKE '100\%_%' ESCAPE '\'").unwrap();
    assert_eq!(
        like,
        Expr::Like {
            expr: Box::new(Expr::property("name")),
            pattern: r"100\%_%".to_owned(),
            case_insensitive: false,
            escape: Some('\\'),
        }
    );

    let not_ilike = parse_cql2_text("name NOT ILIKE 'beijing%'").unwrap();
    assert!(matches!(
        not_ilike,
        Expr::Not(inner) if matches!(*inner, Expr::Like { case_insensitive: true, .. })
    ));

    let casei_like = parse_cql2_text("CASEI(name) LIKE CASEI('sha%')").unwrap();
    assert!(matches!(
        casei_like,
        Expr::Like {
            case_insensitive: true,
            ..
        }
    ));

    let between = parse_cql2_text("pop BETWEEN 100 AND 500 + 50").unwrap();
    assert!(matches!(between, Expr::Between { negated: false, .. }));

    let not_between = parse_cql2_text("pop NOT BETWEEN 1 AND 10").unwrap();
    assert!(matches!(not_between, Expr::Between { negated: true, .. }));

    let in_list = parse_cql2_text("code IN ('CN', 'US', 'JP')").unwrap();
    assert!(matches!(
        in_list,
        Expr::InList {
            negated: false,
            ref items,
            ..
        } if items.len() == 3
    ));

    let not_in = parse_cql2_text("code NOT IN (1, 2)").unwrap();
    assert!(matches!(not_in, Expr::InList { negated: true, .. }));

    let is_null = parse_cql2_text("remark IS NULL").unwrap();
    assert_eq!(
        is_null,
        Expr::IsNull {
            expr: Box::new(Expr::property("remark")),
            negated: false
        }
    );

    let is_not_null = parse_cql2_text("remark IS NOT NULL").unwrap();
    assert_eq!(
        is_not_null,
        Expr::IsNull {
            expr: Box::new(Expr::property("remark")),
            negated: true
        }
    );
}

#[test]
fn cql2_text_arithmetic_precedence_and_case() {
    // ^ is right-associative and tighter than *, /, div, %, which are tighter than +, -
    let expr = parse_cql2_text("1 + 2 * 3 ^ 2 ^ 3 - 10 div 3 % 2").unwrap();
    let text = to_cql2_text(&expr).unwrap();
    let reparsed = parse_cql2_text(&text).unwrap();
    assert_eq!(expr, reparsed);

    let case_expr = parse_cql2_text(
        "CASE WHEN pop > 1000 THEN 'big' WHEN pop > 100 THEN 'med' ELSE 'small' END",
    )
    .unwrap();
    assert!(matches!(
        case_expr,
        Expr::Function { ref name, ref args } if name == "case" && args.len() == 5
    ));
}

#[test]
fn cql2_text_all_spatial_temporal_array_predicates() {
    // All 8 CQL2 topological spatial predicates + WKT + BBOX
    let spatial_cases = [
        (
            "S_INTERSECTS(geom, POINT(116.4 39.9))",
            SpatialOp::Intersects,
        ),
        (
            "S_CONTAINS(geom, POLYGON((0 0, 10 0, 10 10, 0 10, 0 0)))",
            SpatialOp::Contains,
        ),
        ("S_WITHIN(geom, BBOX(0, 0, 10, 10))", SpatialOp::Within),
        (
            "S_DISJOINT(geom, LINESTRING(0 0, 5 5))",
            SpatialOp::Disjoint,
        ),
        (
            "S_TOUCHES(geom, MULTIPOINT((0 0), (1 1)))",
            SpatialOp::Touches,
        ),
        (
            "S_OVERLAPS(geom, BBOX(-180, -90, 0, 180, 90, 100))",
            SpatialOp::Overlaps,
        ),
        ("S_CROSSES(geom, LINESTRING(0 0, 1 1))", SpatialOp::Crosses),
        ("S_EQUALS(geom, POINT(0 0))", SpatialOp::Equals),
    ];
    for (src, expected_op) in spatial_cases {
        let parsed = parse_cql2_text(src).unwrap();
        assert!(
            matches!(parsed, Expr::Spatial { op, .. } if op == expected_op),
            "failed for {src}"
        );
    }

    // All 15 CQL2 temporal predicates + DATE / TIMESTAMP / INTERVAL
    let temporal_cases = [
        ("T_BEFORE(ts, DATE('2025-01-01'))", TemporalOp::TBefore),
        (
            "T_AFTER(ts, TIMESTAMP('2025-01-01T12:00:00Z'))",
            TemporalOp::TAfter,
        ),
        (
            "T_MEETS(span, INTERVAL('2025-01-01', '2025-06-30'))",
            TemporalOp::TMeets,
        ),
        (
            "T_METBY(span, INTERVAL('..', '2025-06-30'))",
            TemporalOp::TMetBy,
        ),
        (
            "T_OVERLAPS(span, INTERVAL('2025-01-01', '..'))",
            TemporalOp::TOverlaps,
        ),
        (
            "T_OVERLAPPEDBY(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TOverlappedBy,
        ),
        (
            "T_BEGINS(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TBegins,
        ),
        (
            "T_BEGUNBY(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TBegunBy,
        ),
        (
            "T_DURING(ts, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TDuring,
        ),
        (
            "T_CONTAINS(span, TIMESTAMP('2025-06-01T00:00:00Z'))",
            TemporalOp::TContains,
        ),
        (
            "T_ENDS(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TEnds,
        ),
        (
            "T_ENDEDBY(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TEndedBy,
        ),
        ("T_EQUALS(ts, DATE('2025-05-01'))", TemporalOp::TEquals),
        (
            "T_INTERSECTS(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TIntersects,
        ),
        (
            "T_DISJOINT(span, INTERVAL('2025-01-01', '2025-12-31'))",
            TemporalOp::TDisjoint,
        ),
    ];
    for (src, expected_op) in temporal_cases {
        let parsed = parse_cql2_text(src).unwrap();
        assert!(
            matches!(parsed, Expr::Temporal { op, .. } if op == expected_op),
            "failed for {src}"
        );
    }

    // All 4 CQL2 array predicates
    let array_cases = [
        ("A_EQUALS(tags, ['a', 'b'])", ArrayOp::AEquals),
        ("A_CONTAINS(tags, ['a'])", ArrayOp::AContains),
        (
            "A_CONTAINEDBY(tags, ['a', 'b', 'c'])",
            ArrayOp::AContainedBy,
        ),
        ("A_OVERLAPS(tags, [1, 2, 3])", ArrayOp::AOverlaps),
    ];
    for (src, expected_op) in array_cases {
        let parsed = parse_cql2_text(src).unwrap();
        assert!(
            matches!(parsed, Expr::Array { op, .. } if op == expected_op),
            "failed for {src}"
        );
    }
}

#[test]
fn cql_and_ecql_spatial_temporal_and_id_filters() {
    let bbox = parse_cql("BBOX(the_geom, -180, -90, 180, 90, 'EPSG:4326')").unwrap();
    assert_eq!(
        bbox,
        Expr::Spatial {
            op: SpatialOp::BBox,
            left: Box::new(Expr::property("the_geom")),
            right: Box::new(Expr::literal(Literal::BBox(
                BBox2D::new(-180.0, -90.0, 180.0, 90.0).unwrap()
            ))),
            distance: None,
            units: Some("EPSG:4326".to_owned()),
        }
    );

    let dwithin = parse_cql("DWITHIN(geom, POINT(10 20), 500, meters)").unwrap();
    assert_eq!(
        dwithin,
        Expr::Spatial {
            op: SpatialOp::DWithin,
            left: Box::new(Expr::property("geom")),
            right: Box::new(Expr::literal(Literal::Geometry(Geometry::Point(
                Point::new(10.0, 20.0)
            )))),
            distance: Some(500.0),
            units: Some("meters".to_owned()),
        }
    );

    let beyond = parse_ecql("BEYOND(geom, POINT(1 2), 2.5, statute miles)").unwrap();
    assert!(matches!(
        beyond,
        Expr::Spatial {
            op: SpatialOp::Beyond,
            distance: Some(d),
            units: Some(ref u),
            ..
        } if (d - 2.5).abs() < 1e-9 && u == "statute miles"
    ));

    let intersects = parse_ecql("INTERSECTS(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))").unwrap();
    assert!(matches!(
        intersects,
        Expr::Spatial {
            op: SpatialOp::Intersects,
            ..
        }
    ));

    assert_eq!(
        parse_cql("INCLUDE").unwrap(),
        Expr::literal(Literal::Bool(true))
    );
    assert_eq!(
        parse_cql("EXCLUDE").unwrap(),
        Expr::literal(Literal::Bool(false))
    );

    let ecql_ids = parse_ecql("IN ('cities.1', 'cities.42')").unwrap();
    assert_eq!(
        ecql_ids,
        Expr::ResourceId(vec!["cities.1".to_owned(), "cities.42".to_owned()])
    );

    let during_dur = parse_ecql("updated DURING 2025-01-01T00:00:00Z/P30D").unwrap();
    assert!(matches!(
        during_dur,
        Expr::Temporal {
            op: TemporalOp::TDuring,
            ..
        }
    ));

    let before_or_during =
        parse_cql("ts BEFORE OR DURING 2025-01-01T00:00:00Z/2025-06-01T00:00:00Z").unwrap();
    assert!(matches!(
        before_or_during,
        Expr::Binary {
            op: BinaryOp::Or,
            ..
        }
    ));
}

#[test]
fn cql2_json_parsing_and_roundtrip() {
    let raw = r#"{
        "op": "and",
        "args": [
            { "op": ">=", "args": [{ "property": "population" }, 100000] },
            { "op": "s_intersects", "args": [
                { "property": "geom" },
                { "type": "Polygon", "coordinates": [[[0,0],[10,0],[10,10],[0,10],[0,0]]] }
            ]},
            { "op": "t_during", "args": [
                { "property": "obs_time" },
                { "interval": ["2025-01-01", "2025-12-31"] }
            ]},
            { "op": "a_overlaps", "args": [
                { "property": "tags" },
                ["capital", "port"]
            ]},
            { "op": "like", "args": [
                { "op": "casei", "args": [{ "property": "name" }] },
                { "op": "casei", "args": ["bei%"] }
            ]}
        ]
    }"#;

    let expr = parse_cql2_json(raw, &ParserLimits::default()).unwrap();
    let reencoded = to_cql2_json_string(&expr).unwrap();
    let reparsed = parse_cql2_json(&reencoded, &ParserLimits::default()).unwrap();
    assert_eq!(expr, reparsed);

    // Date, Timestamp, BBox literals in CQL2-JSON
    let date_expr = parse_cql2_json(
        r#"{"op":"=","args":[{"property":"d"},{"date":"2026-06-15"}]}"#,
        &ParserLimits::default(),
    )
    .unwrap();
    assert_eq!(
        date_expr,
        Expr::binary(
            BinaryOp::Eq,
            Expr::property("d"),
            Expr::literal(Literal::Date(NaiveDate::from_ymd_opt(2026, 6, 15).unwrap()))
        )
    );

    let bbox_expr = parse_cql2_json(
        r#"{"op":"s_intersects","args":[{"property":"geom"},{"bbox":[110.0,30.0,120.0,40.0]}]}"#,
        &ParserLimits::default(),
    )
    .unwrap();
    assert!(matches!(
        bbox_expr,
        Expr::Spatial {
            op: SpatialOp::Intersects,
            ..
        }
    ));
}

#[test]
fn ogc_filter_10_11_and_fes_20_xml_parsing() {
    // Filter 1.0 XML with BBOX (gml:Box + gml:coordinates), PropertyIsLike (escape), FeatureId
    let fes10 = r#"
    <ogc:Filter xmlns:ogc="http://www.opengis.net/ogc" xmlns:gml="http://www.opengis.net/gml">
      <ogc:And>
        <ogc:PropertyIsGreaterThan>
          <ogc:PropertyName>population</ogc:PropertyName>
          <ogc:Literal>50000</ogc:Literal>
        </ogc:PropertyIsGreaterThan>
        <ogc:PropertyIsLike wildCard="*" singleChar="?" escape="\">
          <ogc:PropertyName>name</ogc:PropertyName>
          <ogc:Literal>Bei*?</ogc:Literal>
        </ogc:PropertyIsLike>
        <ogc:BBOX>
          <ogc:PropertyName>the_geom</ogc:PropertyName>
          <gml:Box srsName="EPSG:4326">
            <gml:coordinates>110.0,30.0 120.0,40.0</gml:coordinates>
          </gml:Box>
        </ogc:BBOX>
      </ogc:And>
    </ogc:Filter>
    "#;
    let ast10 = parse_fes_xml(FilterDialect::Fes10Xml, fes10).unwrap();
    assert!(ast10.referenced_properties().contains("population"));
    assert!(ast10.referenced_properties().contains("name"));
    assert!(ast10.referenced_properties().contains("the_geom"));

    // Filter 1.1 XML with GML 3.1 Polygon + DWithin + PropertyIsBetween
    let fes11 = r#"
    <ogc:Filter xmlns:ogc="http://www.opengis.net/ogc" xmlns:gml="http://www.opengis.net/gml">
      <ogc:And>
        <ogc:PropertyIsBetween>
          <ogc:PropertyName>elevation</ogc:PropertyName>
          <ogc:LowerBoundary><ogc:Literal>100</ogc:Literal></ogc:LowerBoundary>
          <ogc:UpperBoundary><ogc:Literal>2000</ogc:Literal></ogc:UpperBoundary>
        </ogc:PropertyIsBetween>
        <ogc:DWithin>
          <ogc:PropertyName>geom</ogc:PropertyName>
          <gml:Point><gml:pos>116.4 39.9</gml:pos></gml:Point>
          <ogc:Distance units="km">5.5</ogc:Distance>
        </ogc:DWithin>
      </ogc:And>
    </ogc:Filter>
    "#;
    let ast11 = parse_fes_xml(FilterDialect::Fes11Xml, fes11).unwrap();
    assert!(matches!(
        ast11,
        Expr::Binary {
            op: BinaryOp::And,
            ..
        }
    ));

    // FES 2.0 XML with ValueReference, During + TimePeriod, ResourceId
    let fes20 = r#"
    <fes:Filter xmlns:fes="http://www.opengis.net/fes/2.0" xmlns:gml="http://www.opengis.net/gml/3.2">
      <fes:And>
        <fes:During>
          <fes:ValueReference>timestamp</fes:ValueReference>
          <gml:TimePeriod>
            <gml:beginPosition>2025-01-01T00:00:00Z</gml:beginPosition>
            <gml:endPosition>2025-12-31T23:59:59Z</gml:endPosition>
          </gml:TimePeriod>
        </fes:During>
        <fes:Intersects>
          <fes:ValueReference>geom</fes:ValueReference>
          <gml:Polygon>
            <gml:exterior>
              <gml:LinearRing>
                <gml:posList srsDimension="2">0 0 10 0 10 10 0 10 0 0</gml:posList>
              </gml:LinearRing>
            </gml:exterior>
          </gml:Polygon>
        </fes:Intersects>
      </fes:And>
    </fes:Filter>
    "#;
    let ast20 = parse_filter(FilterDialect::Fes20Xml, fes20).unwrap();
    let reencoded_xml = to_fes20_xml(&ast20).unwrap();
    let reparsed20 = parse_filter(FilterDialect::Fes20Xml, &reencoded_xml).unwrap();
    assert_eq!(ast20, reparsed20);

    // FES 2.0 ResourceId list
    let rid_xml = r#"
    <fes:Filter xmlns:fes="http://www.opengis.net/fes/2.0">
      <fes:ResourceId rid="cities.1"/>
      <fes:ResourceId rid="cities.2"/>
    </fes:Filter>
    "#;
    let rid_ast = parse_filter(FilterDialect::Fes20Xml, rid_xml).unwrap();
    assert_eq!(
        rid_ast,
        Expr::ResourceId(vec!["cities.1".to_owned(), "cities.2".to_owned()])
    );

    // Verify timestamp bound precision in TimePeriod
    let expected_start = Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap();
    if let Expr::Binary { left, .. } = ast20 {
        if let Expr::Temporal { right, .. } = *left {
            assert!(matches!(
                *right,
                Expr::Literal(Literal::Interval { start: Some(s), .. }) if s == expected_start
            ));
        } else {
            panic!("expected Temporal on left");
        }
    }
}

#[test]
fn quoted_identifiers_and_xml_entity_escaping_roundtrip() {
    let expr = Expr::binary(
        BinaryOp::Eq,
        Expr::property("SELECT \"odd\" col"),
        Expr::literal(Literal::String("A & B < C > \"D\" 'E'".to_owned())),
    );
    let cql = to_cql2_text(&expr).unwrap();
    assert_eq!(parse_cql2_text(&cql).unwrap(), expr);

    let xml = to_fes20_xml(&expr).unwrap();
    assert!(!xml.contains("< C >"));
    assert_eq!(parse_fes_xml(FilterDialect::Fes20Xml, &xml).unwrap(), expr);
}
