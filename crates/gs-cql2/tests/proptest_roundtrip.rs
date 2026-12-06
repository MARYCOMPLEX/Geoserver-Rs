//! Property-based round-trip, simplification equivalence, and SQL injection fuzz tests (`EXP-21`).

use chrono::{NaiveDate, TimeZone, Utc};
use geo_types::{Geometry, Point};
use gs_cql2::{
    compile_sql, evaluate_expr, parse_cql2_json, parse_cql2_text, parse_fes_xml, simplify,
    to_cql2_json_string, to_cql2_text, to_fes20_xml, ArrayOp, BinaryOp, EvalContext, Expr,
    FilterDialect, FunctionRegistry, Literal, ParserLimits, SpatialOp, SqlDialect, TemporalOp,
};
use gs_kernel::BBox2D;
use proptest::prelude::*;
use std::collections::BTreeMap;

fn prop_name_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("pop".to_owned()),
        Just("name".to_owned()),
        Just("score".to_owned()),
        Just("active".to_owned()),
        Just("tags".to_owned()),
        Just("ts".to_owned()),
        Just("geom".to_owned()),
        // Reserved keywords and tricky identifiers requiring quoting in CQL2-Text
        Just("select".to_owned()),
        Just("AND".to_owned()),
        Just("between".to_owned()),
        Just("my col".to_owned()),
        Just("topp:states".to_owned()),
    ]
}

fn safe_string_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9 _'\"%\\\\-]{0,20}",
        Just("O'Brien".to_owned()),
        Just("'; DROP TABLE layers; --".to_owned()),
        Just("A & B < C > \"D\"".to_owned()),
        Just("北京市".to_owned()),
    ]
}

fn scalar_literal_strategy() -> impl Strategy<Value = Literal> {
    prop_oneof![
        Just(Literal::Null),
        any::<bool>().prop_map(Literal::Bool),
        (-100_000i64..=100_000i64).prop_map(Literal::Int),
        (-1000i32..=1000i32).prop_map(|n| Literal::Float(f64::from(n) / 4.0)),
        safe_string_strategy().prop_map(Literal::String),
    ]
}

fn numeric_expr_strategy() -> impl Strategy<Value = Expr> {
    let leaf = prop_oneof![
        (-50i64..=50i64).prop_map(|i| Expr::Literal(Literal::Int(i))),
        (-100i32..=100i32).prop_map(|n| Expr::Literal(Literal::Float(f64::from(n) / 2.0))),
        Just(Expr::property("pop")),
        Just(Expr::property("score")),
    ];
    leaf.prop_recursive(2, 10, 2, |inner| {
        prop_oneof![
            (inner.clone(), inner.clone()).prop_map(|(a, b)| Expr::binary(BinaryOp::Add, a, b)),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| Expr::binary(BinaryOp::Sub, a, b)),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| Expr::binary(BinaryOp::Mul, a, b)),
            (inner.clone(), 1i64..=20i64).prop_map(|(a, d)| {
                Expr::binary(BinaryOp::IntDiv, a, Expr::Literal(Literal::Int(d)))
            }),
            (inner.clone(), 1i64..=20i64).prop_map(|(a, d)| {
                Expr::binary(BinaryOp::Mod, a, Expr::Literal(Literal::Int(d)))
            }),
        ]
    })
}

fn comparison_op_strategy() -> impl Strategy<Value = BinaryOp> {
    prop_oneof![
        Just(BinaryOp::Eq),
        Just(BinaryOp::Neq),
        Just(BinaryOp::Lt),
        Just(BinaryOp::Lte),
        Just(BinaryOp::Gt),
        Just(BinaryOp::Gte),
    ]
}

fn spatial_op_strategy() -> impl Strategy<Value = SpatialOp> {
    prop_oneof![
        Just(SpatialOp::Intersects),
        Just(SpatialOp::Contains),
        Just(SpatialOp::Within),
        Just(SpatialOp::Disjoint),
        Just(SpatialOp::Touches),
        Just(SpatialOp::Overlaps),
        Just(SpatialOp::Crosses),
        Just(SpatialOp::Equals),
    ]
}

fn temporal_op_strategy() -> impl Strategy<Value = TemporalOp> {
    prop_oneof![
        Just(TemporalOp::TBefore),
        Just(TemporalOp::TAfter),
        Just(TemporalOp::TDuring),
        Just(TemporalOp::TIntersects),
        Just(TemporalOp::TDisjoint),
        Just(TemporalOp::TEquals),
    ]
}

fn array_op_strategy() -> impl Strategy<Value = ArrayOp> {
    prop_oneof![
        Just(ArrayOp::AEquals),
        Just(ArrayOp::AContains),
        Just(ArrayOp::AContainedBy),
        Just(ArrayOp::AOverlaps),
    ]
}

fn predicate_expr_strategy() -> impl Strategy<Value = Expr> {
    let atomic = prop_oneof![
        // Numeric comparison
        (
            comparison_op_strategy(),
            numeric_expr_strategy(),
            numeric_expr_strategy()
        )
            .prop_map(|(op, l, r)| Expr::binary(op, l, r)),
        // String comparison with arbitrary property name & string literal
        (
            comparison_op_strategy(),
            prop_name_strategy(),
            safe_string_strategy()
        )
            .prop_map(|(op, p, s)| Expr::binary(
                op,
                Expr::property(p),
                Expr::Literal(Literal::String(s))
            )),
        // LIKE / ILIKE with optional escape
        (
            prop_name_strategy(),
            safe_string_strategy(),
            any::<bool>(),
            prop::option::of(Just('\\'))
        )
            .prop_map(|(p, pat, ci, esc)| Expr::Like {
                expr: Box::new(Expr::property(p)),
                pattern: pat,
                case_insensitive: ci,
                escape: esc,
            }),
        // BETWEEN
        (
            prop_name_strategy(),
            -100i64..=100i64,
            101i64..=300i64,
            any::<bool>()
        )
            .prop_map(|(p, lo, hi, neg)| Expr::Between {
                expr: Box::new(Expr::property(p)),
                low: Box::new(Expr::Literal(Literal::Int(lo))),
                high: Box::new(Expr::Literal(Literal::Int(hi))),
                negated: neg,
            }),
        // IN list
        (
            prop_name_strategy(),
            prop::collection::vec(scalar_literal_strategy(), 1..=4),
            any::<bool>()
        )
            .prop_map(|(p, lits, neg)| Expr::InList {
                expr: Box::new(Expr::property(p)),
                items: lits.into_iter().map(Expr::Literal).collect(),
                negated: neg,
            }),
        // IS [NOT] NULL
        (prop_name_strategy(), any::<bool>()).prop_map(|(p, neg)| Expr::IsNull {
            expr: Box::new(Expr::property(p)),
            negated: neg,
        }),
        // Spatial WKT Point or BBox
        (spatial_op_strategy(), -100i32..=100i32, -50i32..=50i32).prop_map(|(op, x, y)| {
            Expr::Spatial {
                op,
                left: Box::new(Expr::property("geom")),
                right: Box::new(Expr::Literal(Literal::Geometry(Geometry::Point(
                    Point::new(f64::from(x), f64::from(y)),
                )))),
                distance: None,
                units: None,
            }
        }),
        (-100i32..=0i32, -50i32..=0i32, 1i32..=100i32, 1i32..=50i32).prop_map(
            |(x1, y1, x2, y2)| {
                Expr::Spatial {
                    op: SpatialOp::Intersects,
                    left: Box::new(Expr::property("geom")),
                    right: Box::new(Expr::Literal(Literal::BBox(
                        BBox2D::new(f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2))
                            .unwrap(),
                    ))),
                    distance: None,
                    units: None,
                }
            }
        ),
        // Temporal Date / Timestamp / Interval
        (temporal_op_strategy(), 2020i32..=2026i32, 1u32..=12u32).prop_map(|(op, y, m)| {
            let d = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            Expr::Temporal {
                op,
                left: Box::new(Expr::property("ts")),
                right: Box::new(Expr::Literal(Literal::Date(d))),
            }
        }),
        (temporal_op_strategy(), 2020i32..=2024i32).prop_map(|(op, y)| {
            let s = Utc.with_ymd_and_hms(y, 1, 1, 0, 0, 0).unwrap();
            let e = Utc.with_ymd_and_hms(y + 1, 1, 1, 0, 0, 0).unwrap();
            Expr::Temporal {
                op,
                left: Box::new(Expr::property("ts")),
                right: Box::new(Expr::Literal(Literal::Interval {
                    start: Some(s),
                    end: Some(e),
                })),
            }
        }),
        // Array predicates
        (
            array_op_strategy(),
            prop::collection::vec("[a-z]{1,6}", 1..=3)
        )
            .prop_map(|(op, items)| {
                Expr::Array {
                    op,
                    left: Box::new(Expr::property("tags")),
                    right: Box::new(Expr::Literal(Literal::Array(
                        items.into_iter().map(Literal::String).collect(),
                    ))),
                }
            }),
    ];

    atomic.prop_recursive(3, 24, 2, |inner| {
        prop_oneof![
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.and(b)),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.or(b)),
            inner.prop_map(Expr::negate),
        ]
    })
}

/// Strategy for numeric/boolean predicates whose types cleanly evaluate on fixed sample feature.
fn evaluable_predicate_strategy() -> impl Strategy<Value = Expr> {
    let atomic = prop_oneof![
        (
            comparison_op_strategy(),
            numeric_expr_strategy(),
            numeric_expr_strategy()
        )
            .prop_map(|(op, l, r)| Expr::binary(op, l, r)),
        (Just("name".to_owned()), "[a-zA-Z%_]{1,8}", any::<bool>()).prop_map(|(p, pat, ci)| {
            Expr::Like {
                expr: Box::new(Expr::property(p)),
                pattern: pat,
                case_insensitive: ci,
                escape: Some('\\'),
            }
        }),
        (-100i64..=100i64, 100i64..=300i64, any::<bool>()).prop_map(|(lo, hi, neg)| {
            Expr::Between {
                expr: Box::new(Expr::property("pop")),
                low: Box::new(Expr::Literal(Literal::Int(lo))),
                high: Box::new(Expr::Literal(Literal::Int(hi))),
                negated: neg,
            }
        }),
        any::<bool>().prop_map(|neg| Expr::IsNull {
            expr: Box::new(Expr::property("opt")),
            negated: neg,
        }),
        any::<bool>().prop_map(|b| Expr::Literal(Literal::Bool(b))),
    ];
    atomic.prop_recursive(3, 20, 2, |inner| {
        prop_oneof![
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.and(b)),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.or(b)),
            inner.prop_map(Expr::negate),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    #[test]
    fn cql2_text_exact_ast_roundtrip(expr in predicate_expr_strategy()) {
        let text = to_cql2_text(&expr).expect("serialize to CQL2-Text");
        let reparsed = parse_cql2_text(&text)
            .unwrap_or_else(|e| panic!("failed to reparse '{text}': {e}"));
        prop_assert_eq!(reparsed, expr);
    }

    #[test]
    fn cql2_json_roundtrip_preserves_ast_structure(expr in predicate_expr_strategy()) {
        let json_str = to_cql2_json_string(&expr).expect("serialize to CQL2-JSON");
        let reparsed = parse_cql2_json(&json_str, &ParserLimits::default())
            .unwrap_or_else(|e| panic!("failed to reparse JSON '{json_str}': {e}"));
        // Re-serializing the reparsed AST must be a fixed point
        let json_str_2 = to_cql2_json_string(&reparsed).expect("second serialize");
        let reparsed_2 = parse_cql2_json(&json_str_2, &ParserLimits::default()).expect("second parse");
        prop_assert_eq!(reparsed, reparsed_2);
    }

    #[test]
    fn simplify_preserves_evaluation_semantics(
        expr in evaluable_predicate_strategy(),
        pop in -200i64..=400i64,
        score in -50i32..=50i32,
        name in "[a-zA-Z]{0,10}",
        opt_null in any::<bool>(),
    ) {
        let mut props = BTreeMap::new();
        props.insert("pop".to_owned(), Literal::Int(pop));
        props.insert("score".to_owned(), Literal::Float(f64::from(score)));
        props.insert("name".to_owned(), Literal::String(name));
        props.insert("opt".to_owned(), if opt_null { Literal::Null } else { Literal::Int(1) });
        let env = BTreeMap::new();
        let ctx = EvalContext::new(&props, None, &env);
        let reg = FunctionRegistry::with_builtins();

        let original_val = evaluate_expr(&expr, &ctx, &reg).expect("eval original");
        let simplified = simplify(&expr);
        let simplified_val = evaluate_expr(&simplified, &ctx, &reg).expect("eval simplified");
        prop_assert_eq!(original_val, simplified_val);
    }

    #[test]
    fn fes20_xml_roundtrip_preserves_evaluation_semantics(
        pop in -200i64..=400i64,
        threshold in -200i64..=400i64,
        name in "[a-zA-Z]{1,8}",
        target in "[a-zA-Z]{1,8}",
    ) {
        let expr = Expr::binary(
            BinaryOp::And,
            Expr::binary(BinaryOp::Gte, Expr::property("pop"), Expr::Literal(Literal::Int(threshold))),
            Expr::Like {
                expr: Box::new(Expr::property("name")),
                pattern: format!("{}%", &target[..1]),
                case_insensitive: true,
                escape: Some('\\'),
            },
        );
        let xml = to_fes20_xml(&expr).expect("to FES 2.0 XML");
        let reparsed = parse_fes_xml(FilterDialect::Fes20Xml, &xml).expect("parse FES 2.0 XML");

        let mut props = BTreeMap::new();
        props.insert("pop".to_owned(), Literal::Int(pop));
        props.insert("name".to_owned(), Literal::String(name));
        let env = BTreeMap::new();
        let ctx = EvalContext::new(&props, None, &env);
        let reg = FunctionRegistry::with_builtins();

        let v1 = evaluate_expr(&expr, &ctx, &reg).unwrap();
        let v2 = evaluate_expr(&reparsed, &ctx, &reg).unwrap();
        prop_assert_eq!(v1, v2);
    }

    #[test]
    fn sql_compiler_never_interpolates_arbitrary_strings(
        payload in "[^\\x00]{1,40}",
    ) {
        let mut cols = BTreeMap::new();
        cols.insert("name".to_owned(), "city_name".to_owned());
        let expr = Expr::binary(
            BinaryOp::Eq,
            Expr::property("name"),
            Expr::Literal(Literal::String(payload.clone())),
        );

        let pg = compile_sql(SqlDialect::PostGis, &expr, &cols).unwrap();
        prop_assert_eq!(pg.sql, "(\"city_name\" = $1)");
        prop_assert_eq!(pg.params, vec![Literal::String(payload.clone())]);

        let sq = compile_sql(SqlDialect::SqliteGeoPackage, &expr, &cols).unwrap();
        prop_assert_eq!(sq.sql, "(\"city_name\" = ?1)");
        prop_assert_eq!(sq.params, vec![Literal::String(payload)]);
    }
}
