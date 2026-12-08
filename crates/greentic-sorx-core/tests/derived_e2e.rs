use greentic_sorx_core::{
    EndpointRouter, EndpointStatus, MemoryStoreProvider, ProviderRegistry, SorxRuntime,
    default_start_schema, invocation, normalize_start_answers, runtime_config_from_answers,
    runtime_pack,
};
use serde_json::{Value, json};
use std::sync::Arc;
fn runtime() -> SorxRuntime {
    let gateway = json!({"schema":"greentic.sorla.agent-gateway.v1","endpoints":[
        {"endpoint_id":"edge.create","operation":"create","entity":"edge","collection":"edges","provider_binding":"store","risk":"low","method":"POST","path":"/edges"},
        {"endpoint_id":"route.find","operation":"command","entity":"edge","collection":"edges","provider_binding":"store","risk":"low","method":"POST","path":"/routes",
        "output_schema":{"type":"object","required":["path_count","paths","truncated","total_capacity"],"properties":{"path_count":{"type":"integer"},"paths":{"type":"array"},"truncated":{"type":"boolean"},"total_capacity":{"type":"integer"}}},
        "command":{"kind":"record_query","steps":[
            {"op":"query","as":"links","entity":"edge","collection":"edges","where":{}},
            {"op":"traverse_graph","as":"walk","edges":"$steps.links.items","start":"$input.start","target":"$input.end","from_field":"source","to_field":"destination","id_field":"id"},
            {"op":"calculate","as":"summary","value":{"total_capacity":{"$calc":"sum","args":[{"$calc":"pluck","args":["$steps.walk.edges","capacity"]}]}}}],
            "return":{"path_count":"$steps.walk.path_count","paths":"$steps.walk.paths","truncated":"$steps.walk.truncated","total_capacity":"$steps.summary.value.total_capacity"}}}]});
    runtime_for(gateway)
}
fn runtime_for(gateway: Value) -> SorxRuntime {
    let answers = json!({"tenant":{"tenant_id":"tenant-a"},"server":{"public_base_url":"http://127.0.0.1:8787"},"providers":{"store":{"kind":"memory","config_ref":"providers.memory.local"}},"policy":{"approvals":{}},"audit":{},"deployment":{"tenant_id":"tenant-a","sor_name":"derived-e2e","environment":"local"},"exposure":{},"ghcr":{}});
    let normalized = normalize_start_answers(&default_start_schema(), &answers, true).unwrap();
    let config = runtime_config_from_answers("derived-e2e", &normalized.answers).unwrap();
    let router = EndpointRouter::from_agent_gateway(&gateway).unwrap();
    let mut providers = ProviderRegistry::new();
    providers.register_canonical_store("store", Arc::new(MemoryStoreProvider::new()));
    SorxRuntime::new(
        runtime_pack("derived-e2e", "0.1.0"),
        config,
        router,
        providers,
    )
}
#[test]
fn authorized_queries_feed_graph_traversal_and_typed_calculations() {
    let runtime = runtime();
    for (id, source, destination, capacity) in [
        ("ab", "a", "b", 10),
        ("bc", "b", "c", 20),
        ("ac", "a", "c", 5),
    ] {
        let created = runtime
            .invoke(invocation(
                "tenant-a",
                "edge.create",
                "edge.create",
                json!({"id":id,"source":source,"destination":destination,"capacity":capacity}),
            ))
            .unwrap();
        assert_eq!(created.status, EndpointStatus::Created);
    }
    let result = runtime
        .invoke(invocation(
            "tenant-a",
            "route.find",
            "route.find",
            json!({"start":"a","end":"c"}),
        ))
        .unwrap();
    assert_eq!(result.status, EndpointStatus::Ok);
    let result = &result.output["result"];
    assert_eq!(result["path_count"], 2);
    assert_eq!(result["total_capacity"], 35);
    assert_eq!(result["truncated"], false);
    assert_eq!(result["paths"][0]["nodes"], json!(["a", "c"]));
    let other = runtime
        .invoke(invocation(
            "tenant-b",
            "route.find",
            "route.find",
            json!({"start":"a","end":"c"}),
        ))
        .unwrap();
    assert_eq!(other.output["result"]["path_count"], 0);
    assert_eq!(other.output["result"]["total_capacity"], 0);
}
#[test]
fn invalid_graph_config_is_refused_when_the_gateway_is_loaded() {
    let gateway = json!({"schema":"greentic.sorla.agent-gateway.v1","endpoints":[{"endpoint_id":"bad","operation":"command","entity":"edge","collection":"edges","provider_binding":"store","command":{"steps":[{"op":"traverse_graph","as":"walk","edges":[],"start":"a","from_field":"source","to_field":"destination","max_depth":0}]}}]});
    assert!(EndpointRouter::from_agent_gateway(&gateway).is_err());
}

#[test]
fn compiler_generated_gateway_runs_routes_and_bottleneck_capacity_calculations() {
    // Generated from greentic-sorla/examples/derived-graph/sorla.yaml by its pack regression.
    let gateway: Value =
        serde_json::from_str(include_str!("fixtures/derived-generated-gateway.json")).unwrap();
    let runtime = runtime_for(gateway);
    for (id, source, destination, capacity) in [
        ("ab", "a", "b", 10),
        ("bc", "b", "c", 20),
        ("ac", "a", "c", 5),
    ] {
        let output = runtime
            .invoke(invocation(
                "tenant-a",
                "create_edge",
                "create_edge",
                json!({"id":id,"source":source,"destination":destination,"capacity":capacity}),
            ))
            .unwrap();
        assert_eq!(output.status, EndpointStatus::Ok);
    }
    let output = runtime
        .invoke(invocation(
            "tenant-a",
            "find_routes",
            "find_routes",
            json!({"start":"a","end":"c"}),
        ))
        .unwrap();
    assert_eq!(output.output["result"]["path_count"], 2);
    assert_eq!(output.output["result"]["best_capacity"], 10);
    assert_eq!(output.output["result"]["truncated"], false);
    let identity = runtime
        .invoke(invocation(
            "tenant-a",
            "find_routes",
            "find_routes",
            json!({"start":"a","end":"a"}),
        ))
        .unwrap();
    assert_eq!(identity.output["result"]["path_count"], 1);
    assert_eq!(identity.output["result"]["best_capacity"], 0);
    let absent = runtime
        .invoke(invocation(
            "tenant-a",
            "find_routes",
            "find_routes",
            json!({"start":"missing","end":"other"}),
        ))
        .unwrap();
    assert_eq!(absent.output["result"]["best_capacity"], 0);
}

#[test]
fn calculated_boolean_guards_control_writes_and_explicit_presence_is_preserved() {
    let command = json!({"kind":"record_mutation","steps":[
        {"op":"calculate","as":"decision","value":"$input.write"},
        {"op":"create","as":"created","when":"$steps.decision.value","entity":"edge","collection":"edges",
            "input":{"id":"$input.id","source":"a","destination":"b","capacity":10}},
        {"op":"query","as":"stored","entity":"edge","collection":"edges","where":{}}],
        "return":{"count":"$steps.stored.count"}});
    let mut presence = command.clone();
    presence["steps"][1]["when"] = json!({"present":"$steps.decision.value"});
    let mut input_presence = command.clone();
    input_presence["steps"][1]["when"] = json!("$input.write");
    let runtime = runtime_for(
        json!({"schema":"greentic.sorla.agent-gateway.v1","endpoints":[
        {"endpoint_id":"conditional.write","operation":"command","entity":"edge","collection":"edges","provider_binding":"store","risk":"low","method":"POST","path":"/conditional","command":command},
        {"endpoint_id":"presence.write","operation":"command","entity":"edge","collection":"edges","provider_binding":"store","risk":"low","method":"POST","path":"/presence","command":presence},
        {"endpoint_id":"input-presence.write","operation":"command","entity":"edge","collection":"edges","provider_binding":"store","risk":"low","method":"POST","path":"/input-presence","command":input_presence}]}),
    );
    for (endpoint, write, id, expected) in [
        ("conditional.write", false, "skipped", 0),
        ("conditional.write", true, "created", 1),
        ("conditional.write", false, "still-skipped", 1),
        ("presence.write", false, "explicit-presence", 2),
        ("input-presence.write", false, "legacy-input-presence", 3),
    ] {
        let result = runtime
            .invoke(invocation(
                "tenant-a",
                endpoint,
                endpoint,
                json!({"write":write,"id":id}),
            ))
            .unwrap();
        assert_eq!(
            result.output["result"]["count"], expected,
            "{endpoint}, write={write}"
        );
    }
}
