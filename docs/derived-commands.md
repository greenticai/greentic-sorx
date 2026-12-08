# Graph traversal and derived calculations

Native command plans can query typed records, traverse their relationships, and
calculate results without scripts or external services. These steps inherit the
invocation's tenant/provider scope. They do not open a second data-access path.

## Graphs

Query the authorized edge records first, then pass `$steps.edges.items` to:

```yaml
- op: traverse_graph
  as: walk
  edges: '$steps.edges.items'
  start: '$input.start'
  target: '$input.end' # omit for reachability
  from_field: source
  to_field: destination
  id_field: id
  direction: outgoing # incoming or both are also supported
  max_depth: 16
  max_nodes: 4096
  max_edges: 65536
  max_paths: 128
```

Results contain `nodes`, `edges`, `paths`, `node_count`, `edge_count`,
`path_count`, and `truncated`. A path contains `nodes`, `edges`, `edge_ids`,
`hops`, and `cost`. Identity values must be strings or integers. Edge IDs must
be unique when `id_field` is supplied. Invalid/missing endpoints and weights
are errors rather than silently discarded data.

Without a target, breadth-first traversal finds reachable nodes and reports one
shortest-hop discovery path per node, including cycles safely. With a target it
enumerates bounded simple paths, never revisiting a node within a path. The
start-equals-target result is a zero-hop path. `weight_field` optionally names
a finite, nonnegative numeric edge field. Returned target paths sort by cost;
a truncated set is not a guarantee of the global cheapest weighted route.

Hard limits are depth 64, 10,000 reached nodes, 100,000 input edges, 1,000
reported paths, 100,000 edge expansions, 8 MiB queued paths, 16 MiB input and
4 MiB output. Exceeding configured traversal/reporting bounds sets `truncated`;
invalid configuration, oversized input/output, and invalid weights fail clearly.
Graph endpoint contracts must expose the boolean `truncated` result.

## Calculations

```yaml
- op: calculate
  as: summary
  value:
    capacity:
      $calc: sum
      args:
        - { $calc: pluck, args: ['$steps.edges.items', capacity] }
```

Read this result using `$steps.summary.value.capacity`. A `value` may be a
nested JSON object, so one step can produce several independently typed results.
References include `$input.name`, `$steps.alias.path`, and `$now`.
`map` and `filter` bind `$item` and `$index`; nested collection scopes expose
`$parent`. `{$literal: value}` escapes a literal that resembles a reference.
Native foreach scopes are retained by calculations.

Supported functions:

- Arithmetic: `add`, `subtract`, `multiply`, `divide`, `abs`, `floor`, `ceil`, `round`.
- Aggregates: `count`, `sum`, `avg`, `min`, `max`.
- Logic: `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `and`, `or`, `not`, lazy `if`, lazy `coalesce`.
- Collections: `map`, `filter`, `pluck`, `distinct`, `flatten`, `concat`, `contains`, `difference`, `any`, `all`.
- Access/ordering: `get(object, path, optional_default)`, `sort(array, field_path, optional_asc_or_desc)`.
- Time/formatting: `date_diff_seconds(later, earlier)`, `to_json(value)`, `join(string_array, separator)`.

`get`/`pluck` use dot field paths; an empty sort path orders scalar values.
Time differences require RFC3339 timestamps. Empty `sum`/`count` yield zero;
empty `min`/`max`/`avg` yield null. Handle absence explicitly. Integer operations
preserve precision and detect overflow; division by zero and non-finite results
are errors. Strings are never coerced into booleans or numbers. Calculation
nesting, work, allocations and output are bounded.

SoRLa validates aliases, reference paths, functions, arguments, graph fields,
result types, and read-only classifications before accepting generated plans.
Designer completion can add these plans while preserving existing authored
steps, return bindings, endpoint identities, records, and access controls.

See the SoRLa `examples/derived-graph/sorla.yaml` example for a complete package
that calculates the best route bottleneck capacity from real edge values.

A `when` reference under `$steps.alias.value` resolving to a calculated boolean uses its true/false value. Other references retain their existing presence semantics. Use the explicit `{"present":"$steps.alias.value"}` condition when presence, including a present false value, is intended.
