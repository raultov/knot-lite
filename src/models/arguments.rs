//! The one check of tool arguments against their tool's published
//! `inputSchema`, shared by the MCP tools and the CLI subcommands that map to
//! them: an argument outside the constraints its property declares is
//! rejected with the reason, never adjusted.
//!
//! It covers what knot-lite's schemas use: `type` (a name or a list of names,
//! `null` among them for optional arguments), `minimum` / `maximum`,
//! `minLength` / `maxLength` (characters, as JSON Schema counts them) and
//! `required`. Arguments the schema does not declare are left alone (it sets
//! no `additionalProperties`).

use serde_json::{Map, Value};

/// An argument that does not fit its tool's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentError {
    /// The argument's name in the schema.
    pub name: String,
    /// What is wrong, e.g. `must be at most 100 (got 1000)`.
    pub problem: String,
}

impl std::fmt::Display for ArgumentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "'{}' {}", self.name, self.problem)
    }
}

impl std::error::Error for ArgumentError {}

/// Check `args` against the object schema `schema`: every required argument
/// is present and every argument the schema declares fits its property. An
/// integer given as an integral float (`5.0`, which JSON Schema counts as an
/// integer) is rewritten as an integer.
pub fn check_arguments(
    schema: &Map<String, Value>,
    args: &mut Map<String, Value>,
) -> Result<(), ArgumentError> {
    let required = schema.get("required").and_then(Value::as_array);
    if let Some(missing) = required
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|name| !args.contains_key(*name))
    {
        return Err(ArgumentError {
            name: missing.to_owned(),
            problem: "is required".to_owned(),
        });
    }
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for (name, value) in args.iter_mut() {
        if let Some(property) = properties.get(name) {
            *value = check_value(property, value).map_err(|problem| ArgumentError {
                name: name.clone(),
                problem,
            })?;
        }
    }
    Ok(())
}

/// Check one argument against its property schema: the value to use (an
/// integral float becomes an integer) or what is wrong.
pub fn check_value(property: &Value, value: &Value) -> Result<Value, String> {
    let value = fit_type(property, value)?;
    if value.is_number() {
        let number = value.as_f64().unwrap_or(f64::NAN);
        if let Some(min) = property
            .get("minimum")
            .filter(|min| min.as_f64().is_some_and(|min| number < min))
        {
            return Err(format!("must be at least {min} (got {value})"));
        }
        if let Some(max) = property
            .get("maximum")
            .filter(|max| max.as_f64().is_some_and(|max| number > max))
        {
            return Err(format!("must be at most {max} (got {value})"));
        }
    }
    if let Some(text) = value.as_str() {
        let length = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
        let bound = |key: &str| property.get(key).and_then(Value::as_u64);
        if let Some(min) = bound("minLength").filter(|&min| length < min) {
            return Err(format!(
                "must be at least {min} character(s) long (got {length})"
            ));
        }
        if let Some(max) = bound("maxLength").filter(|&max| length > max) {
            return Err(format!(
                "must be at most {max} characters long (got {length})"
            ));
        }
    }
    Ok(value)
}

/// `value` when it has one of the types `property` declares (an integral
/// float counts as an integer and becomes one when it fits an `i64`).
fn fit_type(property: &Value, value: &Value) -> Result<Value, String> {
    let types: Vec<&str> = match property.get("type") {
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => return Ok(value.clone()),
    };
    if types.iter().any(|name| has_type(name, value)) {
        return Ok(value.clone());
    }
    if types.contains(&"integer")
        && let Some(number) = value.as_f64().filter(|n| n.is_finite() && n.fract() == 0.0)
    {
        // Beyond `i64` the value stays a float: `maximum` rejects it.
        let exact = (number.abs() < 9.0e18).then(|| Value::from(number as i64));
        return Ok(exact.unwrap_or_else(|| value.clone()));
    }
    let expected: Vec<&str> = types
        .iter()
        .filter(|name| **name != "null")
        .map(|name| type_phrase(name))
        .collect();
    Err(format!("must be {} (got {value})", expected.join(" or ")))
}

fn has_type(name: &str, value: &Value) -> bool {
    match name {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn type_phrase(name: &str) -> &str {
    match name {
        "string" => "a string",
        "integer" => "an integer",
        "number" => "a number",
        "boolean" => "a boolean",
        "array" => "an array",
        "object" => "an object",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Map<String, Value> {
        let Value::Object(schema) = json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "minLength": 1, "maxLength": 5},
                "max_results": {"type": ["integer", "null"], "minimum": 1, "maximum": 100},
                "flag": {"type": ["boolean", "null"]},
            },
            "required": ["query"],
        }) else {
            unreachable!();
        };
        schema
    }

    fn check(args: Value) -> Result<Map<String, Value>, String> {
        let Value::Object(mut args) = args else {
            unreachable!();
        };
        check_arguments(&schema(), &mut args)
            .map(|()| args)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn arguments_outside_their_schema_are_rejected_with_the_reason() {
        let cases = [
            (json!({}), "'query' is required"),
            (
                json!({"query": ""}),
                "'query' must be at least 1 character(s) long (got 0)",
            ),
            (
                json!({"query": "éééééé"}),
                "'query' must be at most 5 characters long (got 6)",
            ),
            (json!({"query": 5}), "'query' must be a string (got 5)"),
            (
                json!({"query": null}),
                "'query' must be a string (got null)",
            ),
            (
                json!({"query": "q", "max_results": 0}),
                "'max_results' must be at least 1 (got 0)",
            ),
            (
                json!({"query": "q", "max_results": -7}),
                "'max_results' must be at least 1 (got -7)",
            ),
            (
                json!({"query": "q", "max_results": 101}),
                "'max_results' must be at most 100 (got 101)",
            ),
            (
                json!({"query": "q", "max_results": 18_446_744_073_709_551_615_u64}),
                "'max_results' must be at most 100 (got 18446744073709551615)",
            ),
            (
                json!({"query": "q", "max_results": 1e20}),
                "'max_results' must be at most 100 (got 1e+20)",
            ),
            (
                json!({"query": "q", "max_results": 2.5}),
                "'max_results' must be an integer (got 2.5)",
            ),
            (
                json!({"query": "q", "max_results": "5"}),
                "'max_results' must be an integer (got \"5\")",
            ),
            (
                json!({"query": "q", "flag": "yes"}),
                "'flag' must be a boolean (got \"yes\")",
            ),
        ];
        for (args, expected) in cases {
            assert_eq!(check(args.clone()).unwrap_err(), expected, "{args}");
        }
    }

    #[test]
    fn arguments_inside_their_schema_pass_and_integral_floats_become_integers() {
        let args = check(json!({
            "query": "ééééé",
            "max_results": 100.0,
            "flag": null,
            "other": "not declared",
        }))
        .expect("valid");
        assert_eq!(args["max_results"], json!(100));
        assert!(args["max_results"].is_i64());
        for max_results in [json!(1), json!(100), json!(null), json!(1.0)] {
            check(json!({"query": "q", "max_results": max_results})).expect("in range");
        }
    }
}
