//! Parameterized SQL compilation (`EXP-15`), pushdown splitting (`EXP-19`),
//! SQL injection resistance, XML XXE blocking, and DoS complexity guardrail tests (`EXP-20`).

use gs_cql2::{
    compile_sql, compile_sql_with_config, parse_cql2_json, parse_cql2_text, parse_ecql,
    parse_fes_xml, parse_with_limits, split_pushdown, validate_sql_identifier, FilterDialect,
    GpkgRtreeConfig, Literal, ParserLimits, PlaceholderStyle, SqlCompilerConfig, SqlDialect,
};
use std::collections::BTreeMap;

fn standard_col_map() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    m.insert("name".to_owned(), "city_name".to_owned());
    m.insert("pop".to_owned(), "population".to_owned());
    m.insert("country".to_owned(), "country_code".to_owned());
    m.insert("geom".to_owned(), "geom".to_owned());
    m.insert("tags".to_owned(), "tags".to_owned());
    m.insert("ts".to_owned(), "observed_at".to_owned());
    m
}

#[test]
fn postgis_parameterized_sql_compilation() {
    let cols = standard_col_map();
    let cfg = SqlCompilerConfig::for_dialect(SqlDialect::PostGis)
        .with_srid(4326)
        .with_resource_id_column("fid");

    let expr = parse_cql2_text(
        "pop >= 100000 AND name ILIKE 'bei%' ESCAPE '\\' AND S_INTERSECTS(geom, BBOX(110, 30, 120, 40)) AND A_OVERLAPS(tags, ['capital'])",
    )
    .unwrap();

    let compiled = compile_sql_with_config(&cfg, &expr, &cols).unwrap();
    assert!(compiled.residual.is_none());
    assert!(compiled.sql.contains("\"population\" >= $1"));
    assert!(compiled.sql.contains("\"city_name\" ILIKE $2 ESCAPE $3"));
    assert!(compiled
        .sql
        .contains("ST_Intersects(\"geom\", ST_MakeEnvelope($4, $5, $6, $7, $8))"));
    assert!(compiled.sql.contains("\"tags\" && $9"));

    // Verify exact bind parameter sequence
    assert_eq!(compiled.params.len(), 9);
    assert_eq!(compiled.params[0], Literal::Int(100_000));
    assert_eq!(compiled.params[1], Literal::String("bei%".to_owned()));
    assert_eq!(compiled.params[2], Literal::String("\\".to_owned()));
    assert_eq!(compiled.params[3], Literal::Float(110.0));
    assert_eq!(compiled.params[7], Literal::Int(4326));
    assert_eq!(
        compiled.params[8],
        Literal::Array(vec![Literal::String("capital".to_owned())])
    );

    // DWITHIN / BEYOND in PostGIS with WKT geometry bound as parameter (NOT interpolated!)
    let dwithin = parse_ecql("DWITHIN(geom, POINT(116.4 39.9), 2, km)").unwrap();
    let compiled_dw = compile_sql_with_config(&cfg, &dwithin, &cols).unwrap();
    assert!(compiled_dw.residual.is_none());
    assert_eq!(
        compiled_dw.sql,
        "ST_DWithin(\"geom\", ST_GeomFromText($1, $2), $3)"
    );
    assert!(!compiled_dw.sql.contains("POINT"));
    assert!(!compiled_dw.sql.contains("2000"));
    assert_eq!(
        compiled_dw.params[0],
        Literal::String("POINT(116.4 39.9)".to_owned())
    );
    assert_eq!(compiled_dw.params[1], Literal::Int(4326));
    assert_eq!(compiled_dw.params[2], Literal::Float(2000.0));
}

#[test]
fn sqlite_geopackage_parameterized_sql_and_rtree_pushdown() {
    let cols = standard_col_map();
    let expr = parse_cql2_text("pop > 500 AND name ILIKE 'sha%'").unwrap();

    let compiled = compile_sql(SqlDialect::SqliteGeoPackage, &expr, &cols).unwrap();
    assert!(compiled.residual.is_none());
    assert!(compiled.sql.contains("\"population\" > ?1"));
    assert!(compiled.sql.contains("LOWER(\"city_name\") LIKE LOWER(?2)"));
    assert_eq!(compiled.params.len(), 2);

    // Positional `?` placeholder style option
    let pos_cfg = SqlCompilerConfig::for_dialect(SqlDialect::SqliteGeoPackage)
        .with_placeholder_style(PlaceholderStyle::QuestionPositional);
    let pos_compiled = compile_sql_with_config(&pos_cfg, &expr, &cols).unwrap();
    assert!(!pos_compiled.sql.contains("?1"));
    assert!(pos_compiled.sql.contains("\"population\" > ?"));

    // GeoPackage R-tree: BBOX pushes down completely; S_INTERSECTS pushes R-tree BBOX prefilter + keeps exact residual!
    let rtree_cfg = SqlCompilerConfig::for_dialect(SqlDialect::SqliteGeoPackage).with_gpkg_rtree(
        GpkgRtreeConfig {
            rtree_table: "rtree_cities_geom".to_owned(),
            id_column: "fid".to_owned(),
            geom_column: "geom".to_owned(),
        },
    );

    let bbox_expr = parse_ecql("BBOX(geom, 110, 30, 120, 40)").unwrap();
    let bbox_sql = compile_sql_with_config(&rtree_cfg, &bbox_expr, &cols).unwrap();
    assert!(bbox_sql.residual.is_none());
    assert!(bbox_sql
        .sql
        .contains("SELECT id FROM \"rtree_cities_geom\" WHERE maxx >= ?1 AND minx <= ?2 AND maxy >= ?3 AND miny <= ?4"));
    assert_eq!(bbox_sql.params.len(), 4);

    let inter_expr =
        parse_cql2_text("pop > 100 AND S_INTERSECTS(geom, POLYGON((0 0, 10 0, 10 10, 0 10, 0 0)))")
            .unwrap();
    let inter_sql = compile_sql_with_config(&rtree_cfg, &inter_expr, &cols).unwrap();
    assert!(inter_sql.sql.contains("\"population\" > ?1"));
    assert!(inter_sql.sql.contains("rtree_cities_geom"));
    assert!(
        inter_sql.residual.is_some(),
        "topological S_INTERSECTS must retain exact in-memory residual on GeoPackage"
    );

    // S_DISJOINT must NOT push down a BBOX prefilter (would falsely exclude disjoint rows!)
    let disj_expr =
        parse_cql2_text("S_DISJOINT(geom, POLYGON((0 0, 1 0, 1 1, 0 1, 0 0)))").unwrap();
    let disj_plan = split_pushdown(&disj_expr, &rtree_cfg, &cols);
    assert!(disj_plan.pushdown.is_none());
    assert_eq!(disj_plan.residual, Some(disj_expr));
}

#[test]
fn pushdown_splitting_soundness_for_and_or_not_and_env() {
    let cols = standard_col_map();
    let sqlite_cfg = SqlCompilerConfig::for_dialect(SqlDialect::SqliteGeoPackage);

    // AND: pushable half goes to SQL, unpushable (env(), arrays) goes to residual
    let and_expr =
        parse_cql2_text("pop > 1000 AND env('tier', 'gold') = 'gold' AND A_CONTAINS(tags, ['a'])")
            .unwrap();
    let compiled = compile_sql_with_config(&sqlite_cfg, &and_expr, &cols).unwrap();
    assert_eq!(compiled.sql, "(\"population\" > ?1)");
    assert_eq!(compiled.params, vec![Literal::Int(1000)]);
    assert!(compiled.residual.is_some());

    // OR: NEVER split across OR — whole OR must run in residual if either side is non-pushable!
    let or_expr = parse_cql2_text("pop > 1000 OR env('allow_all', FALSE) = TRUE").unwrap();
    let or_compiled = compile_sql_with_config(&sqlite_cfg, &or_expr, &cols).unwrap();
    assert_eq!(or_compiled.sql, "1 = 1");
    assert!(or_compiled.params.is_empty());
    assert_eq!(or_compiled.residual, Some(or_expr));

    // NOT: NEVER partially push under NOT!
    let not_expr = parse_cql2_text("NOT (pop > 1000 AND A_CONTAINS(tags, ['a']))").unwrap();
    let not_compiled = compile_sql_with_config(&sqlite_cfg, &not_expr, &cols).unwrap();
    assert_eq!(not_compiled.sql, "1 = 1");
    assert_eq!(not_compiled.residual, Some(not_expr));

    // Temporal interval pushdown: T_DURING pushes range SQL; T_MEETS falls back to residual
    let during_expr =
        parse_cql2_text("T_DURING(ts, INTERVAL('2025-01-01T00:00:00Z', '2025-12-31T00:00:00Z'))")
            .unwrap();
    let pg_during = compile_sql(SqlDialect::PostGis, &during_expr, &cols).unwrap();
    assert!(pg_during.residual.is_none());
    assert_eq!(
        pg_during.sql,
        "(\"observed_at\" > $1 AND \"observed_at\" < $2)"
    );
    assert_eq!(pg_during.params.len(), 2);

    let meets_expr =
        parse_cql2_text("T_MEETS(ts, INTERVAL('2025-01-01T00:00:00Z', '2025-12-31T00:00:00Z'))")
            .unwrap();
    let pg_meets = compile_sql(SqlDialect::PostGis, &meets_expr, &cols).unwrap();
    assert_eq!(pg_meets.sql, "1 = 1");
    assert_eq!(pg_meets.residual, Some(meets_expr));
}

#[test]
fn sql_injection_resistance_across_literals_like_ids_and_identifiers() {
    let cols = standard_col_map();
    let payloads = [
        "'; DROP TABLE layers; --",
        "' OR '1'='1",
        "Robert'); DROP TABLE students;--",
        "1 UNION SELECT password FROM security_users --",
        "\\'; DELETE FROM catalog_changelog; /*",
    ];

    for payload in payloads {
        let escaped = payload.replace('\'', "''");
        let cql = format!("name = '{escaped}' AND country LIKE '{escaped}'");
        let expr = parse_cql2_text(&cql).unwrap();

        for dialect in [SqlDialect::PostGis, SqlDialect::SqliteGeoPackage] {
            let compiled = compile_sql(dialect, &expr, &cols).unwrap();
            assert!(
                !compiled.sql.contains("DROP")
                    && !compiled.sql.contains("UNION")
                    && !compiled.sql.contains("DELETE")
                    && !compiled.sql.contains("--")
                    && !compiled.sql.contains('\''),
                "SQL injection payload leaked into SQL ({dialect:?}): {}",
                compiled.sql
            );
            assert_eq!(compiled.params.len(), 2);
            assert_eq!(compiled.params[0], Literal::String(payload.to_owned()));
            assert_eq!(compiled.params[1], Literal::String(payload.to_owned()));
        }
    }

    // Malicious ResourceId must be bound as parameter, never interpolated
    let pg_rid = SqlCompilerConfig::for_dialect(SqlDialect::PostGis).with_resource_id_column("fid");
    let evil_rid = parse_ecql("IN ('fid.1''; DROP TABLE layers; --')").unwrap();
    let compiled_rid = compile_sql_with_config(&pg_rid, &evil_rid, &cols).unwrap();
    assert_eq!(compiled_rid.sql, "\"fid\" IN ($1)");
    assert!(!compiled_rid.sql.contains("DROP"));

    // Malicious property name NOT in column_map MUST NOT be emitted into SQL
    let evil_prop = parse_cql2_text("\"name; DROP TABLE users; --\" = 'x'").unwrap();
    let compiled_evil_prop = compile_sql(SqlDialect::PostGis, &evil_prop, &cols).unwrap();
    assert_eq!(compiled_evil_prop.sql, "1 = 1");
    assert!(!compiled_evil_prop.sql.contains("DROP"));
    assert_eq!(compiled_evil_prop.residual, Some(evil_prop));

    // Malicious physical column target in column_map itself MUST be rejected with Err!
    let mut bad_map = cols.clone();
    bad_map.insert("evil".to_owned(), "id; DROP TABLE users".to_owned());
    let q = parse_cql2_text("pop > 1").unwrap();
    assert!(compile_sql(SqlDialect::PostGis, &q, &bad_map).is_err());

    // Direct validate_sql_identifier checks
    assert!(validate_sql_identifier("valid_col_1").is_ok());
    assert!(validate_sql_identifier("public.cities").is_ok());
    assert!(validate_sql_identifier("col; DROP TABLE x").is_err());
    assert!(validate_sql_identifier("col\" OR 1=1").is_err());
    assert!(validate_sql_identifier("a.b.c").is_err());
    assert!(validate_sql_identifier("").is_err());
}

#[test]
fn xml_xxe_doctype_and_custom_entities_strictly_rejected() {
    let xxe = r#"<?xml version="1.0"?>
    <!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///etc/passwd"> ]>
    <fes:Filter xmlns:fes="http://www.opengis.net/fes/2.0">
      <fes:PropertyIsEqualTo>
        <fes:ValueReference>name</fes:ValueReference>
        <fes:Literal>&xxe;</fes:Literal>
      </fes:PropertyIsEqualTo>
    </fes:Filter>"#;
    let err = parse_fes_xml(FilterDialect::Fes20Xml, xxe).unwrap_err();
    assert!(
        err.to_string().contains("DOCTYPE") || err.to_string().contains("forbidden"),
        "unexpected error: {err}"
    );

    let unknown_entity = r#"
    <fes:Filter xmlns:fes="http://www.opengis.net/fes/2.0">
      <fes:PropertyIsEqualTo>
        <fes:ValueReference>name</fes:ValueReference>
        <fes:Literal>&secret_entity;</fes:Literal>
      </fes:PropertyIsEqualTo>
    </fes:Filter>"#;
    let err2 = parse_fes_xml(FilterDialect::Fes20Xml, unknown_entity).unwrap_err();
    assert!(err2.to_string().contains("forbidden"));
}

#[test]
fn dos_caps_max_depth_max_nodes_max_input_bytes_all_dialects() {
    let tight = ParserLimits {
        max_depth: 8,
        max_nodes: 20,
        max_input_bytes: 2048,
        max_pattern_len: 64,
    };

    // Deep nesting in CQL2-Text (would stack-overflow if unbounded!)
    let deep_text = format!("{}a = 1{}", "(".repeat(200), ")".repeat(200));
    assert!(parse_with_limits(FilterDialect::Cql2Text, &deep_text, &tight).is_err());

    // Excessive nodes in CQL2-Text
    let wide_text = (0..30)
        .map(|i| format!("x = {i}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    assert!(parse_with_limits(FilterDialect::Cql2Text, &wide_text, &tight).is_err());

    // Oversized input bytes
    let huge_text = format!("name = '{}'", "a".repeat(3000));
    assert!(parse_with_limits(FilterDialect::Cql2Text, &huge_text, &tight).is_err());

    // Deep nesting in CQL2-JSON
    let mut deep_json = r#"{"op":"=","args":[{"property":"a"},1]}"#.to_owned();
    for _ in 0..15 {
        deep_json = format!(r#"{{"op":"not","args":[{deep_json}]}}"#);
    }
    assert!(parse_cql2_json(&deep_json, &tight).is_err());

    // Deep nesting in FES 2.0 XML
    let mut deep_xml =
        "<fes:PropertyIsEqualTo><fes:ValueReference>a</fes:ValueReference><fes:Literal>1</fes:Literal></fes:PropertyIsEqualTo>"
            .to_owned();
    for _ in 0..15 {
        deep_xml = format!("<fes:Not>{deep_xml}</fes:Not>");
    }
    let wrapped_xml =
        format!("<fes:Filter xmlns:fes=\"http://www.opengis.net/fes/2.0\">{deep_xml}</fes:Filter>");
    assert!(parse_with_limits(FilterDialect::Fes20Xml, &wrapped_xml, &tight).is_err());

    // Overlong LIKE pattern rejected
    let long_like = format!("name LIKE '{}'", "%a".repeat(50));
    assert!(parse_with_limits(FilterDialect::Cql2Text, &long_like, &tight).is_err());
}
