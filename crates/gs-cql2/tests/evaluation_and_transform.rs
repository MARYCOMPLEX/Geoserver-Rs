//! Comprehensive tests for in-memory AST evaluation (`EXP-14`), extensible function registry
//! (`EXP-13`), constant folding/simplification (`EXP-16`), and property validation/mapping (`EXP-18`).

use chrono::{TimeZone, Utc};
use geo_types::{coord, Geometry, LineString, Point, Polygon};
use gs_cql2::{
    evaluate_expr, evaluate_predicate, like_match, parse_cql2_text, parse_ecql, simplify,
    DefaultFilterEngine, EvalContext, FilterEngine, FunctionRegistry, Literal, PropertyMapper,
};
use std::collections::BTreeMap;

fn sample_props() -> BTreeMap<String, Literal> {
    let mut m = BTreeMap::new();
    m.insert("name".to_owned(), Literal::String("Beijing".to_owned()));
    m.insert("country".to_owned(), Literal::String("CN".to_owned()));
    m.insert("pop".to_owned(), Literal::Int(21_890_000));
    m.insert("elevation".to_owned(), Literal::Float(43.5));
    m.insert("active".to_owned(), Literal::Bool(true));
    m.insert("note".to_owned(), Literal::Null);
    m.insert(
        "tags".to_owned(),
        Literal::Array(vec![
            Literal::String("capital".to_owned()),
            Literal::String("metro".to_owned()),
            Literal::String("north".to_owned()),
        ]),
    );
    m.insert(
        "ts".to_owned(),
        Literal::Timestamp(Utc.with_ymd_and_hms(2025, 6, 15, 12, 0, 0).unwrap()),
    );
    m
}

#[test]
fn three_valued_sql_logic_and_comparisons() {
    let engine = DefaultFilterEngine::new();
    let props = sample_props();

    // TRUE AND NULL -> NULL; FALSE AND NULL -> FALSE
    let e1 = parse_cql2_text("active = TRUE AND note = 'x'").unwrap();
    assert_eq!(engine.evaluate(&e1, &props, None).unwrap(), Literal::Null);

    let e2 = parse_cql2_text("active = FALSE AND note = 'x'").unwrap();
    assert_eq!(
        engine.evaluate(&e2, &props, None).unwrap(),
        Literal::Bool(false)
    );

    // TRUE OR NULL -> TRUE; FALSE OR NULL -> NULL
    let e3 = parse_cql2_text("active = TRUE OR note = 'x'").unwrap();
    assert_eq!(
        engine.evaluate(&e3, &props, None).unwrap(),
        Literal::Bool(true)
    );

    let e4 = parse_cql2_text("active = FALSE OR note = 'x'").unwrap();
    assert_eq!(engine.evaluate(&e4, &props, None).unwrap(), Literal::Null);

    // NOT NULL -> NULL
    let e5 = parse_cql2_text("NOT (note = 'x')").unwrap();
    assert_eq!(engine.evaluate(&e5, &props, None).unwrap(), Literal::Null);

    // Numeric promotion: Int vs Float
    let e6 = parse_cql2_text("pop = 21890000.0 AND elevation < 44").unwrap();
    assert_eq!(
        engine.evaluate(&e6, &props, None).unwrap(),
        Literal::Bool(true)
    );

    // IS NULL / IS NOT NULL
    let e7 = parse_cql2_text("note IS NULL AND name IS NOT NULL").unwrap();
    assert_eq!(
        engine.evaluate(&e7, &props, None).unwrap(),
        Literal::Bool(true)
    );

    // BETWEEN and IN with NULL
    let e8 =
        parse_cql2_text("pop BETWEEN 10000000 AND 30000000 AND country IN ('CN', 'JP')").unwrap();
    assert_eq!(
        engine.evaluate(&e8, &props, None).unwrap(),
        Literal::Bool(true)
    );
    let e9 = parse_cql2_text("country NOT IN ('US', NULL)").unwrap();
    assert_eq!(engine.evaluate(&e9, &props, None).unwrap(), Literal::Null);
}

#[test]
fn like_ilike_escape_and_redos_resistance() {
    assert!(like_match("Beijing", "Bei%", false, '\\'));
    assert!(!like_match("Beijing", "bei%", false, '\\'));
    assert!(like_match("Beijing", "bei%", true, '\\'));
    assert!(like_match("100%_ok", r"100\%\_ok", false, '\\'));
    assert!(!like_match("100XX_ok", r"100\%\_ok", false, '\\'));
    assert!(like_match("北京市海淀区", "北京_海%", false, '\\'));

    // Adversarial ReDoS pattern that explodes exponential regex engines must finish instantly
    let evil_text = "a".repeat(250);
    let evil_pattern = "%a%a%a%a%a%a%a%a%a%a%a%a%a%a%a%b";
    assert!(!like_match(&evil_text, evil_pattern, false, '\\'));
}

#[test]
fn arithmetic_division_by_zero_and_short_circuit_conditionals() {
    let engine = DefaultFilterEngine::new();
    let mut props = sample_props();
    props.insert("denom".to_owned(), Literal::Int(0));

    let div_zero = parse_cql2_text("10 / denom").unwrap();
    assert!(engine.evaluate(&div_zero, &props, None).is_err());

    let int_div = parse_cql2_text("17 div 5").unwrap();
    assert_eq!(
        engine.evaluate(&int_div, &props, None).unwrap(),
        Literal::Int(3)
    );

    let pow_expr = parse_cql2_text("2 ^ 3 ^ 2").unwrap();
    assert_eq!(
        engine.evaluate(&pow_expr, &props, None).unwrap(),
        Literal::Float(512.0)
    );

    // Short-circuit prevents division by zero on untaken branch!
    let safe = parse_cql2_text("if_then_else(denom <> 0, 10 / denom, -1)").unwrap();
    assert_eq!(
        engine.evaluate(&safe, &props, None).unwrap(),
        Literal::Int(-1)
    );

    let case_safe = parse_cql2_text("CASE WHEN denom = 0 THEN 0 ELSE 10 / denom END").unwrap();
    assert_eq!(
        engine.evaluate(&case_safe, &props, None).unwrap(),
        Literal::Int(0)
    );
}

#[test]
fn all_11_spatial_predicates_evaluation() {
    let engine = DefaultFilterEngine::new();
    let props = BTreeMap::new();

    let square = Geometry::Polygon(Polygon::new(
        LineString::from(vec![
            coord! { x: 0.0, y: 0.0 },
            coord! { x: 10.0, y: 0.0 },
            coord! { x: 10.0, y: 10.0 },
            coord! { x: 0.0, y: 10.0 },
            coord! { x: 0.0, y: 0.0 },
        ]),
        vec![],
    ));
    let pt_inside = Geometry::Point(Point::new(5.0, 5.0));
    let line_crossing = Geometry::LineString(LineString::from(vec![
        coord! { x: -5.0, y: 5.0 },
        coord! { x: 15.0, y: 5.0 },
    ]));

    // S_CONTAINS, S_INTERSECTS, S_DISJOINT, S_EQUALS, BBOX
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_CONTAINS(geom, POINT(5 5))").unwrap(),
                &props,
                Some(&square)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_WITHIN(geom, POLYGON((0 0, 10 0, 10 10, 0 10, 0 0)))").unwrap(),
                &props,
                Some(&pt_inside)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_DISJOINT(geom, POINT(50 50))").unwrap(),
                &props,
                Some(&square)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_TOUCHES(geom, POINT(0 5))").unwrap(),
                &props,
                Some(&square)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_OVERLAPS(geom, POLYGON((5 5, 15 5, 15 15, 5 15, 5 5)))")
                    .unwrap(),
                &props,
                Some(&square)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_CROSSES(geom, POLYGON((0 0, 10 0, 10 10, 0 10, 0 0)))")
                    .unwrap(),
                &props,
                Some(&line_crossing)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_cql2_text("S_EQUALS(geom, POINT(5 5))").unwrap(),
                &props,
                Some(&pt_inside)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_ecql("BBOX(geom, 4, 4, 6, 6)").unwrap(),
                &props,
                Some(&pt_inside)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    // DWITHIN / BEYOND: distance from (5,5) to (8,9) is exactly 5.0
    assert_eq!(
        engine
            .evaluate(
                &parse_ecql("DWITHIN(geom, POINT(8 9), 5, meters)").unwrap(),
                &props,
                Some(&pt_inside)
            )
            .unwrap(),
        Literal::Bool(true)
    );
    assert_eq!(
        engine
            .evaluate(
                &parse_ecql("BEYOND(geom, POINT(8 9), 4.9, meters)").unwrap(),
                &props,
                Some(&pt_inside)
            )
            .unwrap(),
        Literal::Bool(true)
    );
}

#[test]
fn allen_15_temporal_predicates_algebra() {
    let engine = DefaultFilterEngine::new();
    let props = BTreeMap::new();

    let true_cases = [
        "T_BEFORE(INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'), INTERVAL('2025-03-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_AFTER(INTERVAL('2025-03-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'))",
        "T_MEETS(INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'), INTERVAL('2025-02-01T00:00:00Z', '2025-03-01T00:00:00Z'))",
        "T_METBY(INTERVAL('2025-02-01T00:00:00Z', '2025-03-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'))",
        "T_OVERLAPS(INTERVAL('2025-01-01T00:00:00Z', '2025-03-01T00:00:00Z'), INTERVAL('2025-02-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_OVERLAPPEDBY(INTERVAL('2025-02-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-03-01T00:00:00Z'))",
        "T_BEGINS(INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-03-01T00:00:00Z'))",
        "T_BEGUNBY(INTERVAL('2025-01-01T00:00:00Z', '2025-03-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z'))",
        "T_DURING(INTERVAL('2025-02-01T00:00:00Z', '2025-03-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_CONTAINS(INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-02-01T00:00:00Z', '2025-03-01T00:00:00Z'))",
        "T_ENDS(INTERVAL('2025-02-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_ENDEDBY(INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-02-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_EQUALS(INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'), INTERVAL('2025-01-01T00:00:00Z', '2025-04-01T00:00:00Z'))",
        "T_INTERSECTS(TIMESTAMP('2025-06-15T12:00:00Z'), INTERVAL('2025-01-01', '..'))",
        "T_DISJOINT(TIMESTAMP('2024-06-15T12:00:00Z'), INTERVAL('2025-01-01', '..'))",
    ];
    for cql in true_cases {
        let ast = parse_cql2_text(cql).unwrap();
        assert_eq!(
            engine.evaluate(&ast, &props, None).unwrap(),
            Literal::Bool(true),
            "expected true for {cql}"
        );
    }
}

#[test]
fn array_predicates_and_extensible_function_registry() {
    let props = sample_props();
    let mut env = BTreeMap::new();
    env.insert("min_pop".to_owned(), Literal::Int(10_000_000));
    env.insert("theme".to_owned(), Literal::String("dark".to_owned()));

    let mut reg = FunctionRegistry::with_builtins();
    // Register custom user function
    reg.register(
        "double_val",
        1,
        Some(1),
        true,
        "custom",
        |args, _| match &args[0] {
            Literal::Int(i) => Ok(Literal::Int(i * 2)),
            _ => Ok(Literal::Null),
        },
    );

    let ctx = EvalContext::new(&props, None, &env).with_feature_id("cities.beijing");

    // Array ops
    assert!(evaluate_predicate(
        &parse_cql2_text("A_CONTAINS(tags, ['capital', 'north'])").unwrap(),
        &ctx,
        &reg
    )
    .unwrap());
    assert!(evaluate_predicate(
        &parse_cql2_text("A_CONTAINEDBY(['capital'], tags)").unwrap(),
        &ctx,
        &reg
    )
    .unwrap());
    assert!(evaluate_predicate(
        &parse_cql2_text("A_EQUALS(tags, ['north', 'capital', 'metro'])").unwrap(),
        &ctx,
        &reg
    )
    .unwrap());
    assert!(evaluate_predicate(
        &parse_cql2_text("A_OVERLAPS(tags, ['port', 'capital'])").unwrap(),
        &ctx,
        &reg
    )
    .unwrap());

    // env('key', default), id(), string, math, date, geometry, SLD recode/categorize/interpolate, custom
    assert_eq!(
        evaluate_expr(&parse_cql2_text("env('min_pop', 0)").unwrap(), &ctx, &reg).unwrap(),
        Literal::Int(10_000_000)
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("env('missing', 'fallback')").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::String("fallback".to_owned())
    );
    assert_eq!(
        evaluate_expr(&parse_cql2_text("id()").unwrap(), &ctx, &reg).unwrap(),
        Literal::String("cities.beijing".to_owned())
    );
    assert!(evaluate_predicate(
        &parse_ecql("IN ('cities.beijing', 'cities.shanghai')").unwrap(),
        &ctx,
        &reg
    )
    .unwrap());
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("upper(substring(name, 1, 3))").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::String("BEI".to_owned())
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("year(ts) * 100 + month(ts)").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::Int(202506)
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("area(POLYGON((0 0, 4 0, 4 3, 0 3, 0 0)))").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::Float(12.0)
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("recode(country, 'CN', '#ff0000', 'US', '#0000ff', '#cccccc')")
                .unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::String("#ff0000".to_owned())
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("categorize(elevation, 'low', 10, 'mid', 40, 'high')").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::String("high".to_owned())
    );
    assert_eq!(
        evaluate_expr(
            &parse_cql2_text("interpolate(5, 0, 10, 10, 20)").unwrap(),
            &ctx,
            &reg
        )
        .unwrap(),
        Literal::Float(15.0)
    );
    assert_eq!(
        evaluate_expr(&parse_cql2_text("double_val(21)").unwrap(), &ctx, &reg).unwrap(),
        Literal::Int(42)
    );
}

#[test]
fn constant_folding_and_property_mapper() {
    // Deterministic expressions fold completely; boolean absorption eliminates dead branches
    let expr = parse_cql2_text("NOT (NOT (pop > (100 + 200 * 3))) AND (TRUE OR lower('A') = 'b')")
        .unwrap();
    let folded = simplify(&expr);
    assert_eq!(folded, parse_cql2_text("pop > 700").unwrap());

    // env() and now() MUST NOT be folded!
    let dynamic = parse_cql2_text("pop > env('threshold', 100) AND TRUE").unwrap();
    let folded_dyn = simplify(&dynamic);
    assert_eq!(
        folded_dyn,
        parse_cql2_text("pop > env('threshold', 100)").unwrap()
    );

    // PropertyMapper: renames, hidden attribute blocking, allowlist, default geometry alias
    let mut allowed_cols = BTreeMap::new();
    allowed_cols.insert("display_name".to_owned(), "city_name_raw".to_owned());
    allowed_cols.insert("pop".to_owned(), "population".to_owned());
    let mapper = PropertyMapper::from_column_map(allowed_cols)
        .hide_property("secret_ssn")
        .with_default_geometry("wkb_geom");

    let q = parse_cql2_text("display_name = 'Beijing' AND S_INTERSECTS(the_geom, POINT(116 39))")
        .unwrap();
    let mapped = mapper.map_expr(&q).unwrap();
    let props = mapped.referenced_properties();
    assert!(props.contains("city_name_raw"));
    assert!(props.contains("wkb_geom"));
    assert!(!props.contains("display_name"));

    // Hidden or unknown property is rejected
    let hidden_q = parse_cql2_text("secret_ssn = '123'").unwrap();
    assert!(mapper.map_expr(&hidden_q).is_err());

    let unknown_q = parse_cql2_text("nonexistent_col = 1").unwrap();
    assert!(mapper.map_expr(&unknown_q).is_err());
}
