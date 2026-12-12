// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::server::mcp_server::McpServer;
use crate::util::{current_dsc_version, parse_input_to_json_value};
use dsc_lib::{
    configure::{
        config_doc::{Configuration, ExecutionKind},
        config_result::{
            ConfigurationExportResult, ConfigurationGetResult, ConfigurationSetResult,
            ConfigurationTestResult,
        },
        Configurator,
    },
    progress::ProgressFormat,
    types::FullyQualifiedTypeName,
};
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router, ErrorData as McpError, Json};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::task;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ConfigOperation {
    Get,
    Set,
    Test,
    Export,
    Resolve,
}

#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ConfigOperationResult {
    GetResult(Box<ConfigurationGetResult>),
    SetResult(Box<ConfigurationSetResult>),
    TestResult(Box<ConfigurationTestResult>),
    ExportResult(Box<ConfigurationExportResult>),
    ResolveResult(Box<Configuration>),
}

#[derive(Serialize, JsonSchema)]
pub struct InvokeDscConfigResponse {
    pub result: ConfigOperationResult,
}

#[derive(Deserialize, JsonSchema)]
pub struct InvokeDscConfigRequest {
    #[schemars(description = "The operation to perform on the DSC configuration")]
    pub operation: ConfigOperation,
    #[schemars(description = "The DSC configuration document as a YAML string")]
    pub configuration: String,
    #[schemars(
        description = "Optional parameters to pass to the configuration as a JSON or YAML string, with or without a top-level 'parameters' wrapper"
    )]
    pub parameters: Option<String>,
    #[schemars(
        description = "When true and operation is 'set', simulate the change (what-if / dry-run) instead of applying it. The result includes 'metadata.Microsoft.DSC.executionType' = 'whatIf'. Only valid with the 'set' operation."
    )]
    #[serde(default)]
    pub what_if: Option<bool>,
    #[schemars(
        description = "For 'resolve' only, resource types whose properties are preserved without expression evaluation. Built-in Includes, Groups, and Assertions are always resolved."
    )]
    #[serde(default)]
    pub preserve_properties: Vec<FullyQualifiedTypeName>,
}

#[tool_router(router = invoke_dsc_config_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Invoke a DSC configuration operation (Get, Set, Test, Export, Resolve) with optional parameters. Resolve materializes a configuration without resource or extension invocation. Set 'what_if' to true to preview a Set without applying changes.",
        annotations(
            title = "Invoke a DSC configuration operation (Get, Set, Test, Export, Resolve) with optional parameters and what-if support",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true,
        )
    )]
    pub async fn invoke_dsc_config(
        &self,
        Parameters(InvokeDscConfigRequest {
            operation,
            configuration,
            parameters,
            what_if,
            preserve_properties,
        }): Parameters<InvokeDscConfigRequest>,
    ) -> Result<Json<InvokeDscConfigResponse>, McpError> {
        let result = task::spawn_blocking(move || {
            if what_if.unwrap_or(false) && !matches!(operation, ConfigOperation::Set) {
                return Err(McpError::invalid_params(
                    t!("server.invoke_dsc_config.whatIfOnlySet"),
                    None,
                ));
            }
            if !preserve_properties.is_empty() && !matches!(operation, ConfigOperation::Resolve) {
                return Err(McpError::invalid_params(
                    t!("server.invoke_dsc_config.preservePropertiesOnlyResolve"),
                    None,
                ));
            }
            let config_value = match parse_input_to_json_value(&configuration, "Configuration") {
                Ok(value) => value,
                Err(e) => {
                    return Err(McpError::invalid_request(
                        t!("server.invoke_dsc_config.invalidConfiguration"),
                        Some(serde_json::Value::String(e.to_string())),
                    ));
                }
            };
            let config = serde_json::from_value::<Configuration>(config_value).map_err(|e| {
                McpError::invalid_request(
                    t!("server.invoke_dsc_config.invalidConfiguration"),
                    Some(serde_json::Value::String(e.to_string())),
                )
            })?;

            let config_json = match serde_json::to_string(&config) {
                Ok(json) => json,
                Err(e) => {
                    return Err(McpError::internal_error(
                        format!("{}: {e}", t!("server.invoke_dsc_config.failedSerialize")),
                        None,
                    ))
                }
            };

            let configuration = if matches!(operation, ConfigOperation::Resolve) {
                Configurator::new_for_resolve(&config_json, current_dsc_version())
            } else {
                let mut context = dsc_lib::configure::context::Context::new();
                context.dsc_version = current_dsc_version();
                if what_if.unwrap_or(false) {
                    context.execution_type = ExecutionKind::WhatIf;
                }
                Configurator::new_with_context(&config_json, ProgressFormat::None, context)
            };
            let mut configurator = match configuration {
                Ok(configurator) => configurator,
                Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
            };

            if what_if.unwrap_or(false) {
                configurator.context.execution_type = ExecutionKind::WhatIf;
            }

            let parameters_value: Option<serde_json::Value> = if let Some(params_str) = parameters {
                let params_json = match serde_yaml::from_str::<serde_yaml::Value>(&params_str) {
                    Ok(yaml) => match serde_json::to_value(yaml) {
                        Ok(json) => json,
                        Err(e) => {
                            return Err(McpError::invalid_request(
                                format!(
                                    "{}: {e}",
                                    t!("server.invoke_dsc_config.failedConvertJson")
                                ),
                                None,
                            ))
                        }
                    },
                    Err(e) => {
                        return Err(McpError::invalid_request(
                            format!(
                                "{}: {e}",
                                t!("server.invoke_dsc_config.invalidParameters")
                            ),
                            None,
                        ))
                    }
                };

                if params_json
                    .get("parameters")
                    .is_some_and(serde_json::Value::is_object)
                {
                    Some(params_json)
                } else {
                    Some(serde_json::json!({
                        "parameters": params_json
                    }))
                }
            } else {
                None
            };

            if let Err(e) = configurator.set_context(parameters_value.as_ref()) {
                return Err(McpError::invalid_request(
                    format!("{}: {e}", t!("server.invoke_dsc_config.failedSetParameters")),
                    None,
                ));
            }

            match operation {
                ConfigOperation::Get => {
                    let result = match configurator.invoke_get() {
                        Ok(res) => res,
                        Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
                    };
                    Ok(ConfigOperationResult::GetResult(Box::new(result)))
                }
                ConfigOperation::Set => {
                    let result = match configurator.invoke_set(false) {
                        Ok(res) => res,
                        Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
                    };
                    Ok(ConfigOperationResult::SetResult(Box::new(result)))
                }
                ConfigOperation::Test => {
                    let result = match configurator.invoke_test() {
                        Ok(res) => res,
                        Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
                    };
                    Ok(ConfigOperationResult::TestResult(Box::new(result)))
                }
                ConfigOperation::Export => {
                    let result = match configurator.invoke_export() {
                        Ok(res) => res,
                        Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
                    };
                    Ok(ConfigOperationResult::ExportResult(Box::new(result)))
                }
                ConfigOperation::Resolve => {
                    let base = std::env::current_dir()
                        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                    let result = configurator.resolve(&base, &preserve_properties)
                        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                    Ok(ConfigOperationResult::ResolveResult(Box::new(result)))
                }
            }
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))??;

        Ok(Json(InvokeDscConfigResponse { result }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    async fn invoke(arguments: Value) -> Result<Json<InvokeDscConfigResponse>, McpError> {
        McpServer::new()
            .invoke_dsc_config(Parameters(serde_json::from_value(arguments).unwrap()))
            .await
    }

    #[tokio::test]
    async fn static_resolve_server_materializes_without_installed_resources() {
        let schema = "https://aka.ms/dsc/schemas/v3/bundled/config/document.json";
        let child = json!({
            "$schema":schema,
            "parameters":{"text":{"type":"string","defaultValue":"child"}},
            "resources":[{"type":"NotInstalled/Resource","name":"Child",
                "properties":{"text":"[parameters('text')]"}}]
        });
        let config = json!({
            "$schema":schema,
            "parameters":{"count":{"type":"int","defaultValue":1}},
            "resources":[
                {"type":"NotInstalled/Resource","name":"Number",
                    "properties":{"value":"[add(parameters('count'),1)]"}},
                {"type":"Microsoft.DSC/Include","name":"Include",
                    "properties":{"configurationContent":child.to_string()}},
                {"type":"NotInstalled/Group","name":"Custom",
                    "properties":{"expression":"[parameters('owned')]"}}
            ]
        });
        let response = invoke(json!({
            "operation":"resolve","configuration":config.to_string(),
            "parameters":"count: 3","preserve_properties":["notinstalled/GROUP"]
        })).await.unwrap();
        let result = serde_json::to_value(response.0).unwrap();
        let resources = &result["result"]["resources"];
        assert_eq!(resources[0]["properties"]["value"], 4);
        assert_eq!(resources[1]["type"], "Microsoft.DSC/Group");
        assert_eq!(resources[1]["properties"]["resources"][0]["properties"]["text"], "child");
        assert_eq!(resources[2]["properties"]["expression"], "[parameters('owned')]");
    }

    #[tokio::test]
    async fn static_resolve_server_rejects_runtime_expressions() {
        let config = json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
            "resources":[{"type":"NotInstalled/Resource","name":"Runtime",
                "properties":{"value":"[envvar('PATH')]"}}]
        });
        let error = invoke(json!({
            "operation":"resolve","configuration":config.to_string()
        })).await.err().expect("runtime expressions must fail");
        assert!(error.message.contains("requires runtime information"));
    }

    #[tokio::test]
    async fn static_resolve_server_rejects_incompatible_options() {
        for (arguments, option) in [
            (json!({"operation":"resolve","configuration":"invalid","what_if":true}), "what_if"),
            (json!({"operation":"get","configuration":"invalid",
                "preserve_properties":["NotInstalled/Group"]}), "preserve_properties")
        ] {
            let error = invoke(arguments).await.err().expect("incompatible options must fail");
            assert!(error.message.contains(option));
            assert_eq!(serde_json::to_value(error).unwrap()["code"], -32602);
        }
    }
}
