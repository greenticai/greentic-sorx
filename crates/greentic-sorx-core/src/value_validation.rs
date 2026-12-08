//! Deterministic validation of values, including schemas resolved from records.
use crate::error::{SorxError, SorxResult};
use serde_json::{Value, json};

struct LocalSchemasOnly;

impl jsonschema::Retrieve for LocalSchemasOnly {
    fn retrieve(
        &self,
        _: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("external schema retrieval is disabled".into())
    }
}

pub(crate) fn evaluate(schema: &Value, value: &Value) -> SorxResult<Value> {
    // Record fields can store structured constraints as a JSON string.
    let decoded;
    let schema = if let Some(text) = schema.as_str() {
        decoded = serde_json::from_str::<Value>(text)
            .map_err(|_| SorxError::new("invalid_validation_schema", "schema is not valid JSON"))?;
        &decoded
    } else {
        schema
    };
    let validator = jsonschema::options()
        .with_retriever(LocalSchemasOnly)
        .should_validate_formats(true)
        .build(schema)
        .map_err(|_| {
            SorxError::new(
                "invalid_validation_schema",
                "invalid or unavailable JSON Schema",
            )
        })?;
    let mut failures = validator.iter_errors(value);
    let errors = failures
        .by_ref()
        .take(64)
        .map(|error| {
            json!({
                "path": error.instance_path.to_string(),
                "schema_path": error.schema_path.to_string(),
                "message": error.to_string(),
            })
        })
        .collect::<Vec<_>>();
    let truncated = failures.next().is_some();
    Ok(json!({"valid": errors.is_empty(), "errors": errors, "truncated": truncated}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_typed_constraints_without_coercion() {
        let schema = json!({"type":"number","minimum":2,"maximum":10,"multipleOf":0.5});
        assert_eq!(evaluate(&schema, &json!(2.5)).unwrap()["valid"], true);
        for value in [json!(1), json!(11), json!(2.3), json!("2.5"), Value::Null] {
            let result = evaluate(&schema, &value).unwrap();
            assert_eq!(result["valid"], false);
            assert!(!result["errors"].as_array().unwrap().is_empty());
        }
    }

    #[test]
    fn validates_patterns_allowed_sets_and_multiple_values() {
        let schema = json!({"type":"array","minItems":1,"maxItems":2,"uniqueItems":true,
            "items":{"type":"string","pattern":"^[A-Z]{2}$","enum":["GB","NL"]}});
        assert_eq!(
            evaluate(&schema, &json!(["GB", "NL"])).unwrap()["valid"],
            true
        );
        for value in [
            json!([]),
            json!(["GB", "GB"]),
            json!(["xx"]),
            json!([1]),
            json!(["US"]),
        ] {
            assert_eq!(evaluate(&schema, &value).unwrap()["valid"], false);
        }
    }

    #[test]
    fn invalid_schemas_fail_instead_of_reporting_valid_values() {
        for schema in [
            json!({"type":"bogus"}),
            json!({"pattern":"["}),
            json!("not json"),
            json!({"$ref":"https://invalid.example/schema"}),
        ] {
            assert_eq!(
                evaluate(&schema, &json!(1)).unwrap_err().code,
                "invalid_validation_schema"
            );
        }
        assert_eq!(
            evaluate(&json!("{\"type\":\"integer\"}"), &json!(3)).unwrap()["valid"],
            true
        );
    }

    #[test]
    fn validates_objects_formats_and_bounds_error_size() {
        let schema = json!({"type":"object","required":["id"],"additionalProperties":false,
            "properties":{"id":{"type":"string","format":"uuid"}}});
        for value in [
            json!({}),
            json!({"id":"invalid"}),
            json!({"id":"invalid","extra":1}),
        ] {
            assert_eq!(evaluate(&schema, &value).unwrap()["valid"], false);
        }
        let result = evaluate(
            &json!({"type":"array","items":{"type":"boolean"}}),
            &json!(vec![0; 100]),
        )
        .unwrap();
        assert_eq!(result["errors"].as_array().unwrap().len(), 64);
        assert_eq!(result["truncated"], true);
    }
}
