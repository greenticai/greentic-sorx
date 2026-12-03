use std::collections::BTreeMap;
use std::sync::Arc;

use greentic_sorx_core::{
    AuthorizationRequirement, AuthorizationRoles, EndpointInvocation, EndpointRouter,
    EndpointStatus, LocalAutoApproveBroker, LocalDenyBroker, MemoryAuditSink, MemoryStoreProvider,
    PolicyConfig, PolicyEngine, PolicyMode, ProviderRegistry, RecordAccessPolicy, RiskLevel,
    SorxRuntime, default_start_schema, invocation, normalize_start_answers,
    runtime_config_from_answers, runtime_pack,
};
use serde_json::{Value, json};

fn gateway() -> Value {
    json!({
        "schema": "greentic.sorla.agent-gateway.v1",
        "endpoints": [
            endpoint("tenant.create.low", "create", "low"),
            endpoint("tenant.create.medium", "create", "medium"),
            endpoint("tenant.create.high", "create", "high"),
            endpoint("tenant.create.critical", "create", "critical")
        ]
    })
}

fn endpoint(id: &str, operation: &str, risk: &str) -> Value {
    json!({
        "endpoint_id": id,
        "operation_id": id,
        "operation": operation,
        "method": "POST",
        "path": format!("/v1/{id}"),
        "entity": "Tenant",
        "collection": "tenants",
        "provider_binding": "store",
        "risk": risk,
        "input_schema": {
            "type": "object",
            "required": ["id", "name", "active"],
            "properties": {
                "id": { "type": "string" },
                "name": { "type": "string" },
                "active": { "type": "boolean" }
            }
        }
    })
}

fn answers() -> Value {
    json!({
        "tenant": { "tenant_id": "tenant-a" },
        "server": { "public_base_url": "http://127.0.0.1:8787" },
        "providers": { "store": { "kind": "memory", "config_ref": "providers.memory.local" } },
        "policy": { "approvals": {} },
        "audit": {},
        "deployment": { "tenant_id": "tenant-a", "sor_name": "landlord", "environment": "local" },
        "exposure": {},
        "ghcr": {}
    })
}

fn runtime() -> SorxRuntime {
    runtime_with_policy(PolicyEngine::default())
}

fn runtime_with_policy(policy: PolicyEngine) -> SorxRuntime {
    runtime_with_gateway_and_pack(gateway(), runtime_pack("landlord", "0.1.0"), policy)
}

fn runtime_with_gateway_and_pack(
    gateway: Value,
    pack: greentic_sorx_core::RuntimePack,
    policy: PolicyEngine,
) -> SorxRuntime {
    let normalized = normalize_start_answers(&default_start_schema(), &answers(), true).unwrap();
    let config = runtime_config_from_answers("landlord", &normalized.answers).unwrap();
    let router = EndpointRouter::from_agent_gateway(&gateway).unwrap();
    let mut providers = ProviderRegistry::new();
    providers.register_canonical_store("store", Arc::new(MemoryStoreProvider::new()));
    SorxRuntime::new(pack, config, router, providers).with_policy(policy)
}

fn input(id: &str) -> Value {
    json!({ "id": id, "name": "Acme", "active": true })
}

fn with_roles(mut invocation: EndpointInvocation, roles: &[&str]) -> EndpointInvocation {
    invocation.caller.roles = roles.iter().map(|role| role.to_string()).collect();
    invocation
}

fn role_auth(any_of: &[&str], all_of: &[&str]) -> AuthorizationRequirement {
    AuthorizationRequirement {
        roles: AuthorizationRoles {
            any_of: any_of.iter().map(|role| role.to_string()).collect(),
            all_of: all_of.iter().map(|role| role.to_string()).collect(),
        },
        policies: Vec::new(),
        conditions: None,
    }
}

#[test]
fn low_and_medium_risk_execute_by_default() {
    let runtime = runtime();
    let low = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            input("tenant-low"),
        ))
        .unwrap();
    assert_eq!(low.status, EndpointStatus::Created);

    let medium = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.medium",
            "tenant.create.medium",
            input("tenant-medium"),
        ))
        .unwrap();
    assert_eq!(medium.status, EndpointStatus::Created);
}

#[test]
fn endpoint_authorization_requires_matching_any_role() {
    let mut gateway = gateway();
    gateway["endpoints"][0]["authorization"] = json!({
        "roles": { "any_of": ["leasing-agent"] }
    });
    let runtime = runtime_with_gateway_and_pack(
        gateway,
        runtime_pack("landlord", "0.1.0"),
        PolicyEngine::default(),
    );

    let denied = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            input("tenant-auth-denied"),
        ))
        .unwrap();
    assert_eq!(denied.status, EndpointStatus::Denied);
    assert_eq!(denied.output["authorization"], "denied");

    let allowed = runtime
        .invoke(with_roles(
            invocation(
                "tenant-a",
                "tenant.create.low",
                "tenant.create.low",
                input("tenant-auth-allowed"),
            ),
            &["leasing-agent"],
        ))
        .unwrap();
    assert_eq!(allowed.status, EndpointStatus::Created);
}

#[test]
fn endpoint_authorization_requires_all_roles_before_approval() {
    let mut gateway = gateway();
    gateway["endpoints"][2]["authorization"] = json!({
        "roles": { "all_of": ["leasing-agent", "approver"] }
    });
    let runtime = runtime_with_gateway_and_pack(
        gateway,
        runtime_pack("landlord", "0.1.0"),
        PolicyEngine::default(),
    );

    let denied = runtime
        .invoke(with_roles(
            invocation(
                "tenant-a",
                "tenant.create.high",
                "tenant.create.high",
                input("tenant-high-auth-denied"),
            ),
            &["leasing-agent"],
        ))
        .unwrap();
    assert_eq!(denied.status, EndpointStatus::Denied);
    assert_eq!(denied.output["authorization"], "denied");

    let pending = runtime
        .invoke(with_roles(
            invocation(
                "tenant-a",
                "tenant.create.high",
                "tenant.create.high",
                input("tenant-high-auth-pending"),
            ),
            &["leasing-agent", "approver"],
        ))
        .unwrap();
    assert_eq!(pending.status, EndpointStatus::ApprovalRequired);
}

#[test]
fn record_create_access_requires_matching_role_without_magic_admin() {
    let mut pack = runtime_pack("landlord", "0.1.0");
    pack.record_access.insert(
        "Tenant".to_string(),
        RecordAccessPolicy {
            create: Some(role_auth(&["leasing-agent"], &[])),
            ..RecordAccessPolicy::default()
        },
    );
    let runtime = runtime_with_gateway_and_pack(gateway(), pack, PolicyEngine::default());

    let denied = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            input("tenant-record-auth-denied"),
        ))
        .unwrap();
    assert_eq!(denied.status, EndpointStatus::Denied);
    assert_eq!(denied.output["authorization"], "denied");

    let allowed = runtime
        .invoke(with_roles(
            invocation(
                "tenant-a",
                "tenant.create.low",
                "tenant.create.low",
                input("tenant-record-auth-allowed"),
            ),
            &["leasing-agent"],
        ))
        .unwrap();
    assert_eq!(allowed.status, EndpointStatus::Created);
}

#[test]
fn high_risk_requires_approval_by_default_without_provider_call() {
    let runtime = runtime();
    let pending = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.high",
            "tenant.create.high",
            input("tenant-high"),
        ))
        .unwrap();
    assert_eq!(pending.status, EndpointStatus::ApprovalRequired);
    assert_eq!(pending.output["status"], "approval_required");

    let missing = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            input("tenant-high"),
        ))
        .unwrap();
    assert_eq!(missing.output["id"], "tenant-high");
}

#[test]
fn critical_risk_is_denied_by_default_without_provider_call() {
    let runtime = runtime();
    let denied = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.critical",
            "tenant.create.critical",
            input("tenant-critical"),
        ))
        .unwrap();
    assert_eq!(denied.status, EndpointStatus::Denied);
    assert_eq!(denied.output["status"], "denied");

    let created = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            input("tenant-critical"),
        ))
        .unwrap();
    assert_eq!(created.status, EndpointStatus::Created);
}

#[test]
fn auto_approval_broker_allows_high_risk_when_configured() {
    let policy = PolicyEngine::new(PolicyConfig {
        approvals: BTreeMap::from([
            (RiskLevel::Low, PolicyMode::Auto),
            (RiskLevel::Medium, PolicyMode::Auto),
            (RiskLevel::High, PolicyMode::RequireApproval),
            (RiskLevel::Critical, PolicyMode::Deny),
        ]),
    });
    let runtime =
        runtime_with_policy(policy).with_approval_broker(Arc::new(LocalAutoApproveBroker));
    let result = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.high",
            "tenant.create.high",
            input("tenant-approved"),
        ))
        .unwrap();
    assert_eq!(result.status, EndpointStatus::Created);
}

#[test]
fn deny_broker_denies_high_risk_when_approval_is_required() {
    let runtime = runtime().with_approval_broker(Arc::new(LocalDenyBroker));
    let result = runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.high",
            "tenant.create.high",
            input("tenant-denied"),
        ))
        .unwrap();
    assert_eq!(result.status, EndpointStatus::Denied);
    assert_eq!(result.output["status"], "denied");
}

#[test]
fn audit_events_are_emitted_in_expected_order() {
    let audit = MemoryAuditSink::new();
    let runtime = runtime().with_audit_sink(Arc::new(audit.clone()));
    let mut invocation = invocation(
        "tenant-a",
        "tenant.create.low",
        "tenant.create.low",
        input("tenant-audit"),
    );
    invocation.idempotency_key = Some("audit-key".to_string());
    runtime.invoke(invocation).unwrap();

    let events = audit.events().unwrap();
    let names = events
        .iter()
        .map(|event| event.event.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "sorx.endpoint.invoked",
            "sorx.policy.decided",
            "sorx.provider.operation.started",
            "sorx.provider.operation.completed",
            "sorx.endpoint.completed"
        ]
    );
    assert!(events.iter().all(|event| event.idempotency_key_present));
}

#[test]
fn audit_events_do_not_include_request_body_by_default() {
    let audit = MemoryAuditSink::new();
    let runtime = runtime().with_audit_sink(Arc::new(audit.clone()));
    runtime
        .invoke(invocation(
            "tenant-a",
            "tenant.create.low",
            "tenant.create.low",
            json!({
                "id": "tenant-audit-body",
                "name": "Acme",
                "active": true,
                "password": "never-log-this"
            }),
        ))
        .unwrap();

    let encoded = serde_json::to_string(&audit.events().unwrap()).unwrap();
    assert!(!encoded.contains("never-log-this"));
    assert!(!encoded.contains("password"));
}

#[test]
fn idempotency_key_is_scoped_to_operation() {
    let runtime = runtime();
    let mut first = invocation(
        "tenant-a",
        "tenant.create.low",
        "tenant.create.low",
        input("tenant-one"),
    );
    first.idempotency_key = Some("same-key".to_string());
    let mut second = first.clone();
    second.input = input("tenant-two");
    let first = runtime.invoke(first).unwrap();
    let second = runtime.invoke(second).unwrap();
    assert_eq!(first.output["id"], "tenant-one");
    assert_eq!(second.output["id"], "tenant-one");
}

#[test]
fn strict_router_fails_missing_risk_metadata_on_mutation() {
    let gateway = json!({
        "schema": "greentic.sorla.agent-gateway.v1",
        "endpoints": [{
            "endpoint_id": "tenant.create",
            "operation_id": "tenant.create",
            "operation": "create",
            "method": "POST",
            "path": "/v1/tenants",
            "entity": "Tenant",
            "collection": "tenants",
            "provider_binding": "store"
        }]
    });
    let err = EndpointRouter::from_agent_gateway_strict(&gateway).unwrap_err();
    assert_eq!(err.code, "risk_missing");
}

#[test]
fn command_wrappers_enforce_record_permissions_before_execution() {
    for (step, access) in [
        ("create", "create"),
        ("query", "read"),
        ("find_one", "read"),
        ("update_where", "update"),
        ("delete_where", "delete"),
    ] {
        let mut pack = runtime_pack("landlord", "0.1.0");
        pack.record_access.insert(
            "Tenant".to_string(),
            RecordAccessPolicy {
                read: Some(role_auth(&["reader"], &[])),
                create: Some(role_auth(&["writer"], &[])),
                update: Some(role_auth(&["writer"], &[])),
                delete: Some(role_auth(&["writer"], &[])),
            },
        );
        let mut gateway = gateway();
        let endpoint = &mut gateway["endpoints"][0];
        endpoint["operation"] = json!("command");
        endpoint["command"] = json!({"kind":"record_mutation","steps":[{"op":step,"entity":"Tenant","collection":"tenants","as":"result","input":"$input","where":{"id":"$input.id"},"set":{"name":"$input.name"}}],"return":{"ok":true}});
        let runtime = runtime_with_gateway_and_pack(gateway, pack, PolicyEngine::default());
        let denied = runtime
            .invoke(invocation(
                "tenant-a",
                "tenant.create.low",
                "tenant.create.low",
                input("protected"),
            ))
            .unwrap();
        assert_eq!(
            denied.status,
            EndpointStatus::Denied,
            "{step} must enforce {access} permissions"
        );
    }
}

#[test]
fn typed_contract_version_is_checked_when_loading_the_gateway() {
    for version in [0, 2] {
        let mut gateway = gateway();
        gateway["endpoints"][0]["operation"] = json!("command");
        gateway["endpoints"][0]["command"] =
            json!({"steps":[{"op":"require_operation_contract","version":version}]});
        assert!(EndpointRouter::from_agent_gateway(&gateway).is_err());
    }
}

#[test]
fn single_record_contracts_reject_ambiguous_matches_before_mutating() {
    let mut gateway = gateway();
    let template = gateway["endpoints"][0].clone();
    for (id, command) in [
        (
            "unique-read",
            json!({"kind":"record_query","steps":[{"op":"find_one","as":"record","entity":"Tenant","collection":"tenants","where":{"name":input("seed")["name"]},"required":true,"unique":true}],"return":{"record":"$steps.record"}}),
        ),
        (
            "unique-update",
            json!({"kind":"record_mutation","steps":[{"op":"update_where","as":"updated","entity":"Tenant","collection":"tenants","where":{"name":input("seed")["name"]},"set":{"active":false},"required":true}],"return":{"records":"$steps.updated.records"}}),
        ),
        (
            "inspect",
            json!({"kind":"record_query","steps":[{"op":"query","as":"all","entity":"Tenant","collection":"tenants"}],"return":{"records":"$steps.all.records"}}),
        ),
    ] {
        let mut endpoint = template.clone();
        endpoint["endpoint_id"] = json!(id);
        endpoint["operation_id"] = json!(id);
        endpoint["path"] = json!(format!("/{id}"));
        endpoint["operation"] = json!("command");
        endpoint["command"] = command;
        gateway["endpoints"].as_array_mut().unwrap().push(endpoint);
    }
    let runtime = runtime_with_gateway_and_pack(
        gateway,
        runtime_pack("landlord", "0.1.0"),
        PolicyEngine::default(),
    );
    for id in ["one", "two"] {
        runtime
            .invoke(invocation(
                "tenant-a",
                "tenant.create.low",
                "tenant.create.low",
                input(id),
            ))
            .unwrap();
    }
    for id in ["unique-read", "unique-update"] {
        let error = runtime
            .invoke(invocation("tenant-a", id, id, input("ignored")))
            .unwrap_err();
        assert_eq!(error.code, "command_record_not_unique");
    }
    let records = runtime
        .invoke(invocation(
            "tenant-a",
            "inspect",
            "inspect",
            input("ignored"),
        ))
        .unwrap();
    let records = records.output["result"]["records"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert!(
        records
            .iter()
            .all(|record| record["data"]["active"] == true && record["version"] == 1)
    );
}

#[test]
fn literal_and_default_expressions_are_versioned_and_keep_legacy_data_intact() {
    for versioned in [false, true] {
        let mut gateway = gateway();
        let endpoint = &mut gateway["endpoints"][0];
        endpoint["operation"] = json!("command");
        endpoint["command"] = json!({"steps":if versioned{json!([{"op":"require_operation_contract","version":1}])}else{json!([])},"return":{"payload":{"literal":"literal text"},"empty":{"default":["", "fallback"]},"disabled":{"default":[false,true]}}});
        let runtime = runtime_with_gateway_and_pack(
            gateway,
            runtime_pack("landlord", "0.1.0"),
            PolicyEngine::default(),
        );
        let output = runtime
            .invoke(invocation(
                "tenant-a",
                "tenant.create.low",
                "tenant.create.low",
                input("literal"),
            ))
            .unwrap()
            .output["result"]
            .clone();
        if versioned {
            assert_eq!(output["payload"], "literal text");
            assert_eq!(output["empty"], "");
            assert_eq!(output["disabled"], false);
        } else {
            assert_eq!(output["payload"], json!({"literal":"literal text"}));
            assert_eq!(output["empty"], json!({"default":["","fallback"]}));
        }
    }
}
