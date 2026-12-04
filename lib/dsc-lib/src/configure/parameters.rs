// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::dscerror::DscError;
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, fmt::Display};
use tracing::trace;

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SimpleInput {
    pub parameters: HashMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ComplexInput {
    pub parameters: HashMap<String, InputObject>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InputObject {
    pub value: Value,
}

pub const SECURE_VALUE_REDACTED: &str = "<secureValue>";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[schemars(inline)]
pub struct SecureString {
    #[serde(rename = "secureString")]
    pub secure_string: String,
}

impl Display for SecureString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{SECURE_VALUE_REDACTED}")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[schemars(inline)]
pub struct SecureObject {
    #[serde(rename = "secureObject")]
    pub secure_object: Value,
}

impl Display for SecureObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{SECURE_VALUE_REDACTED}")
    }
}

pub fn import_parameters(parameters: &Value) -> Result<HashMap<String, Value>, DscError> {
    let simple_input = serde_json::from_value::<SimpleInput>(parameters.clone())
        .map_err(|e| DscError::Parser(t!("configure.parameters.invalidParamsFormat", error = e).to_string()))?;

    let has_complex_input = simple_input.parameters.values().any(|value| {
        value.as_object().is_some_and(|object| object.contains_key("value"))
    });
    if has_complex_input {
        trace!("{}", t!("configure.parameters.importingParametersFromComplexInput"));
    } else {
        trace!("{}", t!("configure.parameters.importingParametersFromInput"));
    }

    Ok(simple_input.parameters.into_iter().map(|(name, value)| {
        let value = match value.as_object().and_then(|object| object.get("value")) {
            Some(value) => value.clone(),
            None => value,
        };
        (name, value)
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::import_parameters;
    use serde_json::json;

    #[test]
    fn import_array_parameters_and_complex_wrappers() {
        for value in [
            json!([]),
            json!(["one"]),
            json!(["one", "two"]),
            json!([{"value": "one"}]),
            json!([[1, 2]]),
        ] {
            let simple = json!({ "parameters": { "items": value } });
            assert_eq!(import_parameters(&simple).unwrap()["items"], value);

            let complex = json!({ "parameters": { "items": { "value": value } } });
            assert_eq!(import_parameters(&complex).unwrap()["items"], value);
        }
    }

    #[test]
    fn import_mixed_simple_and_complex_parameters() {
        let input = json!({
            "parameters": {
                "region": { "value": "fr" },
                "urls": ["https://example.test"]
            }
        });

        let parameters = import_parameters(&input).unwrap();
        assert_eq!(parameters["region"], json!("fr"));
        assert_eq!(parameters["urls"], json!(["https://example.test"]));
    }
}
