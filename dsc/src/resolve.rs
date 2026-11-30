// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::util::parse_input_to_json;
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::Read;
use std::fs::File;
use std::path::{Path, PathBuf};
use tracing::{debug, info};

use crate::util::DSC_CONFIG_ROOT;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub enum IncludeKind {
    /// The path to the file to include.  Path is relative to the file containing the include
    /// and not allowed to reference parent directories.  If a configuration document is used
    /// instead of a file, then the path is relative to the current working directory.
    #[serde(rename = "configurationFile")]
    ConfigurationFile(String),
    #[serde(rename = "configurationContent")]
    ConfigurationContent(String),
    #[serde(rename = "configuration")]
    Configuration(Map<String, Value>),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub enum IncludeParametersKind {
    #[serde(rename = "parametersFile")]
    ParametersFile(String),
    #[serde(rename = "parametersContent")]
    ParametersContent(String),
    #[serde(rename = "parameters")]
    Parameters(Map<String, Value>),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Include {
    #[serde(flatten)]
    pub configuration: IncludeKind,
    #[serde(flatten)]
    pub parameters: Option<IncludeParametersKind>,
}

/// Resolve the configuration and parameters specified in the Include input as JSON strings.
///
/// # Arguments
///
/// * `input` - The Include input as a JSON string.
///
/// # Returns
///
/// A tuple containing the parameters as JSON and the configuration content
/// as a JSON string.
///
/// # Errors
///
/// This function will return an error if the Include input is not valid JSON, if the file
/// specified in the Include input cannot be read, or if the content of the file cannot be
/// deserialized as YAML or JSON.
pub fn get_contents(input: &str) -> Result<(Option<String>, String), String> {
    debug!("{}", t!("resolve.processingInclude"));

    // deserialize the Include input
    let include = match serde_json::from_str::<Include>(input) {
        Ok(include) => include,
        Err(err) => {
            return Err(format!("{}: {err}", t!("resolve.invalidInclude")));
        }
    };

    let config_json = match include.configuration {
        IncludeKind::ConfigurationFile(file_path) => {
            let include_path = normalize_path(Path::new(&file_path))?;

            // read the file specified in the Include input
            let mut buffer: Vec<u8> = Vec::new();
            match File::open(&include_path) {
                Ok(mut file) => {
                    match file.read_to_end(&mut buffer) {
                        Ok(_) => (),
                        Err(err) => {
                            return Err(t!("resolve.failedToReadFile", path = include_path.to_string_lossy(), error = err.to_string()).to_string());
                        }
                    }
                },
                Err(err) => {
                    return Err(t!("resolve.failedToOpenFile", path = include_path.to_string_lossy(), error = err.to_string()).to_string());
                }
            }
            // convert the buffer to a string
            let include_content = match String::from_utf8(buffer) {
                Ok(input) => input,
                Err(err) => {
                    return Err(t!("resolve.invalidFileContent", path = include_path.to_string_lossy(), error = err.to_string()).to_string());
                }
            };

            match parse_input_to_json(&include_content) {
                Ok(json) => json,
                Err(err) => {
                    return Err(t!("resolve.invalidFile", path = include_path.to_string_lossy(), error = err.to_string()).to_string());
                }
            }
        },
        IncludeKind::ConfigurationContent(text) => {
            match parse_input_to_json(&text) {
                Ok(json) => json,
                Err(err) => {
                    return Err(t!("resolve.invalidContent", error = err.to_string()).to_string());
                }
            }
        },
        IncludeKind::Configuration(configuration) => Value::Object(configuration).to_string(),
    };

    let parameters = match include.parameters {
        Some(IncludeParametersKind::ParametersFile(file_path)) => {
            // combine the path with DSC_CONFIG_ROOT
            let parameters_file = normalize_path(Path::new(&file_path))?;
            info!("{} '{parameters_file:?}'", t!("resolve.resolvingParameters"));
            match std::fs::read_to_string(&parameters_file) {
                Ok(parameters) => {
                    let parameters_json = match parse_input_to_json(&parameters) {
                        Ok(json) => json,
                        Err(err) => {
                            return Err(t!("resolve.failedParseParametersFile", path = parameters_file.to_string_lossy(), error = err.to_string()).to_string());
                        }
                    };
                    Some(parameters_json)
                },
                Err(err) => {
                    return Err(t!("resolve.couldNotReadParametersFile", path = parameters_file.to_string_lossy(), error = err.to_string()).to_string());
                }
            }
        },
        Some(IncludeParametersKind::ParametersContent(text)) => {
            let parameters_json = match parse_input_to_json(&text) {
                Ok(json) => json,
                Err(err) => {
                    return Err(t!("resolve.invalidParametersContent", error = err.to_string()).to_string());
                }
            };
            Some(parameters_json)
        },
        Some(IncludeParametersKind::Parameters(parameters)) => {
            let parameters: Map<String, Value> = parameters.into_iter()
                .map(|(name, value)| (name, serde_json::json!({ "value": value })))
                .collect();
            Some(serde_json::json!({ "parameters": parameters }).to_string())
        },
        None => {
            debug!("{}", t!("resolve.noParameters"));
            None
        }
    };

    Ok((parameters, config_json))
}

fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        // check that no components of the path are '..'
        if path.components().any(|c| c == std::path::Component::ParentDir) {
            return Err(t!("resolve.invalidPath", path = path.to_string_lossy()).to_string());
        }

        // use DSC_CONFIG_ROOT env var as current directory
        let current_directory = match std::env::var(DSC_CONFIG_ROOT) {
            Ok(current_directory) => current_directory,
            Err(_err) => {
                // use current working directory
                match std::env::current_dir() {
                    Ok(current_directory) => current_directory.to_string_lossy().into_owned(),
                    Err(err) => {
                        return Err(format!("{}: {err}", t!("resolve.failedGetCurrentDirectory")));
                    }
                }
            }
        };

        // combine the current directory with the Include path
        Ok(Path::new(&current_directory).join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn include_objects() {
        let configuration = json!({ "resources": [] });
        let parameters = json!({
            "text": "value",
            "number": 42,
            "enabled": true,
            "items": ["one", "two"],
            "object": { "nested": "value" }
        });
        let input = json!({
            "configuration": configuration,
            "parameters": parameters
        });
        let (resolved_parameters, resolved_configuration) = get_contents(&input.to_string()).unwrap();

        assert_eq!(serde_json::from_str::<Value>(&resolved_configuration).unwrap(), configuration);
        assert_eq!(serde_json::from_str::<Value>(&resolved_parameters.unwrap()).unwrap(),
            json!({ "parameters": {
                "text": { "value": "value" },
                "number": { "value": 42 },
                "enabled": { "value": true },
                "items": { "value": ["one", "two"] },
                "object": { "value": { "nested": "value" } }
            } }));
    }

    #[test]
    fn include_object_without_parameters() {
        let input = json!({ "configuration": { "resources": [] } });
        let (parameters, _) = get_contents(&input.to_string()).unwrap();
        assert_eq!(parameters, None);
    }

    #[test]
    fn include_content_with_parameter_object() {
        let input = json!({
            "configurationContent": "resources: []",
            "parameters": { "osFamily": "macOS" }
        });
        let (parameters, configuration) = get_contents(&input.to_string()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&configuration).unwrap(), json!({ "resources": [] }));
        assert_eq!(serde_json::from_str::<Value>(&parameters.unwrap()).unwrap(),
            json!({ "parameters": { "osFamily": { "value": "macOS" } } }));
    }

    #[test]
    fn include_object_with_parameter_content() {
        let input = json!({
            "configuration": { "resources": [] },
            "parametersContent": "parameters:\n  osFamily: macOS"
        });
        let (parameters, _) = get_contents(&input.to_string()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&parameters.unwrap()).unwrap(),
            json!({ "parameters": { "osFamily": "macOS" } }));
    }

    #[test]
    fn include_requires_objects() {
        for value in [json!("text"), json!([]), json!(null), json!(42), json!(true)] {
            assert!(serde_json::from_value::<Include>(json!({ "configuration": value })).is_err());
            assert!(serde_json::from_value::<IncludeParametersKind>(json!({ "parameters": value })).is_err());
        }
    }
}
