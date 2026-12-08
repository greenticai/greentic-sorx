use super::*;
fn run(expression: Value) -> SorxResult<Value> {
    evaluate(&expression, None, 0, &mut |s| match s {
        "$input.rows" => Ok(
            json!([{"capacity":10,"state":"up"},{"capacity":25,"state":"down"},{"capacity":5,"state":"up"}]),
        ),
        "$input.now" => Ok(json!("2026-12-08T12:05:00Z")),
        "$input.observed" => Ok(json!("2026-12-08T12:00:00Z")),
        "$item.id" => Ok(json!("outer-iteration")),
        _ => Err(error("Unknown reference")),
    })
}
#[test]
fn filters_and_sums_real_input_values() {
    let expression = json!({"$calc":"sum","args":[{"$calc":"pluck","args":[{"$calc":"filter","args":["$input.rows",{"$calc":"eq","args":["$item.state","up"]}]},"capacity"]}]});
    assert_eq!(run(expression).unwrap(), 15);
}
#[test]
fn collection_aggregates_and_empty_sets_are_defined() {
    for (op, expected) in [
        ("sum", json!(0)),
        ("avg", Value::Null),
        ("min", Value::Null),
        ("max", Value::Null),
        ("count", json!(0)),
    ] {
        assert_eq!(run(json!({"$calc":op,"args":[[]]})).unwrap(), expected);
    }
    assert_eq!(run(json!({"$calc":"avg","args":[[2,4,9]]})).unwrap(), 5);
}
#[test]
fn integer_precision_is_preserved_and_overflow_is_rejected() {
    assert_eq!(
        run(json!({"$calc":"add","args":[9007199254740993u64,1]})).unwrap(),
        json!(9007199254740994u64)
    );
    assert!(run(json!({"$calc":"add","args":[u64::MAX,1]})).is_err());
    assert!(run(json!({"$calc":"multiply","args":[u64::MAX,u64::MAX]})).is_err());
    assert!(run(json!({"$calc":"divide","args":[1,0]})).is_err());
}
#[test]
fn conditionals_are_lazy_and_do_not_coerce_strings_to_booleans() {
    assert_eq!(
        run(json!({"$calc":"if","args":[false,{"$calc":"divide","args":[1,0]},7]})).unwrap(),
        7
    );
    assert!(run(json!({"$calc":"if","args":["false",1,2]})).is_err());
}
#[test]
fn map_supports_nested_parent_scopes_for_joins() {
    let expression = json!({"$calc":"map","args":[[{"id":"a"},{"id":"b"}],{"$calc":"filter","args":[[{"owner":"a"},{"owner":"b"}],{"$calc":"eq","args":["$item.owner","$parent.id"]}]}]});
    assert_eq!(
        run(expression).unwrap(),
        json!([[{"owner":"a"}],[{"owner":"b"}]])
    );
    assert_eq!(
        run(json!({"id":"$item.id"})).unwrap(),
        json!({"id":"outer-iteration"})
    );
}
#[test]
fn literal_escaping_and_missing_get_fields_are_explicit() {
    assert_eq!(
        run(json!({"$literal":{"value":"$input.not_a_reference"}})).unwrap(),
        json!({"value":"$input.not_a_reference"})
    );
    assert_eq!(
        run(json!({"$calc":"get","args":[{},"absent",5]})).unwrap(),
        5
    );
    assert!(run(json!("$input.missing")).is_err());
}
#[test]
fn freshness_calculations_use_real_timestamps() {
    assert_eq!(
        run(json!({"$calc":"date_diff_seconds","args":["$input.now","$input.observed"]})).unwrap(),
        300
    );
    assert!(run(json!({"$calc":"date_diff_seconds","args":["yesterday","today"]})).is_err());
}
#[test]
fn differences_sorting_and_distinct_are_deterministic() {
    assert_eq!(
        run(json!({"$calc":"difference","args":[["a","b","a"],["b"]]})).unwrap(),
        json!(["a", "a"])
    );
    assert_eq!(
        run(json!({"$calc":"distinct","args":[["a","b","a"]]})).unwrap(),
        json!(["a", "b"])
    );
    assert_eq!(
        run(json!({"$calc":"sort","args":[[{"cost":5},{"cost":1}],"cost","asc"]})).unwrap(),
        json!([{"cost":1},{"cost":5}])
    );
}
#[test]
fn unsafe_or_excessive_expressions_fail_with_controlled_errors() {
    assert!(run(json!({"$calc":"eval","args":["code"]})).is_err());
    assert!(run(json!({"$calc":"sum","args":[[1,"two"]]})).is_err());
    let mut deep = json!(1);
    for _ in 0..70 {
        deep = json!({"nested":deep});
    }
    assert!(run(deep).is_err());
    assert!(run(json!({"$calc":"map","args":[vec![0;100_001],"$item"]})).is_err());
}

#[test]
fn serialization_joining_numeric_equality_and_lazy_defaults_work() {
    assert_eq!(
        run(json!({"$calc":"join","args":[["a","b"]," -> "]})).unwrap(),
        "a -> b"
    );
    assert_eq!(
        run(json!({"$calc":"to_json","args":[[1,2]]})).unwrap(),
        "[1,2]"
    );
    assert_eq!(run(json!({"$calc":"eq","args":[1,1.0]})).unwrap(), true);
    assert_eq!(
        run(json!({"$calc":"get","args":[{"n":7},"n",{"$calc":"divide","args":[1,0]}]})).unwrap(),
        7
    );
}
#[test]
fn native_foreach_scope_is_available_as_parent_to_nested_calculations() {
    let item = json!({"id":"outer"});
    let expression = json!({"index":"$index","matches":{"$calc":"filter","args":[[{"parent":"outer"},{"parent":"other"}],{"$calc":"eq","args":["$item.parent","$parent.id"]}]}});
    let output = evaluate(&expression, Some(&item), 7, &mut |_| {
        Err(error("Unexpected external reference"))
    })
    .unwrap();
    assert_eq!(output, json!({"index":7,"matches":[{"parent":"outer"}]}));
}

#[test]
fn sorting_rejects_incomparable_keys_before_calling_the_sorter() {
    assert!(run(json!({"$calc":"sort","args":[[1,"two",3],""]})).is_err());
    assert!(run(json!({"$calc":"sort","args":[[{},{}],""]})).is_err());
    assert_eq!(
        run(json!({"$calc":"sort","args":[[3,null,1],""]})).unwrap(),
        json!([1, 3, null])
    );
}
