// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::args::{GetOutputFormat, OutputFormat};
use crate::util::{EXIT_DSC_ERROR, EXIT_INVALID_ARGS, EXIT_JSON_ERROR, EXIT_DSC_RESOURCE_NOT_FOUND, write_object};
use dsc_lib::configure::config_doc::{Configuration, ExecutionKind};
use dsc_lib::configure::add_resource_export_results_to_configuration;
use dsc_lib::configure::context::Context;
use dsc_lib::discovery::ResourceKind;
use dsc_lib::discovery::discovery_trait::DiscoveryFilter;
use dsc_lib::DscManager;
use dsc_lib::dscresources::dscresource::{ResourceCapability, get_diff};
use dsc_lib::dscerror::DscError;
use dsc_lib::resources::{invoke_result::{DeleteResultKind, GetResult, ResourceGetResponse, SetResult, ResourceSetResponse}, resource_invoke::ResourceInvoke};
use dsc_lib::types::{FullyQualifiedTypeName, ResourceVersionReq};
use rust_i18n::t;
use serde_json::{Map, Value};
use std::process::ExitCode;
use tracing::{debug, error, info};


pub fn get(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&GetOutputFormat>) -> Result<(), ExitCode> {
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let mut context = Context::new();
    context.properties = Some(convert_input_to_map(input)?);
    match context.complete_resource_operation(resource.get(input, &context)) {
        Ok(result) => {
            if let GetResult::Resource(response) = &result
                && format == Some(&GetOutputFormat::PassThrough) {
                    let json = match serde_json::to_string(&response.actual_state) {
                        Ok(json) => json,
                        Err(err) => {
                            error!("{}", t!("resource_command.jsonError", err = err));
                            return Err(ExitCode::from(EXIT_JSON_ERROR));
                        }
                    };
                    write_object(&json, Some(&OutputFormat::Json), false)?;
                    return Ok(());
                }

            // convert to json
            let json = match serde_json::to_string(&result) {
                Ok(json) => json,
                Err(err) => {
                    error!("{}", t!("resource_command.jsonError", err = err));
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            let format = match format {
                Some(&GetOutputFormat::PrettyJson) => Some(&OutputFormat::PrettyJson),
                Some(&GetOutputFormat::Yaml) => Some(&OutputFormat::Yaml),
                None => None,
                _ => Some(&OutputFormat::Json),
            };
            write_object(&json, format, false)?;
        }
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn get_all(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, format: Option<&GetOutputFormat>) -> Result<(), ExitCode> {
    let input = String::new();
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |r| r.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let mut context = Context::new();
    context.properties = Some(convert_input_to_map(&input)?);
    let export_result = match context.complete_resource_operation(resource.export(&input, &context)) {
        Ok(export) => { export }
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    };

    if format == Some(&GetOutputFormat::JsonArray) {
        let json = match serde_json::to_string(&export_result.actual_state) {
            Ok(json) => json,
            Err(err) => {
                error!("{}", t!("resource_command.jsonError", err = err));
                return Err(ExitCode::from(EXIT_JSON_ERROR));
            }
        };
        write_object(&json, Some(&OutputFormat::Json), false)?;
        return Ok(());
    }

    let mut include_separator = false;
    for instance in export_result.actual_state
    {
        let get_result = GetResult::Resource(ResourceGetResponse {
            actual_state: instance.clone(),
        });

        let json = match serde_json::to_string(&get_result) {
            Ok(json) => json,
            Err(err) => {
                error!("{}", t!("resource_command.jsonError", err = err));
                return Err(ExitCode::from(EXIT_JSON_ERROR));
            }
        };
        let format = match format {
            Some(&GetOutputFormat::PrettyJson) => Some(&OutputFormat::PrettyJson),
            Some(&GetOutputFormat::Yaml) => Some(&OutputFormat::Yaml),
            None => None,
            _ => Some(&OutputFormat::Json),
        };
        write_object(&json, format, include_separator)?;
        include_separator = true;
    }
    Ok(())
}

pub fn set(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, what_if: bool) -> Result<(), ExitCode> {
    if input.is_empty() {
        error!("{}", t!("resource_command.setInputEmpty"));
        return Err(ExitCode::from(EXIT_INVALID_ARGS));
    }

    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let execution_kind = if what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual };

    let exist = match serde_json::from_str::<Value>(input) {
        Ok(v) => {
            if let Some(exist_value) = v.get("_exist") {
                !matches!(exist_value, Value::Bool(false))
            } else {
                true
            }
        },
        Err(_) => true,
    };

    let mut context = Context::new();
    context.properties = Some(convert_input_to_map(input)?);
    if !exist && resource.has_resource_capability(&ResourceCapability::Delete) && !resource.has_resource_capability(&ResourceCapability::SetHandlesExist) {
        debug!("{}", t!("resource_command.routingToDelete"));

        // Always read real current state for previews/results.
        context.execution_type = ExecutionKind::Actual;
        let before_state = match resource.get(input, &context) {
            Ok(GetResult::Resource(response)) => response.actual_state,
            Ok(_) => unreachable!(),
            Err(err) => {
                error!("{err}");
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
        };

        // Execute delete with the requested execution kind and use its returned result for WhatIf.
        context.execution_type = execution_kind;
        let delete_result_kind = match context.complete_resource_operation(resource.delete(input, &context)) {
            Ok(result) => result,
            Err(err) => {
                error!("{err}");
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
        };

        match delete_result_kind {
            DeleteResultKind::ResourceActual => {
                // After an actual delete, re-read state and compute diff.
                context.execution_type = ExecutionKind::Actual;
                let after_state = match resource.get(input, &context) {
                    Ok(GetResult::Resource(response)) => response.actual_state,
                    Ok(_) => unreachable!(),
                    Err(err) => {
                        error!("{err}");
                        return Err(ExitCode::from(EXIT_DSC_ERROR));
                    }
                };

                let diff = get_diff(&before_state, &after_state);
                let result = SetResult::Resource(ResourceSetResponse {
                    before_state,
                    after_state,
                    changed_properties: Some(diff),
                });

                let json = match serde_json::to_string(&result) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("{}", t!("resource_command.jsonError", err = err));
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
            }
            DeleteResultKind::ResourceWhatIf(delete_result) => {
                let json = match serde_json::to_string(&delete_result) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("{}", t!("resource_command.jsonError", err = err));
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
            }
            DeleteResultKind::SyntheticWhatIf(_) => {
                info!("{} {}", resource.type_name(), t!("resource_command.syntheticWhatIf"));
            }
        }

        return Ok(());
    }

    context.execution_type = execution_kind;
    match context.complete_resource_operation(resource.set(input, true, &context)) {
        Ok(result) => {
            // convert to json
            let json = match serde_json::to_string(&result) {
                Ok(json) => json,
                Err(err) => {
                    error!("{}", t!("resource_command.jsonError", err = err));
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            write_object(&json, format, false)?;
        }
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn test(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>) -> Result<(), ExitCode> {
    if input.is_empty() {
        error!("{}", t!("resource_command.testInputEmpty"));
        return Err(ExitCode::from(EXIT_INVALID_ARGS));
    }

    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let mut context = Context::new();
    context.properties = Some(convert_input_to_map(input)?);
    match context.complete_resource_operation(resource.test(input, &context)) {
        Ok(result) => {
            // convert to json
            let json = match serde_json::to_string(&result) {
                Ok(json) => json,
                Err(err) => {
                    error!("JSON: {err}");
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            write_object(&json, format, false)?;
        }
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn delete(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, what_if: bool) -> Result<(), ExitCode> {
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let execution_kind = if what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual };

    let mut context = Context::new();
    context.execution_type = execution_kind;
    context.properties = Some(convert_input_to_map(input)?);
    match context.complete_resource_operation(resource.delete(input, &context)) {
        Ok(result) => {
            match result {
                DeleteResultKind::ResourceActual => {
                },
                DeleteResultKind::ResourceWhatIf(delete_result) => {
                    match serde_json::to_string(&delete_result) {
                        Ok(json) => write_object(&json, format, false)?,
                        Err(err) => {
                            error!("JSON: {err}");
                            return Err(ExitCode::from(EXIT_JSON_ERROR));
                        }
                    }
                },
                DeleteResultKind::SyntheticWhatIf(_) => {
                    info!("{} {}", resource.type_name(), t!("resource_command.syntheticWhatIf"));
                }
            }
        },
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn schema(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, format: Option<&OutputFormat>) -> Result<(), ExitCode> {
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let context = Context::new();
    match context.complete_resource_operation(resource.schema(&context)) {
        Ok(json) => {
            // verify is json
            match serde_json::from_str::<serde_json::Value>(json.as_str()) {
                Ok(_) => (),
                Err(err) => {
                    error!("{err}");
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            }
            write_object(&json, format, false)?;
        }
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn export(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>) -> Result<(), ExitCode> {
    let Some(dsc_resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())).to_string());
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if dsc_resource.kind() == ResourceKind::Action || dsc_resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = dsc_resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let mut conf = Configuration::new();
    let mut context = Context::new();
    context.properties = serde_json::from_str::<Value>(input)
        .ok()
        .and_then(|value| value.as_object().cloned());
    if let Err(err) = context.complete_resource_operation(add_resource_export_results_to_configuration(&*dsc_resource, &mut conf, input, &context)) {
        error!("{err}");
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let json = match serde_json::to_string(&conf) {
        Ok(json) => json,
        Err(err) => {
            error!("JSON: {err}");
            return Err(ExitCode::from(EXIT_JSON_ERROR));
        }
    };
    write_object(&json, format, false)?;
    Ok(())
}

#[must_use]
pub fn get_resource(dsc: & mut DscManager, resource: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>) -> Option<Box<dyn ResourceInvoke>> {
    //TODO: add dynamically generated resource to dsc
    dsc.find_resource(&DiscoveryFilter::new(resource, version.cloned(), None)).unwrap_or(None)
}

fn convert_input_to_map(input: &str) -> Result<Map<String, Value>, ExitCode> {
    if input.is_empty() {
        return Ok(Map::new());
    }

    match serde_json::from_str::<Map<String, Value>>(input) {
        Ok(map) => Ok(map),
        Err(err) => {
            error!("{}", t!("resource_command.invalidPropertiesJson", err = err));
            Err(ExitCode::from(EXIT_JSON_ERROR))
        }
    }
}
