//! Checked scalar operations for native calculations.
use crate::{SorxError, SorxResult};
use serde_json::{Value, json};
pub(super) fn error(message: &str) -> SorxError {
    SorxError::new("calculation_invalid", message)
}
pub(super) fn array(value: &Value) -> SorxResult<&Vec<Value>> {
    value.as_array().ok_or_else(|| error("Expected an array"))
}
pub(super) fn boolean(value: &Value) -> SorxResult<bool> {
    value.as_bool().ok_or_else(|| error("Expected a boolean"))
}
pub(super) fn integer(value: &Value) -> Option<i128> {
    value
        .as_i64()
        .map(i128::from)
        .or_else(|| value.as_u64().map(i128::from))
}
pub(super) fn number(value: &Value) -> SorxResult<f64> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| error("Expected a finite number"))
}
pub(super) fn numeric(value: f64) -> SorxResult<Value> {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| error("Non-finite calculation result"))
}
pub(super) fn integral(value: i128) -> SorxResult<Value> {
    if let Ok(n) = i64::try_from(value) {
        Ok(json!(n))
    } else if let Ok(n) = u64::try_from(value) {
        Ok(json!(n))
    } else {
        Err(error("Integer calculation overflow"))
    }
}
pub(super) fn stable_key(value: &Value) -> String {
    let mut value = value.clone();
    value.sort_all_objects();
    value.to_string()
}
pub(super) fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }
    path.split('.').try_fold(value, |value, part| {
        if let Some(values) = value.as_array() {
            values.get(part.parse::<usize>().ok()?)
        } else {
            value.get(part)
        }
    })
}
pub(super) fn arithmetic(op: &str, left: &Value, right: &Value) -> SorxResult<Value> {
    if let (Some(a), Some(b)) = (integer(left), integer(right)) {
        let value = match op {
            "add" => a.checked_add(b),
            "subtract" => a.checked_sub(b),
            "multiply" => a.checked_mul(b),
            "divide" if b == 0 => return Err(error("Division by zero")),
            "divide" if a % b == 0 => a.checked_div(b),
            "divide" => return numeric(a as f64 / b as f64),
            _ => return Err(error("Unsupported arithmetic operation")),
        }
        .ok_or_else(|| error("Integer calculation overflow"))?;
        return integral(value);
    }
    let a = number(left)?;
    let b = number(right)?;
    numeric(match op {
        "add" => a + b,
        "subtract" => a - b,
        "multiply" => a * b,
        "divide" if b != 0.0 => a / b,
        "divide" => return Err(error("Division by zero")),
        _ => return Err(error("Unsupported arithmetic operation")),
    })
}
pub(super) fn compare(left: &Value, right: &Value) -> SorxResult<std::cmp::Ordering> {
    if let (Some(a), Some(b)) = (integer(left), integer(right)) {
        return Ok(a.cmp(&b));
    }
    match (left, right) {
        (Value::Number(_), Value::Number(_)) => number(left)?
            .partial_cmp(&number(right)?)
            .ok_or_else(|| error("Invalid numeric comparison")),
        (Value::String(a), Value::String(b)) => Ok(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Ok(a.cmp(b)),
        (Value::Null, Value::Null) => Ok(std::cmp::Ordering::Equal),
        (Value::Null, _) => Ok(std::cmp::Ordering::Greater),
        (_, Value::Null) => Ok(std::cmp::Ordering::Less),
        _ => Err(error("Comparison requires compatible scalar types")),
    }
}
