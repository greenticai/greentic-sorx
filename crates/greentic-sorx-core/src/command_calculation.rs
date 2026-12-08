//! Bounded, deterministic JSON calculations. No scripts, I/O, or implicit coercion.
use crate::SorxResult;
use serde_json::{Value, json};

const MAX_WORK: usize = 100_000;
const MAX_DEPTH: usize = 64;
const MAX_ITEMS: usize = 100_000;

pub(crate) fn evaluate(
    expression: &Value,
    item: Option<&Value>,
    index: usize,
    resolve: &mut impl FnMut(&str) -> SorxResult<Value>,
) -> SorxResult<Value> {
    let mut evaluator = Evaluator {
        resolve,
        work: 0,
        bytes: 0,
        parents: Vec::new(),
    };
    let result = evaluator.eval(expression, item, index, 0)?;
    if serde_json::to_vec(&result)
        .map_err(|_| error("Calculation output cannot be encoded"))?
        .len()
        > 4 * 1024 * 1024
    {
        return Err(error("Calculation output exceeds 4 MiB"));
    }
    Ok(result)
}

#[path = "command_calculation_values.rs"]
mod values;
use values::*;

struct Evaluator<'a, F> {
    resolve: &'a mut F,
    work: usize,
    bytes: usize,
    parents: Vec<Value>,
}
impl<F: FnMut(&str) -> SorxResult<Value>> Evaluator<'_, F> {
    fn charge(&mut self, count: usize) -> SorxResult<()> {
        self.work = self
            .work
            .checked_add(count)
            .ok_or_else(|| error("Calculation work limit exceeded"))?;
        if self.work > MAX_WORK {
            return Err(error("Calculation work limit exceeded"));
        }
        Ok(())
    }
    fn eval(
        &mut self,
        value: &Value,
        item: Option<&Value>,
        index: usize,
        depth: usize,
    ) -> SorxResult<Value> {
        self.charge(1)?;
        if depth > MAX_DEPTH {
            return Err(error("Calculation nesting limit exceeded"));
        }
        let result = match value {
            Value::String(text) if text == "$item" && item.is_some() => item
                .cloned()
                .ok_or_else(|| error("$item requires map/filter scope")),
            Value::String(text) if text == "$parent" => self
                .parents
                .last()
                .cloned()
                .ok_or_else(|| error("$parent requires a nested map/filter")),
            Value::String(text) if text.starts_with("$parent.") => self
                .parents
                .last()
                .and_then(|v| lookup(v, &text[8..]))
                .cloned()
                .ok_or_else(|| error("Calculation parent path does not exist")),
            Value::String(text) if text == "$index" && item.is_some() => Ok(json!(index)),
            Value::String(text) if text.starts_with("$item.") && item.is_some() => item
                .and_then(|item| lookup(item, &text[6..]))
                .cloned()
                .ok_or_else(|| error("Calculation item path does not exist")),
            Value::String(text) if text.starts_with('$') => (self.resolve)(text),
            Value::Array(values) => {
                if values.len() > MAX_ITEMS {
                    return Err(error("Calculation collection limit exceeded"));
                }
                values
                    .iter()
                    .map(|v| self.eval(v, item, index, depth + 1))
                    .collect::<SorxResult<Vec<_>>>()
                    .map(Value::Array)
            }
            Value::Object(object) if object.len() == 1 && object.contains_key("$literal") => {
                Ok(object["$literal"].clone())
            }
            Value::Object(object) if object.contains_key("$calc") => {
                if object.keys().any(|key| key != "$calc" && key != "args") {
                    return Err(error("Calculation expressions accept only $calc and args"));
                }
                let op = object["$calc"]
                    .as_str()
                    .ok_or_else(|| error("$calc must name a supported function"))?;
                let args = object
                    .get("args")
                    .and_then(Value::as_array)
                    .ok_or_else(|| error("Calculation args must be an array"))?;
                self.function(op, args, item, index, depth + 1)
            }
            Value::Object(object) => object
                .iter()
                .map(|(k, v)| Ok((k.clone(), self.eval(v, item, index, depth + 1)?)))
                .collect::<SorxResult<serde_json::Map<_, _>>>()
                .map(Value::Object),
            other => Ok(other.clone()),
        }?;
        self.bytes = self.bytes.saturating_add(
            serde_json::to_vec(&result)
                .map_err(|_| error("Calculation value cannot be encoded"))?
                .len(),
        );
        if self.bytes > 32 * 1024 * 1024 {
            return Err(error("Calculation allocation budget exceeded"));
        }
        Ok(result)
    }
    fn function(
        &mut self,
        op: &str,
        args: &[Value],
        item: Option<&Value>,
        index: usize,
        depth: usize,
    ) -> SorxResult<Value> {
        let arity = match op {
            "if" => 3..=3,
            "map" | "filter" | "pluck" | "add" | "subtract" | "multiply" | "divide" | "eq"
            | "ne" | "gt" | "gte" | "lt" | "lte" | "contains" | "difference"
            | "date_diff_seconds" => 2..=2,
            "join" => 2..=2,
            "get" | "sort" => 2..=3,
            "coalesce" | "and" | "or" | "concat" => 1..=MAX_ITEMS,
            "to_json" | "count" | "sum" | "avg" | "min" | "max" | "distinct" | "flatten"
            | "not" | "any" | "all" | "abs" | "floor" | "ceil" | "round" => 1..=1,
            _ => return Err(error("Unsupported calculation function")),
        };
        if !arity.contains(&args.len()) {
            return Err(error("Invalid number of calculation arguments"));
        }
        if op == "if" {
            let condition = self.eval(&args[0], item, index, depth)?;
            return self.eval(
                &args[if boolean(&condition)? { 1 } else { 2 }],
                item,
                index,
                depth,
            );
        }
        if matches!(op, "coalesce" | "and" | "or") {
            for arg in args {
                let value = self.eval(arg, item, index, depth)?;
                if op == "coalesce" {
                    if !value.is_null() {
                        return Ok(value);
                    }
                } else if boolean(&value)? == (op == "or") {
                    return Ok(json!(op == "or"));
                }
            }
            return Ok(if op == "coalesce" {
                Value::Null
            } else {
                json!(op == "and")
            });
        }
        if matches!(op, "map" | "filter") {
            let values = self.eval(&args[0], item, index, depth)?;
            let values = array(&values)?;
            self.charge(values.len())?;
            let mut result = Vec::new();
            for (i, value) in values.iter().enumerate() {
                if let Some(parent) = item {
                    self.bytes = self.bytes.saturating_add(parent.to_string().len());
                    if self.bytes > 32 * 1024 * 1024 {
                        return Err(error("Calculation allocation budget exceeded"));
                    }
                    self.parents.push(parent.clone());
                }
                let evaluated = self.eval(&args[1], Some(value), i, depth);
                if item.is_some() {
                    self.parents.pop();
                }
                let evaluated = evaluated?;
                if op == "map" {
                    result.push(evaluated);
                } else if boolean(&evaluated)? {
                    result.push(value.clone());
                }
            }
            return Ok(json!(result));
        }
        if op == "get" {
            let object = self.eval(&args[0], item, index, depth)?;
            let path = self.eval(&args[1], item, index, depth)?;
            let path = path
                .as_str()
                .ok_or_else(|| error("get requires a string field path"))?;
            return if let Some(value) = lookup(&object, path) {
                Ok(value.clone())
            } else if let Some(fallback) = args.get(2) {
                self.eval(fallback, item, index, depth)
            } else {
                Ok(Value::Null)
            };
        }
        let values = args
            .iter()
            .map(|v| self.eval(v, item, index, depth))
            .collect::<SorxResult<Vec<_>>>()?;
        let a = &values[0];
        match op {
            "to_json" => Ok(json!(
                serde_json::to_string(a).map_err(|_| error("JSON serialization failed"))?
            )),
            "join" => {
                let items = array(a)?;
                self.charge(items.len())?;
                let separator = values[1]
                    .as_str()
                    .ok_or_else(|| error("join requires a string separator"))?;
                let strings = items
                    .iter()
                    .map(|v| v.as_str().ok_or_else(|| error("join requires strings")))
                    .collect::<SorxResult<Vec<_>>>()?;
                if strings
                    .iter()
                    .map(|s| s.len())
                    .sum::<usize>()
                    .saturating_add(separator.len().saturating_mul(strings.len()))
                    > 4 * 1024 * 1024
                {
                    return Err(error("Joined string exceeds output limit"));
                }
                Ok(json!(strings.join(separator)))
            }
            "add" | "subtract" | "multiply" | "divide" => arithmetic(op, a, &values[1]),
            "eq" | "ne" => {
                let equal = if a.is_number() && values[1].is_number() {
                    compare(a, &values[1])?.is_eq()
                } else {
                    a == &values[1]
                };
                Ok(json!(if op == "eq" { equal } else { !equal }))
            }
            "gt" | "gte" | "lt" | "lte" => {
                let ordering = compare(a, &values[1])?;
                Ok(json!(match op {
                    "gt" => ordering.is_gt(),
                    "gte" => !ordering.is_lt(),
                    "lt" => ordering.is_lt(),
                    _ => !ordering.is_gt(),
                }))
            }
            "not" => Ok(json!(!boolean(a)?)),
            "count" => {
                let values = array(a)?;
                self.charge(values.len())?;
                Ok(json!(values.len()))
            }
            "sum" | "avg" | "min" | "max" => {
                let values = array(a)?;
                self.charge(values.len())?;
                if op == "sum" || op == "avg" {
                    let mut result = json!(0);
                    for value in values {
                        result = arithmetic("add", &result, value)?;
                    }
                    if op == "avg" {
                        if values.is_empty() {
                            Ok(Value::Null)
                        } else {
                            arithmetic("divide", &result, &json!(values.len()))
                        }
                    } else {
                        Ok(result)
                    }
                } else {
                    let mut result = Value::Null;
                    for value in values {
                        number(value)?;
                        if result.is_null()
                            || (op == "min" && compare(value, &result)?.is_lt())
                            || (op == "max" && compare(value, &result)?.is_gt())
                        {
                            result = value.clone();
                        }
                    }
                    Ok(result)
                }
            }
            "abs" | "floor" | "ceil" | "round" => {
                if op == "abs"
                    && let Some(n) = integer(a)
                {
                    return integral(n.abs());
                }
                let n = number(a)?;
                let result = match op {
                    "abs" => n.abs(),
                    "floor" => n.floor(),
                    "ceil" => n.ceil(),
                    _ => n.round(),
                };
                if op == "abs" {
                    numeric(result)
                } else if result >= i64::MIN as f64 && result < u64::MAX as f64 {
                    integral(result as i128)
                } else {
                    Err(error("Rounded result exceeds integer range"))
                }
            }
            "pluck" => {
                let items = array(a)?;
                self.charge(items.len())?;
                let field = values[1]
                    .as_str()
                    .ok_or_else(|| error("pluck requires a string field path"))?;
                Ok(json!(
                    items
                        .iter()
                        .map(|v| lookup(v, field).cloned().unwrap_or(Value::Null))
                        .collect::<Vec<_>>()
                ))
            }
            "distinct" => {
                let values = array(a)?;
                self.charge(values.len())?;
                let mut seen = std::collections::BTreeSet::new();
                Ok(json!(
                    values
                        .iter()
                        .filter(|v| seen.insert(stable_key(v)))
                        .cloned()
                        .collect::<Vec<_>>()
                ))
            }
            "flatten" | "concat" => {
                let arrays = if op == "flatten" {
                    array(a)?.clone()
                } else {
                    values
                };
                let mut result = Vec::new();
                for value in arrays {
                    let next = array(&value)?;
                    self.charge(next.len())?;
                    if result.len() + next.len() > MAX_ITEMS {
                        return Err(error("Calculation collection limit exceeded"));
                    }
                    result.extend(next.iter().cloned());
                }
                Ok(json!(result))
            }
            "contains" => {
                let array = array(a)?;
                self.charge(array.len())?;
                Ok(json!(array.contains(&values[1])))
            }
            "difference" => {
                let left = array(a)?;
                let right = array(&values[1])?;
                self.charge(left.len() + right.len())?;
                let excluded: std::collections::BTreeSet<_> =
                    right.iter().map(stable_key).collect();
                Ok(json!(
                    left.iter()
                        .filter(|v| !excluded.contains(&stable_key(v)))
                        .cloned()
                        .collect::<Vec<_>>()
                ))
            }
            "any" | "all" => {
                let values = array(a)?;
                self.charge(values.len())?;
                let values = values.iter().map(boolean).collect::<SorxResult<Vec<_>>>()?;
                Ok(json!(if op == "any" {
                    values.into_iter().any(|b| b)
                } else {
                    values.into_iter().all(|b| b)
                }))
            }
            "date_diff_seconds" => {
                let parse = |v: &Value| {
                    v.as_str()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .ok_or_else(|| error("Expected an RFC3339 timestamp"))
                };
                Ok(json!((parse(a)? - parse(&values[1])?).num_seconds()))
            }
            "sort" => {
                let mut items = array(a)?.clone();
                self.charge(items.len().saturating_mul(20))?;
                let field = values[1]
                    .as_str()
                    .ok_or_else(|| error("sort requires a field path (empty for scalars)"))?;
                let descending = match values.get(2).and_then(Value::as_str).unwrap_or("asc") {
                    "asc" => false,
                    "desc" => true,
                    _ => return Err(error("sort direction must be asc or desc")),
                };
                if let Some(first) = items
                    .iter()
                    .filter_map(|item| lookup(item, field))
                    .find(|v| !v.is_null())
                {
                    for item in &items {
                        compare(lookup(item, field).unwrap_or(&Value::Null), first)?;
                    }
                }
                items.sort_by(|left, right| {
                    let order = compare(
                        lookup(left, field).unwrap_or(&Value::Null),
                        lookup(right, field).unwrap_or(&Value::Null),
                    )
                    .expect("Sort key types were validated");
                    if descending { order.reverse() } else { order }
                });
                Ok(json!(items))
            }
            _ => Err(error("Unsupported calculation function")),
        }
    }
}

#[cfg(test)]
#[path = "command_calculation_tests.rs"]
mod tests;
