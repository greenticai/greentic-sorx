use super::*;
fn spec(extra: Value) -> GraphTraversalSpec {
    let mut value =
        json!({"edges":[],"start":"a","from_field":"source","to_field":"target","id_field":"id"});
    for (key, value_extra) in extra.as_object().unwrap() {
        value[key] = value_extra.clone();
    }
    serde_json::from_value(value).unwrap()
}
fn edges() -> Value {
    json!([
    {"id":"ab","source":"a","target":"b","capacity":10},
    {"id":"bc","source":"b","target":"c","capacity":20},
    {"id":"ca","source":"c","target":"a","capacity":30},
    {"id":"ac","source":"a","target":"c","capacity":5},
    {"id":"cd","source":"c","target":"d","capacity":7}])
}
#[test]
fn reachable_nodes_terminate_on_cycles() {
    let output = traverse(&edges(), &json!("a"), None, &spec(json!({}))).unwrap();
    assert_eq!(output["node_count"], 4);
    assert_eq!(output["edge_count"], 5);
    assert_eq!(output["path_count"], 3);
    assert_eq!(output["truncated"], false);
}
#[test]
fn directed_paths_are_simple_and_keep_native_edge_ids() {
    let output = traverse(&edges(), &json!("a"), Some(&json!("d")), &spec(json!({}))).unwrap();
    assert_eq!(output["path_count"], 2);
    assert_eq!(output["paths"][0]["nodes"], json!(["a", "c", "d"]));
    assert_eq!(output["paths"][0]["edge_ids"], json!(["ac", "cd"]));
    assert_eq!(output["paths"][1]["nodes"], json!(["a", "b", "c", "d"]));
    assert_eq!(output["truncated"], false);
}
#[test]
fn incoming_and_bidirectional_traversal_work() {
    let edges = json!([{"id":"ab","source":"a","target":"b"}]);
    let incoming = traverse(
        &edges,
        &json!("b"),
        Some(&json!("a")),
        &spec(json!({"direction":"incoming"})),
    )
    .unwrap();
    assert_eq!(incoming["path_count"], 1);
    let both = traverse(
        &edges,
        &json!("b"),
        Some(&json!("a")),
        &spec(json!({"direction":"both"})),
    )
    .unwrap();
    assert_eq!(both["path_count"], 1);
    assert_eq!(
        traverse(&edges, &json!("b"), Some(&json!("a")), &spec(json!({}))).unwrap()["path_count"],
        0
    );
}
#[test]
fn limits_are_explicit_and_report_truncation() {
    let output = traverse(&edges(), &json!("a"), None, &spec(json!({"max_nodes":2}))).unwrap();
    assert_eq!(output["node_count"], 2);
    assert_eq!(output["truncated"], true);
    let output = traverse(
        &edges(),
        &json!("a"),
        Some(&json!("d")),
        &spec(json!({"max_paths":1})),
    )
    .unwrap();
    assert_eq!(output["path_count"], 1);
    assert_eq!(output["truncated"], true);
    assert!(traverse(&edges(), &json!("a"), None, &spec(json!({"max_edges":1}))).is_err());
    assert!(traverse(&edges(), &json!("a"), None, &spec(json!({"max_depth":0}))).is_err());
}
#[test]
fn depth_limits_and_unreachable_targets_are_distinguished() {
    let output = traverse(
        &edges(),
        &json!("a"),
        Some(&json!("d")),
        &spec(json!({"max_depth":1})),
    )
    .unwrap();
    assert_eq!(output["paths"], json!([]));
    assert_eq!(output["truncated"], true);
    let output = traverse(&json!([]), &json!("a"), Some(&json!("d")), &spec(json!({}))).unwrap();
    assert_eq!(output["node_count"], 1);
    assert_eq!(output["truncated"], false);
}
#[test]
fn weights_are_used_and_invalid_edges_are_not_silently_discarded() {
    let output = traverse(
        &edges(),
        &json!("a"),
        Some(&json!("d")),
        &spec(json!({"weight_field":"capacity"})),
    )
    .unwrap();
    assert_eq!(output["paths"][0]["cost"], 12.0);
    for bad in [
        json!([{"id":"x","source":"a"}]),
        json!([{"id":"x","source":"a","target":null}]),
        json!([{"id":"x","source":"a","target":"b","capacity":-1}]),
    ] {
        assert!(
            traverse(
                &bad,
                &json!("a"),
                None,
                &spec(json!({"weight_field":"capacity"}))
            )
            .is_err()
        );
    }
}
#[test]
fn identity_traversal_is_a_real_zero_hop_path() {
    let output = traverse(&json!([]), &json!("a"), Some(&json!("a")), &spec(json!({}))).unwrap();
    assert_eq!(output["path_count"], 1);
    assert_eq!(output["paths"][0]["hops"], 0);
    assert_eq!(output["paths"][0]["edge_ids"], json!([]));
}

#[test]
fn self_loop_edges_are_retained_once_in_every_traversal_direction() {
    let edges = json!([{"id":"loop","source":"a","target":"a"}]);
    for direction in ["outgoing", "incoming", "both"] {
        let output = traverse(
            &edges,
            &json!("a"),
            None,
            &spec(json!({"direction":direction})),
        )
        .unwrap();
        assert_eq!(output["node_count"], 1);
        assert_eq!(output["edge_count"], 1);
        assert_eq!(output["path_count"], 0);
        assert_eq!(output["truncated"], false);
    }
}
