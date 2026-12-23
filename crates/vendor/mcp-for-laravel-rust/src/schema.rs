//! Checks a value against a JSON Schema, as far as tools use it.
//!
//! A tool that says what its answer looks like has to keep to it: clients rely on the schema.
//! This checks the keywords tools write by hand: types, properties, required ones, items,
//! choices, and the simple limits. A keyword it doesn't know is passed over, not failed.

use serde_json::Value;

/// What is wrong with a value, with the path to where: `orders[2].total must be a number`.
pub(crate) fn check(value: &Value, schema: &Value) -> Result<(), String> {
    check_at(value, schema, "")
}

fn check_at(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(schema) = schema.as_object() else {
        // `true` and `{}` allow everything; `false` allows nothing.
        return match schema {
            Value::Bool(false) => Err(format!("{} isn't allowed", named(path))),
            _ => Ok(()),
        };
    };
    let name = named(path);

    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(several)) => several.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !types.is_empty() && !types.iter().any(|kind| is_a(value, kind)) {
        return Err(format!(
            "{name} must be {}, but is {}",
            types.join(" or "),
            kind_of(value)
        ));
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        return Err(format!("{name} isn't one of the allowed values"));
    }
    if let Some(only) = schema.get("const")
        && only != value
    {
        return Err(format!("{name} must be {only}"));
    }

    match value {
        Value::Object(fields) => {
            for required in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(required) = required.as_str()
                    && !fields.contains_key(required)
                {
                    return Err(format!("{} is missing", named(&joined(path, required))));
                }
            }
            let properties = schema.get("properties").and_then(Value::as_object);
            for (key, field) in fields {
                match properties.and_then(|properties| properties.get(key)) {
                    Some(property) => check_at(field, property, &joined(path, key))?,
                    None => match schema.get("additionalProperties") {
                        Some(Value::Bool(false)) => {
                            return Err(format!(
                                "{} isn't part of the schema",
                                named(&joined(path, key))
                            ));
                        }
                        Some(additional @ Value::Object(_)) => {
                            check_at(field, additional, &joined(path, key))?
                        }
                        _ => {}
                    },
                }
            }
        }
        Value::Array(items) => {
            if let Some(each) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    check_at(item, each, &format!("{path}[{index}]"))?;
                }
            }
            let count = items.len() as u64;
            if schema
                .get("minItems")
                .and_then(Value::as_u64)
                .is_some_and(|least| count < least)
            {
                return Err(format!("{name} has too few items"));
            }
            if schema
                .get("maxItems")
                .and_then(Value::as_u64)
                .is_some_and(|most| count > most)
            {
                return Err(format!("{name} has too many items"));
            }
        }
        Value::String(text) => {
            let length = text.chars().count() as u64;
            if schema
                .get("minLength")
                .and_then(Value::as_u64)
                .is_some_and(|least| length < least)
            {
                return Err(format!("{name} is too short"));
            }
            if schema
                .get("maxLength")
                .and_then(Value::as_u64)
                .is_some_and(|most| length > most)
            {
                return Err(format!("{name} is too long"));
            }
        }
        Value::Number(number) => {
            let number = number.as_f64().unwrap_or_default();
            if schema
                .get("minimum")
                .and_then(Value::as_f64)
                .is_some_and(|least| number < least)
            {
                return Err(format!("{name} is too small"));
            }
            if schema
                .get("maximum")
                .and_then(Value::as_f64)
                .is_some_and(|most| number > most)
            {
                return Err(format!("{name} is too large"));
            }
        }
        _ => {}
    }

    Ok(())
}

fn is_a(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        // `2.0` is a whole number too.
        "integer" => {
            value.is_i64()
                || value.is_u64()
                || value.as_f64().is_some_and(|number| number.fract() == 0.0)
        }
        _ => true,
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn joined(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn named(path: &str) -> String {
    if path.is_empty() {
        "The value".to_owned()
    } else {
        format!("`{path}`")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn order() -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "integer", "minimum": 1 },
                "status": { "type": "string", "enum": ["open", "paid"] },
                "note": { "type": ["string", "null"], "maxLength": 5 },
                "lines": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": { "total": { "type": "number" } },
                        "required": ["total"]
                    }
                }
            },
            "required": ["id", "status"],
            "additionalProperties": false
        })
    }

    #[test]
    fn a_value_that_fits_passes() {
        let value =
            json!({ "id": 7, "status": "paid", "note": null, "lines": [{ "total": 12.5 }] });

        assert_eq!(check(&value, &order()), Ok(()));
        assert_eq!(
            check(
                &json!([1, 2]),
                &json!({ "type": "array", "items": { "type": "integer" } })
            ),
            Ok(())
        );
        assert_eq!(check(&json!("anything"), &json!({})), Ok(()));
        assert_eq!(check(&json!(2.0), &json!({ "type": "integer" })), Ok(()));
        assert_eq!(
            check(
                &json!({ "new": 1 }),
                &json!({ "type": "object", "futureKeyword": 3 })
            ),
            Ok(())
        );
    }

    #[test]
    fn what_does_not_fit_is_named_with_its_place() {
        let wrong = |value: Value| check(&value, &order()).unwrap_err();

        assert_eq!(wrong(json!({ "status": "paid" })), "`id` is missing");
        assert_eq!(
            wrong(json!({ "id": "7", "status": "paid" })),
            "`id` must be integer, but is a string"
        );
        assert_eq!(
            wrong(json!({ "id": 0, "status": "paid" })),
            "`id` is too small"
        );
        assert_eq!(
            wrong(json!({ "id": 7, "status": "lost" })),
            "`status` isn't one of the allowed values"
        );
        assert_eq!(
            wrong(json!({ "id": 7, "status": "paid", "note": "too long" })),
            "`note` is too long"
        );
        assert_eq!(
            wrong(
                json!({ "id": 7, "status": "paid", "lines": [{ "total": 1 }, { "total": "x" }] })
            ),
            "`lines[1].total` must be number, but is a string"
        );
        assert_eq!(
            wrong(json!({ "id": 7, "status": "paid", "lines": [] })),
            "`lines` has too few items"
        );
        assert_eq!(
            wrong(json!({ "id": 7, "status": "paid", "extra": 1 })),
            "`extra` isn't part of the schema"
        );
        assert_eq!(
            wrong(json!([])),
            "The value must be object, but is an array"
        );
    }
}
