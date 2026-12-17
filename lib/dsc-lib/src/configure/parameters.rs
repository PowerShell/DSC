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
    let parameters = match serde_json::from_value::<ComplexInput>(parameters.clone()) {
        Ok(complex_input) if parameters.get("parameters").and_then(Value::as_object)
            .is_some_and(|values| values.values().all(Value::is_object)) => {
            trace!("{}", t!("configure.parameters.importingParametersFromComplexInput"));
            let mut result: HashMap<String, Value> = HashMap::new();
            for (name, input_object) in complex_input.parameters {
                result.insert(name, input_object.value);
            }
            result
        },
        _ => {
            match serde_json::from_value::<SimpleInput>(parameters.clone()) {
                Ok(simple_input) => {
                    trace!("{}", t!("configure.parameters.importingParametersFromInput"));
                    simple_input.parameters
                }
                Err(e) => {
                    return Err(DscError::Parser(t!("configure.parameters.invalidParamsFormat", error = e).to_string()));
                }
            }
        }
    };
    Ok(parameters)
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
    fn import_simple_object_with_value_property() {
        let input = json!({
            "parameters": {
                "settings": { "value": "literal", "enabled": true },
                "region": "fr"
            }
        });

        let parameters = import_parameters(&input).unwrap();
        assert_eq!(parameters["settings"], input["parameters"]["settings"]);
        assert_eq!(parameters["region"], json!("fr"));
    }
}
