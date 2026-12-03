# Native command query pagination

A native `query` step accepts optional `limit` and `offset` expressions:

```json
{
  "kind": "record_query",
  "steps": [{
    "op": "query", "as": "page", "entity": "Record", "collection": "records",
    "where": {"organisation_id": "$input.organisation_id"},
    "order_by": [{"field": "name", "direction": "asc"}],
    "limit": "$input.limit", "offset": "$input.offset"
  }],
  "return": {
    "items": "$steps.page.items", "limit": "$steps.page.limit",
    "offset": "$steps.page.offset", "total": "$steps.page.total"
  }
}
```

`items` contains record data objects. `records` remains available when native
record envelopes (id, entity, collection, data, version) are needed. Both
collections describe the requested page. `total` and the compatible `count`
contain the count before paging. The runtime makes one provider query using the
step's exact entity, collection, namespace, filter and ordering, then slices that
result. A separate count predicate cannot diverge from the items predicate.

Absent or null pagination values default to offset zero and a limit equal to the
filtered result count. Zero limit and offsets beyond the result set produce an
empty page while retaining the correct total. Negative, fractional and string
values fail with `invalid_command_pagination`. Provider errors propagate. Current
pagination materializes the full filtered result before slicing; it does not
push limit/offset into the provider interface.

Existing query steps without pagination keep their full record result and count.
UUID generation also now emits canonical 8-4-4-4-12 identifiers with version and
variant bits encoded in the corresponding bytes.

Regression checks:

```sh
cargo test --offline -p greentic-sorx-core
cargo test --offline --manifest-path ../greentic-sorla/tests/runtime-return-mappings/Cargo.toml
```
