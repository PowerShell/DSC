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
use dsc_lib::dscresources::dscresource::{ResourceCapability, get_diff_without_logging};
use dsc_lib::dscerror::DscError;
use dsc_lib::progress::{Failure, ProgressBar, ProgressFormat};
use dsc_lib::resources::{invoke_result::{DeleteResultKind, GetResult, ResourceGetResponse, SetResult, ResourceSetResponse}, resource_invoke::ResourceInvoke};
use dsc_lib::types::{FullyQualifiedTypeName, ResourceVersionReq};
use rust_i18n::t;
use serde::Serialize;
use serde_json::{Map, Value};
use std::process::ExitCode;
use tracing::{debug, error, info};

fn create_resource_progress(
    activity: &str,
    resource_type: &FullyQualifiedTypeName,
    progress_format: ProgressFormat,
) -> Result<ProgressBar, ExitCode> {
    let mut progress = match ProgressBar::new(0, progress_format) {
        Ok(progress) => progress,
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    };
    progress.set_resource(resource_type.as_ref(), resource_type);
    progress.write_activity(activity);
    Ok(progress)
}

fn failure_from_dsc_error(err: &DscError) -> Option<Failure> {
    Some(Failure::from_error(err, i32::from(EXIT_DSC_ERROR)))
}

fn complete_resource_progress<T: Serialize>(mut progress: ProgressBar, result: Option<&T>) {
    if progress.format() == ProgressFormat::Json
        && let Some(result) = result
        && let Ok(value) = serde_json::to_value(result)
    {
        progress.set_result(&value);
    }
    progress.complete();
}

fn fail_resource_progress(mut progress: ProgressBar, err: &DscError) -> ExitCode {
    progress.write_failure(failure_from_dsc_error(err));
    error!("{err}");
    ExitCode::from(EXIT_DSC_ERROR)
}

pub fn get(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&GetOutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let properties = convert_input_to_map(input)?;
    let progress = create_resource_progress(&t!("resource_command.progressGet", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.set_resource_properties(&*resource, Some(properties));
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(resource.get(input, &context));
    context.set_resource_progress(None);
    match op_result {
        Ok(result) => {
            complete_resource_progress(progress, Some(&result));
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
        Err(err) => return Err(fail_resource_progress(progress, &err)),
    }
    Ok(())
}

pub fn get_all(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, format: Option<&GetOutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let input = String::new();
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |r| r.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let properties = convert_input_to_map(&input)?;
    let progress = create_resource_progress(&t!("resource_command.progressExport", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.set_resource_properties(&*resource, Some(properties));
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(resource.export(&input, &context));
    context.set_resource_progress(None);
    let export_result = match op_result {
        Ok(export) => {
            complete_resource_progress(progress, Some(&export));
            export
        }
        Err(err) => return Err(fail_resource_progress(progress, &err)),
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

pub fn set(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, what_if: bool, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    dsc.set_execution_type(if what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual });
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

    let properties = convert_input_to_map(input)?;
    let progress = create_resource_progress(&t!("resource_command.progressSet", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.execution_type = execution_kind;
    context.set_resource_properties(&*resource, Some(properties));
    context.set_resource_progress(Some(progress.clone()));
    if !exist && resource.has_resource_capability(&ResourceCapability::Delete) && !resource.has_resource_capability(&ResourceCapability::SetHandlesExist) {
        debug!("{}", t!("resource_command.routingToDelete"));

        let before_state = match resource.get(input, &context) {
            Ok(GetResult::Resource(response)) => response.actual_state,
            Ok(_) => unreachable!(),
            Err(err) => {
                context.set_resource_progress(None);
                return Err(fail_resource_progress(progress, &err));
            }
        };

        let delete_result = match resource.delete(input, &context) {
            Ok(delete_result) => delete_result,
            Err(err) => {
                context.set_resource_progress(None);
                return Err(fail_resource_progress(progress, &err));
            }
        };

        // A synthetic what-if removes nothing, so the state after it doesn't show the change. The
        // test that it ran compares the instance with the desired state.
        let result = if let DeleteResultKind::SyntheticWhatIf(test_result) = delete_result {
            SetResult::from_simulated_delete(test_result)
        } else {
            let after_state = match resource.get(input, &context) {
                Ok(GetResult::Resource(response)) => response.actual_state,
                Ok(_) => unreachable!(),
                Err(err) => {
                    context.set_resource_progress(None);
                    return Err(fail_resource_progress(progress, &err));
                }
            };
            let diff = get_diff_without_logging(&before_state, &after_state);
            SetResult::Resource(ResourceSetResponse {
                before_state,
                after_state,
                changed_properties: Some(diff),
            })
        };

        context.set_resource_progress(None);
        if let Err(err) = context.complete_resource_operation(Ok(())) {
            return Err(fail_resource_progress(progress, &err));
        }

        complete_resource_progress(progress, Some(&result));

        let json = match serde_json::to_string(&result) {
            Ok(json) => json,
            Err(err) => {
                error!("{}", t!("resource_command.jsonError", err = err));
                return Err(ExitCode::from(EXIT_JSON_ERROR));
            }
        };
        write_object(&json, format, false)?;
        return Ok(());
    }

    let op_result = context.complete_resource_operation(resource.set(input, true, &context));
    context.set_resource_progress(None);
    match op_result {
        Ok(result) => {
            complete_resource_progress(progress, Some(&result));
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
        Err(err) => return Err(fail_resource_progress(progress, &err)),
    }
    Ok(())
}

pub fn test(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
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

    let properties = convert_input_to_map(input)?;
    let progress = create_resource_progress(&t!("resource_command.progressTest", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.set_resource_properties(&*resource, Some(properties));
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(resource.test(input, &context));
    context.set_resource_progress(None);
    match op_result {
        Ok(result) => {
            complete_resource_progress(progress, Some(&result));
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
        Err(err) => return Err(fail_resource_progress(progress, &err)),
    }
    Ok(())
}

pub fn delete(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, what_if: bool, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    dsc.set_execution_type(if what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual });
    let Some(resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let execution_kind = if what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual };

    let properties = convert_input_to_map(input)?;
    let progress = create_resource_progress(&t!("resource_command.progressDelete", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.execution_type = execution_kind;
    context.set_resource_properties(&*resource, Some(properties));
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(resource.delete(input, &context));
    context.set_resource_progress(None);
    match op_result {
        Ok(result) => {
            complete_resource_progress(progress, Option::<&Value>::None);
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
        Err(err) => return Err(fail_resource_progress(progress, &err)),
    }
    Ok(())
}

pub fn schema(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, format: Option<&OutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let resource = dsc.find_resource_for_schema(&DiscoveryFilter::new(resource_type, version.cloned(), None), progress_format)
        .map_err(|error| {
            error!("{error}");
            ExitCode::from(EXIT_DSC_ERROR)
        })?;
    let Some(resource) = resource else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())));
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if resource.kind() == ResourceKind::Action || resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let progress = create_resource_progress(&t!("resource_command.progressSchema", resource = resource_type), resource_type, progress_format)?;
    let mut context = Context::new();
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(resource.schema(&context));
    context.set_resource_progress(None);
    match op_result {
        Ok(json) => {
            complete_resource_progress(progress, Option::<&Value>::None);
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
        Err(err) => return Err(fail_resource_progress(progress, &err)),
    }
    Ok(())
}

pub fn export(dsc: &mut DscManager, resource_type: &FullyQualifiedTypeName, version: Option<&ResourceVersionReq>, input: &str, format: Option<&OutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let Some(dsc_resource) = get_resource(dsc, resource_type, version) else {
        error!("{}", DscError::ResourceNotFound(resource_type.to_string(), version.map_or(String::new(), |v| v.to_string())).to_string());
        return Err(ExitCode::from(EXIT_DSC_RESOURCE_NOT_FOUND));
    };

    if dsc_resource.kind() == ResourceKind::Action || dsc_resource.kind() == ResourceKind::Adapter {
        error!("{}", t!("resource_command.invalidOperation", resource = dsc_resource.type_name()));
        return Err(ExitCode::from(EXIT_DSC_ERROR));
    }

    let progress = create_resource_progress(&t!("resource_command.progressExport", resource = resource_type), resource_type, progress_format)?;
    let mut conf = Configuration::new();
    let mut context = Context::new();
    context.set_resource_properties(&*dsc_resource, serde_json::from_str::<Value>(input)
        .ok()
        .and_then(|value| value.as_object().cloned()));
    context.set_resource_progress(Some(progress.clone()));
    let op_result = context.complete_resource_operation(add_resource_export_results_to_configuration(&*dsc_resource, &mut conf, input, &context));
    context.set_resource_progress(None);
    match op_result {
        Ok(export_result) => {
            complete_resource_progress(progress, Some(&export_result));
        }
        Err(err) => return Err(fail_resource_progress(progress, &err)),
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
    match dsc.find_resource(&DiscoveryFilter::new(resource, version.cloned(), None)) {
        Ok(resource) => resource,
        Err(error) => {
            error!("{error}");
            None
        },
    }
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
