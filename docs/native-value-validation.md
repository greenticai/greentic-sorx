# Native value validation

Commands can evaluate typed values internally with `validate_value`:

```json
{
  "kind": "record_query",
  "steps": [
    {
      "op": "validate_value",
      "as": "checked",
      "schema": {"type": "number", "minimum": 0, "maximum": 100, "multipleOf": 0.5},
      "value": "$input.value"
    }
  ],
  "return": {"valid": "$steps.checked.valid", "errors": "$steps.checked.errors"}
}
```

This step evaluates JSON Schema with format validation enabled. Values retain
their JSON types: the string `"2"` does not satisfy `type: number`. Supported
constraints include enum membership, bounds, increments (`multipleOf`), string
patterns, object requirements and multi-value arrays (`items`, `minItems`,
`maxItems`, `uniqueItems`). Use JSON Schema types such as `number` and `boolean`.

`schema` can also reference a schema read by a preceding authorized, tenant-scoped
lookup, for example `$steps.definition.data.constraints_json`. A resolved schema
may be an object, boolean schema, or JSON-encoded string. Individual schema keyword
values can reference prior results, allowing explicit mappings from definition
fields to JSON Schema keywords. Business field names and allowed-set bindings
must be explicit; this step does not infer them or fetch an allowed set itself.
Keep the definition lookup required so missing definitions cannot become success.

The result contains `valid`, an `errors` array with `path`, `schema_path` and
`message`, and `truncated`. At most 64 errors are returned. A malformed or
unavailable schema fails the command with `invalid_validation_schema`, distinct
from a supplied value failing its constraints. External schema retrieval is
disabled; local references within the supplied schema are supported.

This is a pure evaluation step and grants no record access. It can run in
read-only query plans. It does not implement pricing, transactions or arbitrary
code. Deploy a runtime containing this operation before publishing authoring
extensions that generate it; older runtimes reject the unknown operation.
