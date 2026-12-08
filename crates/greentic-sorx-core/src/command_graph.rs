//! Bounded traversal of already-authorized edge query results.
use crate::{SorxError, SorxResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphTraversalSpec {
    pub edges: Value,
    pub start: Value,
    #[serde(default)]
    pub target: Option<Value>,
    pub from_field: String,
    pub to_field: String,
    #[serde(default)]
    pub id_field: Option<String>,
    #[serde(default)]
    pub weight_field: Option<String>,
    #[serde(default)]
    pub direction: GraphDirection,
    #[serde(default = "default_depth")]
    pub max_depth: usize,
    #[serde(default = "default_nodes")]
    pub max_nodes: usize,
    #[serde(default = "default_edges")]
    pub max_edges: usize,
    #[serde(default = "default_paths")]
    pub max_paths: usize,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphDirection {
    #[default]
    Outgoing,
    Incoming,
    Both,
}
fn default_depth() -> usize {
    16
}
fn default_nodes() -> usize {
    4096
}
fn default_edges() -> usize {
    65536
}
fn default_paths() -> usize {
    128
}
fn error(message: &str) -> SorxError {
    SorxError::new("graph_traversal_invalid", message)
}
fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| {
        if let Some(a) = v.as_array() {
            a.get(key.parse::<usize>().ok()?)
        } else {
            v.get(key)
        }
    })
}
fn identity(value: &Value) -> SorxResult<String> {
    match value {
        Value::String(s) if !s.is_empty() && s.len() <= 1024 => Ok(value.to_string()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Ok(value.to_string()),
        _ => Err(error(
            "Graph node and edge identities must be nonempty strings (at most 1024 bytes) or integers",
        )),
    }
}
impl GraphTraversalSpec {
    pub fn validate(&self) -> SorxResult<()> {
        if self.from_field.is_empty() || self.to_field.is_empty() {
            return Err(error("Graph endpoint fields must be explicit"));
        }
        if self.max_depth == 0
            || self.max_depth > 64
            || self.max_nodes == 0
            || self.max_nodes > 10_000
            || self.max_edges == 0
            || self.max_edges > 100_000
            || self.max_paths == 0
            || self.max_paths > 1000
        {
            return Err(error(
                "Graph limits must be within depth 1..64, nodes 1..10000, edges 1..100000, paths 1..1000",
            ));
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Path {
    nodes: Vec<String>,
    edges: Vec<usize>,
    cost: f64,
}
impl Path {
    fn size(&self) -> usize {
        self.nodes.iter().map(|s| s.len() + 32).sum::<usize>() + self.edges.len() * 8 + 64
    }
}
struct Graph<'a> {
    edges: &'a [Value],
    nodes: BTreeMap<String, Value>,
    adjacency: BTreeMap<String, Vec<(String, usize, f64)>>,
    ids: Vec<Value>,
    output_bytes: usize,
}
impl<'a> Graph<'a> {
    fn new(edges: &'a [Value], spec: &GraphTraversalSpec) -> SorxResult<Self> {
        let mut graph = Self {
            edges,
            nodes: BTreeMap::new(),
            adjacency: BTreeMap::new(),
            ids: Vec::new(),
            output_bytes: 0,
        };
        let mut ids = BTreeSet::new();
        for (index, edge) in edges.iter().enumerate() {
            let from = lookup(edge, &spec.from_field)
                .ok_or_else(|| error("An edge is missing its source field"))?;
            let to = lookup(edge, &spec.to_field)
                .ok_or_else(|| error("An edge is missing its target field"))?;
            let a = identity(from)?;
            let b = identity(to)?;
            graph.nodes.insert(a.clone(), from.clone());
            graph.nodes.insert(b.clone(), to.clone());
            let weight = if let Some(field) = &spec.weight_field {
                lookup(edge, field)
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or_else(|| error("Graph weights must be present, finite and nonnegative"))?
            } else {
                1.0
            };
            let id = if let Some(field) = &spec.id_field {
                let id = lookup(edge, field)
                    .ok_or_else(|| error("An edge is missing its identity field"))?;
                if !ids.insert(identity(id)?) {
                    return Err(error("Graph edge identities must be unique"));
                }
                id.clone()
            } else {
                json!(index)
            };
            graph.ids.push(id);
            if spec.direction != GraphDirection::Incoming {
                graph
                    .adjacency
                    .entry(a.clone())
                    .or_default()
                    .push((b.clone(), index, weight));
            }
            if spec.direction != GraphDirection::Outgoing
                && (a != b || spec.direction == GraphDirection::Incoming)
            {
                graph
                    .adjacency
                    .entry(b)
                    .or_default()
                    .push((a, index, weight));
            }
        }
        Ok(graph)
    }
    fn path_value(&mut self, path: &Path) -> SorxResult<Value> {
        let estimated = path
            .edges
            .iter()
            .map(|i| self.edges[*i].to_string().len())
            .sum::<usize>()
            + path.nodes.iter().map(String::len).sum::<usize>()
            + 256;
        self.output_bytes = self.output_bytes.saturating_add(estimated);
        if self.output_bytes > 4 * 1024 * 1024 {
            return Err(error("Graph path output exceeds 4 MiB"));
        }
        Ok(
            json!({"nodes":path.nodes.iter().map(|n|&self.nodes[n]).collect::<Vec<_>>(),
            "edges":path.edges.iter().map(|i|&self.edges[*i]).collect::<Vec<_>>(),
            "edge_ids":path.edges.iter().map(|i|&self.ids[*i]).collect::<Vec<_>>(),"hops":path.edges.len(),"cost":path.cost}),
        )
    }
}

pub(crate) fn traverse(
    edges: &Value,
    start: &Value,
    target: Option<&Value>,
    spec: &GraphTraversalSpec,
) -> SorxResult<Value> {
    spec.validate()?;
    let edges = edges
        .as_array()
        .ok_or_else(|| error("Graph edges must resolve to an array"))?;
    if edges.len() > spec.max_edges {
        return Err(error(
            "Graph edge input exceeds max_edges; narrow the authorized query",
        ));
    }
    if serde_json::to_vec(edges)
        .map_err(|_| error("Graph input cannot be encoded"))?
        .len()
        > 16 * 1024 * 1024
    {
        return Err(error("Graph edge input exceeds 16 MiB"));
    }
    let start_key = identity(start)?;
    let target = target.filter(|v| !v.is_null()).map(identity).transpose()?;
    let mut graph = Graph::new(edges, spec)?;
    graph.nodes.insert(start_key.clone(), start.clone());
    let mut queue = VecDeque::from([Path {
        nodes: vec![start_key.clone()],
        edges: Vec::new(),
        cost: 0.0,
    }]);
    let mut queued_bytes = queue[0].size();
    let mut reached = BTreeSet::from([start_key]);
    let mut used_edges = BTreeSet::new();
    let mut paths = Vec::new();
    let mut truncated = false;
    let mut expansions = 0;
    while let Some(path) = queue.pop_front() {
        queued_bytes = queued_bytes.saturating_sub(path.size());
        let last = path.nodes.last().unwrap();
        if target.as_ref() == Some(last) {
            paths.push(graph.path_value(&path)?);
            if paths.len() == spec.max_paths {
                truncated = !queue.is_empty();
                break;
            }
            continue;
        }
        let neighbors = graph.adjacency.get(last).cloned().unwrap_or_default();
        for (next, edge, weight) in neighbors {
            expansions += 1;
            if expansions > 100_000 {
                truncated = true;
                queue.clear();
                break;
            }
            if path.edges.len() == spec.max_depth {
                if !path.nodes.contains(&next) {
                    truncated = true;
                }
                continue;
            }
            if path.nodes.contains(&next) {
                if target.is_none() {
                    used_edges.insert(edge);
                }
                continue;
            }
            if !reached.contains(&next) && reached.len() == spec.max_nodes {
                truncated = true;
                continue;
            }
            if target.is_none() && reached.contains(&next) {
                used_edges.insert(edge);
                continue;
            }
            reached.insert(next.clone());
            used_edges.insert(edge);
            let cost = path.cost + weight;
            if !cost.is_finite() {
                return Err(error("Graph path cost overflow"));
            }
            let mut next_path = path.clone();
            next_path.nodes.push(next);
            next_path.edges.push(edge);
            next_path.cost = cost;
            if target.is_none() {
                if paths.len() < spec.max_paths {
                    paths.push(graph.path_value(&next_path)?);
                } else {
                    truncated = true;
                }
            }
            if queue.len() >= 100_000 || queued_bytes + next_path.size() > 8 * 1024 * 1024 {
                truncated = true;
            } else {
                queued_bytes += next_path.size();
                queue.push_back(next_path);
            }
        }
    }
    if target.is_some() {
        paths.sort_by(|a, b| {
            a["cost"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["cost"].as_f64().unwrap())
        });
    }
    let result = json!({"nodes":reached.iter().map(|n|&graph.nodes[n]).collect::<Vec<_>>(),
        "edges":used_edges.iter().map(|i|&edges[*i]).collect::<Vec<_>>(),
        "node_count":reached.len(),"edge_count":used_edges.len(),"path_count":paths.len(),"paths":paths,"truncated":truncated});
    if serde_json::to_vec(&result)
        .map_err(|_| error("Graph output cannot be encoded"))?
        .len()
        > 4 * 1024 * 1024
    {
        return Err(error("Graph output exceeds 4 MiB"));
    }
    Ok(result)
}

#[cfg(test)]
#[path = "command_graph_tests.rs"]
mod tests;
