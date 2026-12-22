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

/// Points a secure parameter at a secret instead of carrying the value in the parameters input.
///
/// DSC retrieves the secret through the extensions with the `secret` capability when it sets the
/// parameters, the same way the `secret()` configuration function does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretReference {
    /// The name of the secret to retrieve.
    pub secret_name: String,
    /// The vault to retrieve the secret from. When omitted, DSC asks every secret extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
}

/// The input for a single parameter.
///
/// Serializes to the wrapped parameters format, where a parameter is either `{"value": ...}` or
/// `{"reference": {...}}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ParameterInput {
    /// A literal value, used as is.
    Value(Value),
    /// A reference to a secret. Only valid for `secureString` and `secureObject` parameters.
    Reference(SecretReference),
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

/// Import the parameters input, detecting whether it uses the simple or the wrapped format.
///
/// The input uses the wrapped format when every parameter is an object with a `value` or a
/// `reference` property. In any other case the input uses the simple format, where DSC uses
/// every parameter as a literal value.
///
/// # Arguments
///
/// * `parameters` - The parameters input, an object with a `parameters` property.
///
/// # Errors
///
/// This function returns an error when the input isn't an object with a `parameters` object, when
/// a wrapped parameter defines both `value` and `reference`, or when a `reference` isn't a valid
/// secret reference.
pub fn import_parameters(parameters: &Value) -> Result<HashMap<String, ParameterInput>, DscError> {
    if let Some(entries) = parameters.get("parameters").and_then(Value::as_object)
        && entries.values().all(is_wrapped_parameter) {
        trace!("{}", t!("configure.parameters.importingParametersFromComplexInput"));
        let mut result: HashMap<String, ParameterInput> = HashMap::new();
        for (name, entry) in entries {
            result.insert(name.clone(), import_wrapped_parameter(name, entry)?);
        }
        return Ok(result);
    }

    match serde_json::from_value::<SimpleInput>(parameters.clone()) {
        Ok(simple_input) => {
            trace!("{}", t!("configure.parameters.importingParametersFromInput"));
            Ok(simple_input.parameters.into_iter()
                .map(|(name, value)| (name, ParameterInput::Value(value)))
                .collect())
        }
        Err(e) => {
            Err(DscError::Parser(t!("configure.parameters.invalidParamsFormat", error = e).to_string()))
        }
    }
}

/// Check whether a parameter is an object with a `value` or a `reference` property.
fn is_wrapped_parameter(entry: &Value) -> bool {
    entry.as_object().is_some_and(|entry| entry.contains_key("value") || entry.contains_key("reference"))
}

/// Convert a parameter in the wrapped format to its input.
///
/// # Arguments
///
/// * `name` - The name of the parameter, used in error messages.
/// * `entry` - The parameter, which [`is_wrapped_parameter`] accepted.
///
/// # Errors
///
/// This function returns an error when the parameter defines both `value` and `reference`, or
/// when the `reference` isn't a valid secret reference.
fn import_wrapped_parameter(name: &str, entry: &Value) -> Result<ParameterInput, DscError> {
    match (entry.get("value"), entry.get("reference")) {
        (Some(_), Some(_)) => {
            Err(DscError::Parser(t!("configure.parameters.valueAndReference", name = name).to_string()))
        },
        (_, Some(reference)) => {
            let reference = serde_json::from_value::<SecretReference>(reference.clone()).map_err(|err| {
                DscError::Parser(t!("configure.parameters.invalidSecretReference", name = name, error = err).to_string())
            })?;
            if reference.secret_name.is_empty() {
                return Err(DscError::Parser(t!("configure.parameters.emptySecretName", name = name).to_string()));
            }
            Ok(ParameterInput::Reference(reference))
        },
        (value, None) => Ok(ParameterInput::Value(value.cloned().unwrap_or_default())),
    }
}

#[cfg(test)]
mod tests {
    use super::{import_parameters, ParameterInput, SecretReference};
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
            assert_eq!(import_parameters(&simple).unwrap()["items"], ParameterInput::Value(value.clone()));

            let complex = json!({ "parameters": { "items": { "value": value } } });
            assert_eq!(import_parameters(&complex).unwrap()["items"], ParameterInput::Value(value));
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
        assert_eq!(parameters["settings"], ParameterInput::Value(input["parameters"]["settings"].clone()));
        assert_eq!(parameters["region"], ParameterInput::Value(json!("fr")));
    }

    #[test]
    fn import_reference_next_to_value() {
        let input = json!({
            "parameters": {
                "region": { "value": "westeurope" },
                "adminPassword": { "reference": { "secretName": "admin-password", "vault": "prod" } },
                "apiKey": { "reference": { "secretName": "api-key" } }
            }
        });

        let parameters = import_parameters(&input).unwrap();
        assert_eq!(parameters["region"], ParameterInput::Value(json!("westeurope")));
        assert_eq!(parameters["adminPassword"], ParameterInput::Reference(SecretReference {
            secret_name: "admin-password".to_string(),
            vault: Some("prod".to_string()),
        }));
        assert_eq!(parameters["apiKey"], ParameterInput::Reference(SecretReference {
            secret_name: "api-key".to_string(),
            vault: None,
        }));
    }

    #[test]
    fn import_reference_next_to_bare_value_is_simple_input() {
        let input = json!({
            "parameters": {
                "region": "westeurope",
                "adminPassword": { "reference": { "secretName": "admin-password" } }
            }
        });

        let parameters = import_parameters(&input).unwrap();
        assert_eq!(parameters["adminPassword"], ParameterInput::Value(input["parameters"]["adminPassword"].clone()));
    }

    #[test_case::test_case(json!({ "value": "literal", "reference": { "secretName": "one" } }), "both 'value' and 'reference'"; "value and reference")]
    #[test_case::test_case(json!({ "reference": "one" }), "invalid secret reference"; "reference is not an object")]
    #[test_case::test_case(json!({ "reference": { "vault": "prod" } }), "secretName"; "missing secret name")]
    #[test_case::test_case(json!({ "reference": { "secretName": "" } }), "empty 'secretName'"; "empty secret name")]
    #[test_case::test_case(json!({ "reference": { "secretName": "one", "secretVersion": "2" } }), "secretVersion"; "unknown property")]
    fn import_invalid_reference(entry: serde_json::Value, expected: &str) {
        let input = json!({ "parameters": { "adminPassword": entry } });
        let error = import_parameters(&input).unwrap_err().to_string();
        assert!(error.contains("adminPassword"), "{error}");
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn parameter_input_serializes_to_wrapped_format() {
        let value = serde_json::to_value(ParameterInput::Value(json!(["one"]))).unwrap();
        assert_eq!(value, json!({ "value": ["one"] }));

        let reference = serde_json::to_value(ParameterInput::Reference(SecretReference {
            secret_name: "one".to_string(),
            vault: None,
        })).unwrap();
        assert_eq!(reference, json!({ "reference": { "secretName": "one" } }));
    }
}
