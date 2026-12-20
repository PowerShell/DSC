// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::args::AdapterOperation;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AdaptedOne {
    pub one: String,
    #[serde(rename = "_name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

const ADAPTED_ONE_VERSION: &str = "1.0.0";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AdaptedTwo {
    pub two: String,
    #[serde(rename = "_name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

const ADAPTED_TWO_VERSION: &str = "2.0.0";

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DscResource {
    /// The namespaced name of the resource.
    #[serde(rename="type")]
    pub type_name: String,
    /// The kind of resource.
    pub kind: String,
    /// The version of the resource.
    pub version: String,
    /// The capabilities of the resource.
    pub capabilities: Vec<String>,
    /// The file path to the resource.
    pub path: String,
    /// The directory path to the resource.
    pub directory: String,
    /// The implementation of the resource.
    #[serde(rename="implementedAs")]
    pub implemented_as: String,
    /// The properties of the resource.
    pub properties: Vec<String>,
    /// The required resource adapter for the resource.
    #[serde(rename="requireAdapter")]
    pub require_adapter: Option<String>,
}

pub fn adapt(resource_type: &str, input: &str, operation: &AdapterOperation, resource_path: &Option<String>, resource_version: &Option<String>, what_if: bool) -> Result<String, String> {
    if matches!(operation, AdapterOperation::Set)
        && let Some(log_path) = std::env::var_os("DSC_TEST_ADAPTER_PATH_LOG") {
            let path = serde_json::to_vec(resource_path).map_err(|err| err.to_string())?;
            std::fs::write(log_path, path).map_err(|err| format!("Failed to record adapter path: {err}"))?;
    }
    match operation {
        AdapterOperation::List => {
            let resource_one = DscResource {
                type_name: "Adapted/One".to_string(),
                kind: "resource".to_string(),
                version: ADAPTED_ONE_VERSION.to_string(),
                capabilities: vec!["get".to_string(), "set".to_string(), "test".to_string(), "export".to_string()],
                path: "path/to/adapted/one".to_string(),
                directory: "path/to/adapted".to_string(),
                implemented_as: "TestAdapted".to_string(),
                properties: vec!["one".to_string()],
                require_adapter: Some("Test/Adapter".to_string()),
            };
            let resource_two = DscResource {
                type_name: "Adapted/Two".to_string(),
                kind: "resource".to_string(),
                version: ADAPTED_TWO_VERSION.to_string(),
                capabilities: vec!["get".to_string(), "set".to_string(), "test".to_string(), "export".to_string()],
                path: "path/to/adapted/two".to_string(),
                directory: "path/to/adapted".to_string(),
                implemented_as: "TestAdapted".to_string(),
                properties: vec!["two".to_string()],
                require_adapter: Some("Test/Adapter".to_string()),
            };
            println!("{}", serde_json::to_string(&resource_one).unwrap());
            println!("{}", serde_json::to_string(&resource_two).unwrap());
            Ok(String::new())
        },
        AdapterOperation::Get => {
            match resource_type {
                "Adapted/One" => {
                    if let Some(version) = resource_version && version != ADAPTED_ONE_VERSION {
                        return Err(format!("Unsupported version for Adapted/One: {version}"));
                    }
                    let adapted_one = AdaptedOne {
                        one: "value1".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_one).unwrap())
                },
                "Adapted/Two" => {
                    if let Some(version) = resource_version && version != ADAPTED_TWO_VERSION {
                        return Err(format!("Unsupported version for Adapted/Two: {version}"));
                    }
                    let adapted_two = AdaptedTwo {
                        two: "value2".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_two).unwrap())
                },
                "Adapted/Three" => {
                    let adapted_three = AdaptedOne {
                        one: "value3".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_three).unwrap())
                },
                "Adapted/Deprecated" => {
                    let adapted_deprecated = AdaptedOne {
                        one: "deprecated".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_deprecated).unwrap())
                },
                "Adapted/SecurityContextElevated" => {
                    let adapted_security_context_elevated = AdaptedOne {
                        one: "elevated".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_elevated).unwrap())
                },
                "Adapted/SecurityContextRestricted" => {
                    let adapted_security_context_restricted = AdaptedOne {
                        one: "restricted".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_restricted).unwrap())
                },
                "Adapted/SecurityContextCurrent" => {
                    let adapted_security_context_current = AdaptedOne {
                        one: "current".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_current).unwrap())
                },
                "Adapted/ReturnState" | "Adapted/ReturnStateAndDiff" | "AdaptedReturn/Inherit" | "AdaptedReturn/Override"
                | "AdaptedWhatIf/Override" | "AdaptedWhatIfReturns/Override" => {
                    let mut state = serde_json::json!({ "one": "fromGet" });
                    // Echo the secret from the input so tests can verify DSC redacts it in the before state.
                    let input: serde_json::Value = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for {resource_type}: {e}"))?;
                    if let Some(secret) = input.get("secret") {
                        state["secret"] = secret.clone();
                    }
                    Ok(state.to_string())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::Set | AdapterOperation::Test => {
            match resource_type {
                "Adapted/One" => {
                    if let Some(version) = resource_version && version != ADAPTED_ONE_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    let adapted_one: AdaptedOne = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/One: {e}"))?;
                    Ok(serde_json::to_string(&adapted_one).unwrap())
                },
                "Adapted/Two" => {
                    if let Some(version) = resource_version && version != ADAPTED_TWO_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    let adapted_two: AdaptedTwo = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/Two: {e}"))?;
                    Ok(serde_json::to_string(&adapted_two).unwrap())
                },
                "Adapted/Three" => {
                    let adapted_three: AdaptedOne = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/Three: {e}"))?;
                    Ok(serde_json::to_string(&adapted_three).unwrap())
                },
                "Adapted/SecurityContextElevated" => {
                    let adapted_security_context_elevated: AdaptedOne = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/SecurityContextElevated: {e}"))?;
                    Ok(serde_json::to_string(&adapted_security_context_elevated).unwrap())
                },
                "Adapted/SecurityContextRestricted" => {
                    let adapted_security_context_restricted: AdaptedOne = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/SecurityContextRestricted: {e}"))?;
                    Ok(serde_json::to_string(&adapted_security_context_restricted).unwrap())
                },
                "Adapted/SecurityContextCurrent" => {
                    let adapted_security_context_current: AdaptedOne = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for Adapted/SecurityContextCurrent: {e}"))?;
                    Ok(serde_json::to_string(&adapted_security_context_current).unwrap())
                },
                // The what-if output is always the state only, whichever return kind applies to the actual set.
                "AdaptedWhatIf/Override" | "AdaptedWhatIfReturns/Override" if what_if => {
                    Ok(serde_json::json!({ "one": "fromWhatIf" }).to_string())
                },
                "Adapted/ReturnState" | "AdaptedReturn/Override" | "AdaptedWhatIf/Override" => {
                    Ok(serde_json::json!({ "one": "fromOperation" }).to_string())
                },
                "Adapted/ReturnStateAndDiff" | "AdaptedReturn/Inherit" | "AdaptedWhatIfReturns/Override" => {
                    // Report no differences when the input already matches the state the adapter returns.
                    let input: serde_json::Value = serde_json::from_str(input)
                        .map_err(|e| format!("Failed to parse input for {resource_type}: {e}"))?;
                    let diff: Vec<&str> = if input.get("one").and_then(serde_json::Value::as_str) == Some("fromOperation") {
                        Vec::new()
                    } else {
                        vec!["fromAdapter"]
                    };
                    println!("{}", serde_json::json!({ "one": "fromOperation" }));
                    println!("{}", serde_json::json!(diff));
                    Ok(String::new())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::WhatIf => {
            match resource_type {
                "AdaptedReturn/Inherit" | "AdaptedReturn/Override" => {
                    println!("{}", serde_json::json!({ "one": "fromWhatIf" }));
                    println!("{}", serde_json::json!(["fromWhatIf"]));
                    Ok(String::new())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::Delete => {
            match resource_type {
                "Adapted/One" => {
                    if let Some(version) = resource_version && version != ADAPTED_ONE_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    Ok(String::new())
                },
                "Adapted/Two" => {
                    if let Some(version) = resource_version && version != ADAPTED_TWO_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    Ok(String::new())
                },
                "Adapted/SecurityContextElevated" | "Adapted/SecurityContextRestricted" | "Adapted/SecurityContextCurrent" => {
                    Ok(String::new())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::Export => {
            match resource_type {
                "Adapted/One" => {
                    if let Some(version) = resource_version && version != ADAPTED_ONE_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    let adapted_one = AdaptedOne {
                        one: "first1".to_string(),
                        name: Some("first".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_one).unwrap());
                    let adapted_one = AdaptedOne {
                        one: "second1".to_string(),
                        name: Some("second".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_one).unwrap());
                    Ok(String::new())
                },
                "Adapted/Two" => {
                    if let Some(version) = resource_version && version != ADAPTED_TWO_VERSION {
                        return Err(format!("Unsupported version for {resource_type}: {version}"));
                    }
                    let adapted_two = AdaptedTwo {
                        two: "first2".to_string(),
                        name: Some("first".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_two).unwrap());
                    let adapted_two = AdaptedTwo {
                        two: "second2".to_string(),
                        name: Some("second".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_two).unwrap());
                    Ok(String::new())
                },
                "Adapted/Three" => {
                    let adapted_three = AdaptedOne {
                        one: "first3".to_string(),
                        name: Some("first".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_three).unwrap());
                    let adapted_three = AdaptedOne {
                        one: "second3".to_string(),
                        name: Some("second".to_string()),
                        path: None,
                    };
                    println!("{}", serde_json::to_string(&adapted_three).unwrap());
                    Ok(String::new())
                },
                "Adapted/SecurityContextElevated" => {
                    let adapted_security_context_elevated = AdaptedOne {
                        one: "elevated".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_elevated).unwrap())
                },
                "Adapted/SecurityContextRestricted" => {
                    let adapted_security_context_restricted = AdaptedOne {
                        one: "restricted".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_restricted).unwrap())
                },
                "Adapted/SecurityContextCurrent" => {
                    let adapted_security_context_current = AdaptedOne {
                        one: "current".to_string(),
                        name: None,
                        path: resource_path.clone(),
                    };
                    Ok(serde_json::to_string(&adapted_security_context_current).unwrap())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::Schema => {
            match resource_type {
                "Adapted/One" => {
                    let schema = schemars::schema_for!(AdaptedOne);
                    Ok(serde_json::to_string(&schema).unwrap())
                },
                "Adapted/Two" => {
                    let schema = schemars::schema_for!(AdaptedTwo);
                    Ok(serde_json::to_string(&schema).unwrap())
                },
                "Adapted/SecurityContextElevated" | "Adapted/SecurityContextRestricted" | "Adapted/SecurityContextCurrent" => {
                    let schema = schemars::schema_for!(AdaptedOne);
                    Ok(serde_json::to_string(&schema).unwrap())
                },
                _ => Err(format!("Unknown resource type: {resource_type}")),
            }
        },
        AdapterOperation::Validate => {
            Ok("{\"valid\": true}".to_string())
        },
    }
}
