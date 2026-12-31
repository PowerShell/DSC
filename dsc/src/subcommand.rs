// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::args::{ConfigSubCommand, SchemaType, ActionSubCommand, ExtensionSubCommand, FunctionSubCommand, GetOutputFormat, ListOutputFormat, OutputFormat, ResourceSubCommand};
use crate::resolve::{get_contents, Include};
use crate::resource_command::{get_resource, self};
use crate::tablewriter::Table;
use crate::util::{current_dsc_version, get_input, get_schema, in_desired_state, set_dscconfigroot, write_object, DSC_CONFIG_ROOT, EXIT_DSC_ASSERTION_FAILED, EXIT_DSC_ERROR, EXIT_INVALID_ARGS, EXIT_INVALID_INPUT, EXIT_JSON_ERROR, EXIT_VALIDATION_FAILED};
use dsc_lib::actions::action_manifest::SupportedOperation;
use dsc_lib::dscresources::{command_resource::DSC_CONFIG_WHAT_IF, dscresource::ResourceCapability};
use dsc_lib::types::{FullyQualifiedTypeName, ResourceVersionReq, TypeNameFilter};
use dsc_lib::{configure::{config_doc::{Configuration, DataType, ExecutionKind, Resource},
    config_result::ResourceGetResult, parameters::import_parameters, Configurator, context::Context, validate_configuration_document_with_diagnostics},
    discovery::discovery_trait::{DiscoveryFilter, DiscoveryKind},
    discovery::command_discovery::ImportedManifest,
    dscerror::DscError,
    DscManager,
    dscresources::dscresource::validate_properties,
    extensions::dscextension::Capability as ExtensionCapability,
    functions::{FunctionCategory, FunctionDispatcher},
    progress::ProgressFormat,
    resources::invoke_result::{TestResult, ValidateResult, ResolveResult},
    util::convert_wildcard_to_regex,
};
use regex::RegexBuilder;
use rust_i18n::t;
use std::process::ExitCode;
use std::{
    collections::HashMap,
    io::{self, IsTerminal},
    path::Path
};
use tracing::{debug, error, trace};

pub fn config_get(configurator: &mut Configurator, format: Option<&OutputFormat>, as_group: &bool) -> Result<(), ExitCode> {
    match configurator.invoke_get() {
        Ok(result) => {
            if *as_group {
                let json = match serde_json::to_string(&(result.results)) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON Error: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
            }
            else {
                let json = match serde_json::to_string(&result) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON Error: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
                if result.had_errors {
                    return Err(ExitCode::from(EXIT_DSC_ERROR));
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

pub fn config_set(configurator: &mut Configurator, format: Option<&OutputFormat>, as_group: &bool) -> Result<(), ExitCode> {
    match configurator.invoke_set(false) {
        Ok(result) => {
            if *as_group {
                let json = match serde_json::to_string(&(result.results)) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON Error: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
            }
            else {
                let json = match serde_json::to_string(&result) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON Error: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
                if result.had_errors {
                    return Err(ExitCode::from(EXIT_DSC_ERROR));
                }
            }
        },
        Err(err) => {
            error!("Error: {err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

pub fn config_test(configurator: &mut Configurator, format: Option<&OutputFormat>, as_group: &bool, as_get: &bool, as_config: &bool, as_assert: &bool) -> Result<(), ExitCode> {
    match configurator.invoke_test() {
        Ok(result) => {
            if *as_group {
                let json = if *as_config {
                    let mut result_configuration = Configuration::new();
                    result_configuration.resources = Vec::new();
                    for test_result in result.results {
                        if *as_assert && !in_desired_state(&test_result) {
                            error!("{}", t!("subcommand.assertionFailed", resource_type = test_result.resource_type));
                            return Err(ExitCode::from(EXIT_DSC_ASSERTION_FAILED));
                        }
                        let properties = match test_result.result {
                            TestResult::Resource(test_response) => {
                                if test_response.actual_state.is_object() {
                                    test_response.actual_state.as_object().cloned()
                                } else {
                                    debug!("{}", t!("subcommand.actualStateNotObject"));
                                    None
                                }
                            },
                            TestResult::Group(_) => {
                                // not expected
                                debug!("{}", t!("subcommand.unexpectedTestResult"));
                                None
                            }
                        };
                        let resource = Resource {
                            name: test_result.name,
                            resource_type: test_result.resource_type,
                            properties,
                            ..Default::default()
                        };
                        result_configuration.resources.push(resource);
                    }
                    match serde_json::to_string(&result_configuration) {
                        Ok(json) => json,
                        Err(err) => {
                            error!("JSON: {err}");
                            return Err(ExitCode::from(EXIT_JSON_ERROR));
                        }
                    }
                }
                else if *as_get {
                    let mut group_result = Vec::<ResourceGetResult>::new();
                    for test_result in result.results {
                        if *as_assert && !in_desired_state(&test_result) {
                            error!("{}", t!("subcommand.assertionFailed", resource_type = test_result.resource_type));
                            return Err(ExitCode::from(EXIT_DSC_ASSERTION_FAILED));
                        }
                        group_result.push(test_result.into());
                    }
                    match serde_json::to_string(&group_result) {
                        Ok(json) => json,
                        Err(err) => {
                            error!("JSON: {err}");
                            return Err(ExitCode::from(EXIT_JSON_ERROR));
                        }
                    }
                }
                else {
                    if *as_assert {
                        for test_result in &result.results {
                            if !in_desired_state(test_result) {
                                error!("{}", t!("subcommand.assertionFailed", resource_type = test_result.resource_type));
                                return Err(ExitCode::from(EXIT_DSC_ASSERTION_FAILED));
                            }
                        }
                    }
                    match serde_json::to_string(&(result.results)) {
                        Ok(json) => json,
                        Err(err) => {
                            error!("JSON: {err}");
                            return Err(ExitCode::from(EXIT_JSON_ERROR));
                        }
                    }
                };
                write_object(&json, format, false)?;
            }
            else {
                let json = match serde_json::to_string(&result) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                write_object(&json, format, false)?;
                if result.had_errors {
                    return Err(ExitCode::from(EXIT_DSC_ERROR));
                }
            }
        },
        Err(err) => {
            error!("{err}");
            let exit_code = config_test_exit_code(&err);
            return Err(ExitCode::from(exit_code));
        }
    }
    Ok(())
}

fn config_test_exit_code(error: &DscError) -> u8 {
    match error {
        DscError::Schema(_) => EXIT_VALIDATION_FAILED,
        _ => EXIT_DSC_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::{config_test_exit_code, DscError, EXIT_DSC_ERROR, EXIT_VALIDATION_FAILED};

    #[test]
    fn schema_errors_use_validation_failed_exit_code() {
        assert_eq!(config_test_exit_code(&DscError::Schema("invalid value".to_string())), EXIT_VALIDATION_FAILED);
    }

    #[test]
    fn other_errors_keep_dsc_error_exit_code() {
        assert_eq!(config_test_exit_code(&DscError::Operation("failed".to_string())), EXIT_DSC_ERROR);
    }
}

pub fn config_export(configurator: &mut Configurator, format: Option<&OutputFormat>) -> Result<(), ExitCode> {
    match configurator.invoke_export() {
        Ok(result) => {
            let json = match serde_json::to_string(&result.result) {
                Ok(json) => json,
                Err(err) => {
                    error!("JSON: {err}");
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            write_object(&json, format, false)?;
            if result.had_errors {

                for msg in result.messages
                {
                    error!("{:?} {} {}", msg.level, t!("subcommand.message"), msg.message);
                };

                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
        },
        Err(err) => {
            error!("{err}");
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    }
    Ok(())
}

fn initialize_config_root(path: Option<&String>) -> Result<Option<String>, ExitCode> {
    // code that calls this pass in either None, Some("-"), or Some(path)
    // in the case of `-` we treat it as None, but need to pass it back as subsequent processing needs to handle it
    let use_stdin = if let Some(specified_path) = path {
        if specified_path != "-" {
            return Ok(Some(set_dscconfigroot(specified_path)?));
        }

        true
    } else {
        false
    };

    if std::env::var(DSC_CONFIG_ROOT).is_ok() {
        let config_root = std::env::var(DSC_CONFIG_ROOT).unwrap_or_default();
        debug!("DSC_CONFIG_ROOT = {config_root}");
    } else {
        let current_directory = std::env::current_dir().unwrap_or_default();
        debug!("DSC_CONFIG_ROOT = {} '{current_directory:?}'", t!("subcommand.currentDirectory"));
        set_dscconfigroot(current_directory.to_str().unwrap_or_default())?;
    }

    // if the path is "-", we need to return it so later processing can handle it correctly
    if use_stdin {
        return Ok(Some("-".to_string()));
    }

    Ok(None)
}

#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
fn cli_parameters(config: &Configuration, existing: Option<&serde_json::Value>, arguments: &[String]) -> Result<serde_json::Value, String> {
    let mut values = match existing {
        Some(parameters) => import_parameters(parameters).map_err(|err| err.to_string())?,
        None => HashMap::new(),
    };
    for pair in arguments.as_chunks::<2>().0 {
        let name = &pair[0];
        let parameter = config.parameters.as_ref().and_then(|parameters| parameters.get(name))
            .ok_or_else(|| t!("subcommand.cliParameterNotDefined", name = name).to_string())?;
        let value = match parameter.parameter_type {
            DataType::String => serde_json::Value::String(pair[1].clone()),
            DataType::Int => pair[1].parse::<i64>().map(serde_json::Value::from)
                .map_err(|_| t!("subcommand.cliParameterInvalidType", name = name, datatype = "int").to_string())?,
            DataType::Bool => pair[1].parse::<bool>().map(serde_json::Value::from)
                .map_err(|_| t!("subcommand.cliParameterInvalidType", name = name, datatype = "bool").to_string())?,
            DataType::Array => serde_json::Value::Array(pair[1].split(',').map(|value| serde_json::Value::String(value.to_string())).collect()),
            DataType::Object | DataType::SecureString | DataType::SecureObject => {
                return Err(t!("subcommand.cliParameterUnsupportedType", name = name, datatype = parameter.parameter_type.to_string()).to_string());
            }
        };
        values.insert(name.clone(), value);
    }
    Ok(serde_json::json!({ "parameters": crate::util::wrap_parameters(values) }))
}

pub fn config(subcommand: &ConfigSubCommand, parameter_inputs: (&Option<String>, &[String]), mounted_path: Option<&String>, as_group: &bool, as_assert: &bool, as_include: &bool, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let (parameters, parameter) = parameter_inputs;
    let (new_parameters, json_string) = match subcommand {
        ConfigSubCommand::Get { input, file, .. } |
        ConfigSubCommand::Set { input, file, .. } |
        ConfigSubCommand::Test { input, file, .. } |
        ConfigSubCommand::Validate { input, file, .. } |
        ConfigSubCommand::Resolve { input, file, .. } |
        ConfigSubCommand::Export { input, file, .. } => {
            let new_path = initialize_config_root(file.as_ref())?;
            let document = if matches!(subcommand, ConfigSubCommand::Resolve { .. }) {
                crate::util::get_static_input(input.as_ref(), new_path.as_ref())?
            } else {
                get_input(input.as_ref(), new_path.as_ref())?
            };
            if *as_include {
                let (new_parameters, config_json) = match get_contents(&document) {
                    Ok((parameters, config_json)) => (parameters, config_json),
                    Err(err) => {
                        error!("{err}");
                        return Err(ExitCode::from(EXIT_DSC_ERROR));
                    }
                };
                (new_parameters, config_json)
            } else {
                (None, document)
            }
        },
    };

    let is_resolve = matches!(subcommand, ConfigSubCommand::Resolve { .. });
    let is_what_if = match subcommand {
        ConfigSubCommand::Set { what_if: true, .. } | ConfigSubCommand::Test { what_if: true, .. } => true,
        // Only a nested configuration inherits what-if, so the variable can't turn a user's own `set` into a preview
        ConfigSubCommand::Get { .. } | ConfigSubCommand::Set { .. } | ConfigSubCommand::Test { .. } => {
            *as_group && std::env::var(DSC_CONFIG_WHAT_IF).as_deref() == Ok("1")
        },
        _ => false,
    };
    let configuration = if is_resolve && *as_include {
        Configurator::new_for_include(&json_string, current_dsc_version())
    } else if is_resolve {
        Configurator::new_for_resolve(&json_string, current_dsc_version())
    } else {
        let mut context = Context::new();
        context.dsc_version = current_dsc_version();
        if *as_include || *as_group || *as_assert {
            context.mark_inherited_inputs_sensitive();
        }
        if is_what_if {
            context.execution_type = ExecutionKind::WhatIf;
        }
        Configurator::new_with_context(&json_string, progress_format, context)
    };
    let mut configurator = match configuration {
        Ok(configurator) => configurator,
        Err(err) => {
            if matches!(err, DscError::Json(_) | DscError::Yaml(_)) {
                error!("{}", t!("subcommand.invalidConfiguration"));
            } else {
                error!("Error: {err}");
            }
            return Err(ExitCode::from(EXIT_DSC_ERROR));
        }
    };
    if is_what_if {
        configurator.context.execution_type = ExecutionKind::WhatIf;
    }

    let mut parameters: Option<serde_json::Value> = match if new_parameters.is_some() {
        &new_parameters
    } else {
        parameters
    } {
        None => {
            debug!("{}", t!("subcommand.noParameters"));
            None
        },
        Some(parameters) => {
            debug!("{}", t!("subcommand.parameters"));
            match serde_json::from_str(parameters) {
                Ok(json) => Some(json),
                Err(_) => {
                    match serde_yaml::from_str::<serde_yaml::Value>(parameters) {
                        Ok(yaml) => {
                            match serde_json::to_value(yaml) {
                                Ok(json) => Some(json),
                                Err(err) => {
                                    error!("{}: {err}", t!("subcommand.failedConvertJson"));
                                    return Err(ExitCode::from(EXIT_DSC_ERROR));
                                }
                            }
                        },
                        Err(err) => {
                            error!("{}: {err}", t!("subcommand.invalidParameters"));
                            return Err(ExitCode::from(EXIT_INVALID_INPUT));
                        }
                    }
                }
            }
        }
    };

    if !parameter.is_empty() {
        parameters = Some(match cli_parameters(configurator.get_config(), parameters.as_ref(), parameter) {
            Ok(parameters) => parameters,
            Err(err) => {
                error!("{}: {err}", t!("subcommand.failedSetParameters"));
                return Err(ExitCode::from(EXIT_INVALID_INPUT));
            }
        });
    }

    if let Some(path) = mounted_path && (!is_resolve || *as_include) {
        if !Path::new(&path).exists() {
            error!("{}: '{path}'", t!("subcommand.invalidPath"));
            return Err(ExitCode::from(EXIT_INVALID_ARGS));
        }

        // make sure path has a trailing separator if it's a drive letter
        if path.len() == 2 && path.chars().nth(1).unwrap_or(' ') == ':' {
            configurator.set_system_root(&format!("{path}\\"));
        } else {
            configurator.set_system_root(path);
        }
    }

    if let Err(err) = configurator.set_context(parameters.as_ref()) {
        error!("{}: {err}", t!("subcommand.failedSetParameters"));
        return Err(ExitCode::from(EXIT_INVALID_INPUT));
    }

    match subcommand {
        ConfigSubCommand::Get { output_format, .. } => {
            config_get(&mut configurator, output_format.as_ref(), as_group)?;
        },
        ConfigSubCommand::Set { output_format, .. } => {
            config_set(&mut configurator, output_format.as_ref(), as_group)?;
        },
        ConfigSubCommand::Test { output_format, as_get, as_config, .. } => {
            config_test(&mut configurator, output_format.as_ref(), as_group, as_get, as_config, as_assert)?;
        },
        ConfigSubCommand::Validate { input, file, output_format} => {
            let mut result = ValidateResult {
                valid: true,
                reason: None,
            };
            if *as_include {
                let new_path = initialize_config_root(file.as_ref())?;
                let input = get_input(input.as_ref(), new_path.as_ref())?;
                match serde_json::from_str::<Include>(&input) {
                    Ok(_) => {
                        // valid, so do nothing
                    },
                    Err(_) => {
                        error!("{}", t!("subcommand.invalidInclude"));
                        result.valid = false;
                    }
                }
            } else {
                match validate_config(configurator.get_config(), progress_format, *as_group || *as_assert) {
                    Ok(()) => {
                        // valid, so do nothing
                    },
                    Err(err) => {
                        error!("{err}");
                        result.valid = false;
                    }
                }
            }

            let Ok(json) = serde_json::to_string(&result) else {
                error!("{}", t!("subcommand.failedSerialize"));
                return Err(ExitCode::from(EXIT_JSON_ERROR));
            };

            write_object(&json, output_format.as_ref(), false)?;
        },
        ConfigSubCommand::Export { output_format, .. } => {
            config_export(&mut configurator, output_format.as_ref())?;
        },
        ConfigSubCommand::Resolve { output_format, preserve_properties, .. } => {
            if !*as_include {
                let base = std::env::var(DSC_CONFIG_ROOT).map_err(|err| {
                    error!("{err}");
                    ExitCode::from(EXIT_DSC_ERROR)
                })?;
                let configuration = configurator.resolve(Path::new(&base), preserve_properties).map_err(|err| {
                    error!("{err}");
                    ExitCode::from(EXIT_DSC_ERROR)
                })?;
                let json = serde_json::to_string(&configuration).map_err(|err| {
                    error!("{err}");
                    ExitCode::from(EXIT_JSON_ERROR)
                })?;
                return write_object(&json, output_format.as_ref(), false);
            }
            let configuration = match serde_json::from_str(&json_string) {
                Ok(json) => json,
                Err(err) => {
                    error!("{}: {err}", t!("subcommand.invalidConfiguration"));
                    return Err(ExitCode::from(EXIT_DSC_ERROR));
                }
            };
            // get the parameters out of the configurator
            let parameters_hashmap = if configurator.context.parameters().is_empty() {
                None
            } else {
                let mut parameters: HashMap<String, serde_json::Value> = HashMap::new();
                for (key, value) in configurator.context.parameters() {
                    parameters.insert(key.clone(), value.0.clone());
                }
                Some(parameters)
            };
            let resolve_result = ResolveResult {
                configuration,
                parameters: parameters_hashmap,
            };
            let json_string = match serde_json::to_string(&resolve_result) {
                Ok(json) => json,
                Err(err) => {
                    error!("{}: {err}", t!("subcommand.failedSerializeResolve"));
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            write_object(&json_string, output_format.as_ref(), false)?;
        },
    }
    Ok(())
}

/// Validate configuration.
///
/// # Arguments
///
/// * `config` - The configuration to validate.
///
/// # Returns
///
/// Nothing on success.
///
/// # Errors
///
/// * `DscError` - The error that occurred.
pub fn validate_config(config: &Configuration, progress_format: ProgressFormat, inherited_sensitive: bool) -> Result<(), DscError> {
    // first validate against the config schema
    debug!("{}", t!("subcommand.validatingConfiguration"));
    let schema = serde_json::to_value(get_schema(SchemaType::Configuration))?;
    let config_value = serde_json::to_value(config)?;
    validate_configuration_document_with_diagnostics(&schema, &config_value, inherited_sensitive)?;
    let mut dsc = DscManager::new();

    // then validate each resource
    let Some(resources) = config_value["resources"].as_array() else {
        return Err(DscError::Validation(t!("subcommand.noResources").to_string()));
    };

    // discover the resources
    let mut resource_types = Vec::<DiscoveryFilter>::new();
    for resource_block in resources {
        let Some(type_name) = resource_block["type"].as_str() else {
            return Err(DscError::Validation(t!("subcommand.resourceTypeNotSpecified").to_string()));
        };
        let type_name = &FullyQualifiedTypeName::parse(type_name)?;
        let require_version = resource_block["requireVersion"]
            .as_str()
            .map(ResourceVersionReq::parse)
            .transpose()?;
        resource_types.push(DiscoveryFilter::new(type_name, require_version, None));
    }
    dsc.find_resources(&resource_types, progress_format)?;

    for resource_block in resources {
        let Some(type_name) = resource_block["type"].as_str() else {
            return Err(DscError::Validation(t!("subcommand.resourceTypeNotSpecified").to_string()));
        };
        let type_name = &FullyQualifiedTypeName::parse(type_name)?;
        let require_version = resource_block["requireVersion"]
            .as_str()
            .map(ResourceVersionReq::parse)
            .transpose()?;

        let name = resource_block["name"].as_str().unwrap_or_default();
        let trimmed_name = name.trim_start();
        let display_name = if inherited_sensitive || (trimmed_name.starts_with('[') && !trimmed_name.starts_with("[[")) {
            dsc_lib::configure::parameters::SECURE_VALUE_REDACTED
        } else {
            name
        };
        trace!("{} '{}'", t!("subcommand.validatingResource"), display_name);

        // get the actual resource
        let Some(resource) = get_resource(&mut dsc, type_name, require_version.as_ref()) else {
            return Err(DscError::Validation(format!("{}: '{type_name}'", t!("subcommand.resourceNotFound"))));
        };

        let mut context = Context::new();
        if inherited_sensitive {
            context.mark_inherited_inputs_sensitive();
        }
        context.classify_configuration_inputs(config);
        context.restrict_resource_reuse(
            config.directives.as_ref().and_then(|directives| directives.reuse_resources),
            resource_block["directives"]["reuseResource"].as_bool(),
        );
        context.complete_resource_operation(validate_properties(&*resource, &resource_block["properties"], &context))?;
    }

    Ok(())
}

pub fn action(subcommand: &ActionSubCommand, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let mut dsc = DscManager::new();

    match subcommand {
        ActionSubCommand::List { action_name, output_format } => {
            list_actions(&mut dsc, action_name, output_format.as_ref(), progress_format)?;
        },
    }
    Ok(())
}

pub fn extension(subcommand: &ExtensionSubCommand, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let mut dsc = DscManager::new();

    match subcommand {
        ExtensionSubCommand::List{extension_name, output_format} => {
            list_extensions(&mut dsc, extension_name, output_format.as_ref(), progress_format)?;
        },
    }
    Ok(())
}

pub fn function(subcommand: &FunctionSubCommand) -> Result<(), ExitCode> {
    let functions = FunctionDispatcher::new();
    match subcommand {
        FunctionSubCommand::List { function_name, category, description, output_format } => {
            list_functions(&functions, function_name.as_ref(), category, description.as_ref(), output_format.as_ref())?;
        },
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
pub fn resource(subcommand: &ResourceSubCommand, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let mut dsc = DscManager::new();

    match subcommand {
        ResourceSubCommand::List { resource_name, adapter_name, description, tags, output_format } => {
            list_resources(&mut dsc, resource_name, adapter_name.as_ref(), description.as_ref(), tags.as_ref(), output_format.as_ref(), progress_format)?;
        },
        ResourceSubCommand::Schema { resource, required_version: version, output_format } => {
            resource_command::schema(&mut dsc, resource, version.as_ref(), output_format.as_ref(), progress_format)?;
        },
        ResourceSubCommand::Export { resource, required_version: version, input, file, output_format } => {
            if let Err(err) = dsc.find_resources(&[DiscoveryFilter::new(resource, version.clone(), None)], progress_format) {
                error!("{}: {err}", t!("subcommand.failedDiscoverResource"));
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
            let parsed_input = get_input(input.as_ref(), file.as_ref())?;
            resource_command::export(&mut dsc, resource, version.as_ref(), &parsed_input, output_format.as_ref(), progress_format)?;
        },
        ResourceSubCommand::Get { resource, required_version: version, input, file: path, all, output_format } => {
            if let Err(err) = dsc.find_resources(&[DiscoveryFilter::new(resource, version.clone(), None)], progress_format) {
                error!("{}: {err}", t!("subcommand.failedDiscoverResource"));
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
            if *all {
                resource_command::get_all(&mut dsc, resource, version.as_ref(), output_format.as_ref(), progress_format)?;
            }
            else {
                if *output_format == Some(GetOutputFormat::JsonArray) {
                    error!("{}", t!("subcommand.jsonArrayNotSupported"));
                    return Err(ExitCode::from(EXIT_INVALID_ARGS));
                }
                let parsed_input = get_input(input.as_ref(), path.as_ref())?;
                resource_command::get(&mut dsc, resource, version.as_ref(), &parsed_input, output_format.as_ref(), progress_format)?;
            }
        },
        ResourceSubCommand::Set { resource, required_version: version, input, file: path, output_format, what_if } => {
            dsc.set_execution_type(if *what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual });
            if let Err(err) = dsc.find_resources(&[DiscoveryFilter::new(resource, version.clone(), None)], progress_format) {
                error!("{}: {err}", t!("subcommand.failedDiscoverResource"));
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
            let parsed_input = get_input(input.as_ref(), path.as_ref())?;
            resource_command::set(&mut dsc, resource, version.as_ref(), &parsed_input, output_format.as_ref(), *what_if, progress_format)?;
        },
        ResourceSubCommand::Test { resource, required_version: version, input, file: path, output_format } => {
            if let Err(err) = dsc.find_resources(&[DiscoveryFilter::new(resource, version.clone(), None)], progress_format) {
                error!("{}: {err}", t!("subcommand.failedDiscoverResource"));
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
            let parsed_input = get_input(input.as_ref(), path.as_ref())?;
            resource_command::test(&mut dsc, resource, version.as_ref(), &parsed_input, output_format.as_ref(), progress_format)?;
        },
        ResourceSubCommand::Delete { resource, required_version: version, input, file: path, output_format, what_if } => {
            dsc.set_execution_type(if *what_if { ExecutionKind::WhatIf } else { ExecutionKind::Actual });
            if let Err(err) = dsc.find_resources(&[DiscoveryFilter::new(resource, version.clone(), None)], progress_format) {
                error!("{}: {err}", t!("subcommand.failedDiscoverResource"));
                return Err(ExitCode::from(EXIT_DSC_ERROR));
            }
            let parsed_input = get_input(input.as_ref(), path.as_ref())?;
            resource_command::delete(&mut dsc, resource, version.as_ref(), &parsed_input, output_format.as_ref(), *what_if, progress_format)?;
        },
    }
    Ok(())
}

/// Indicates whether to emit a table based on the output format and whether stdout is a terminal.
fn should_write_table(format: Option<&ListOutputFormat>) -> bool {
    if matches!(format, Some(ListOutputFormat::TableNoTruncate)) {
        // write as table if user specified the table format
        true
    } else {
        // write as table if format is not specified and interactive
        format.is_none() && io::stdout().is_terminal()
    }
}

fn list_actions(dsc: &mut DscManager, action_name: &TypeNameFilter, format: Option<&ListOutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let write_table = should_write_table(format);

    let mut table = Table::new(&[
        t!("subcommand.tableHeader_type").to_string().as_ref(),
        t!("subcommand.tableHeader_version").to_string().as_ref(),
        t!("subcommand.tableHeader_action_operations").to_string().as_ref(),
        t!("subcommand.tableHeader_action_hasInput").to_string().as_ref(),
        t!("subcommand.tableHeader_action_hasOutput").to_string().as_ref(),
        t!("subcommand.tableHeader_action_requireSecurityContext").to_string().as_ref(),
        t!("subcommand.tableHeader_description").to_string().as_ref(),
    ]);

    let mut include_separator = false;
    let operation_types = [
        (SupportedOperation::Get, "g"),
        (SupportedOperation::Set, "s"),
        (SupportedOperation::Test, "t"),
        (SupportedOperation::Export, "e"),
    ];

    for manifest_resource in dsc.list_available(&DiscoveryKind::Action, action_name, None, progress_format) {
        if let ImportedManifest::Action(action) = manifest_resource {
            let mut operations_supported = "-".repeat(operation_types.len());
            if let Some(supported_operations) = &action.manifest.supported_operations {
                for (i, (operation, letter)) in operation_types.iter().enumerate() {
                    if supported_operations.contains(operation) {
                        operations_supported.replace_range(i..=i, letter);
                    }
                }
            } else {
                // if not specified, default is only `set` is supported
                operations_supported = "-s--".to_string();
            }

            let has_input = if action.invoke.input_schema.is_some() {
                t!("subcommand.yes")
            } else {
                t!("subcommand.no")
            };
            let has_output = if action.invoke.output_schema.is_some() {
                t!("subcommand.yes")
            } else {
                t!("subcommand.no")
            };

            let require_security_context = match &action.invoke.require_security_context {
                Some(security_context) => security_context.to_string(),
                None => t!("subcommand.none").to_string(),
            };

            if write_table {
                table.add_row(vec![
                    action.type_name.to_string(),
                    action.version.to_string(),
                    operations_supported.to_string(),
                    has_input.to_string(),
                    has_output.to_string(),
                    require_security_context,
                    action.description.unwrap_or_default()
                ]);
            }
            else {
                // convert to json
                let json = match serde_json::to_string(&action) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                let format = match format {
                    Some(ListOutputFormat::Json) => Some(OutputFormat::Json),
                    Some(ListOutputFormat::PrettyJson) => Some(OutputFormat::PrettyJson),
                    Some(ListOutputFormat::Yaml) => Some(OutputFormat::Yaml),
                    _ => None,
                };
                write_object(&json, format.as_ref(), include_separator)?;
                include_separator = true;
                // insert newline separating instances if writing to console
                if io::stdout().is_terminal() { println!(); }            }
        }
    }

    if write_table {
        let truncate = format != Some(&ListOutputFormat::TableNoTruncate);
        table.print(truncate);
    }
    Ok(())
}

fn list_extensions(dsc: &mut DscManager, extension_name: &TypeNameFilter, format: Option<&ListOutputFormat>, progress_format: ProgressFormat) -> Result<(), ExitCode> {
    let write_table = should_write_table(format);

    let mut table = Table::new(&[
        t!("subcommand.tableHeader_type").to_string().as_ref(),
        t!("subcommand.tableHeader_version").to_string().as_ref(),
        t!("subcommand.tableHeader_capabilities").to_string().as_ref(),
        t!("subcommand.tableHeader_description").to_string().as_ref(),
    ]);

    let mut include_separator = false;

    for manifest_resource in dsc.list_available(&DiscoveryKind::Extension, extension_name, None, progress_format) {
        if let ImportedManifest::Extension(extension) = manifest_resource {
            let capability_types = [
                (ExtensionCapability::Discover, "d"),
                (ExtensionCapability::Secret, "s"),
                (ExtensionCapability::Import, "i"),
                (ExtensionCapability::Install, "n"),
            ];
            let mut capabilities = "-".repeat(capability_types.len());

            for (i, (capability, letter)) in capability_types.iter().enumerate() {
                if extension.capabilities.contains(capability) {
                    capabilities.replace_range(i..=i, letter);
                }
            }

            if write_table {
                table.add_row(vec![
                    extension.type_name.to_string(),
                    extension.version.to_string(),
                    capabilities,
                    extension.description.unwrap_or_default()
                ]);
            }
            else {
                // convert to json
                let json = match serde_json::to_string(&extension) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                let format = match format {
                    Some(ListOutputFormat::Json) => Some(OutputFormat::Json),
                    Some(ListOutputFormat::PrettyJson) => Some(OutputFormat::PrettyJson),
                    Some(ListOutputFormat::Yaml) => Some(OutputFormat::Yaml),
                    _ => None,
                };
                write_object(&json, format.as_ref(), include_separator)?;
                include_separator = true;
                // insert newline separating instances if writing to console
                if io::stdout().is_terminal() { println!(); }
            }
        }
    }

    if write_table {
        let truncate = format != Some(&ListOutputFormat::TableNoTruncate);
        table.print(truncate);
    }
    Ok(())
}

fn list_functions(functions: &FunctionDispatcher, function_name: Option<&String>, category: &[FunctionCategory], description: Option<&String>, output_format: Option<&ListOutputFormat>) -> Result<(), ExitCode> {
    let write_table = should_write_table(output_format);
    let mut table = Table::new(&[
        t!("subcommand.tableHeader_functionCategory").to_string().as_ref(),
        t!("subcommand.tableHeader_functionName").to_string().as_ref(),
        t!("subcommand.tableHeader_requiresRuntime").to_string().as_ref(),
        t!("subcommand.tableHeader_syntax").to_string().as_ref(),
        t!("subcommand.tableHeader_description").to_string().as_ref(),
    ]);

    let mut include_separator = false;
    let asterisks = String::from("*");
    let name = function_name.unwrap_or(&asterisks);
    let regex_str = convert_wildcard_to_regex(name);
    let mut regex_builder = RegexBuilder::new(&regex_str);
    regex_builder.case_insensitive(true);
    let Ok(regex) = regex_builder.build() else {
        error!("{}: {}", t!("subcommand.invalidFunctionFilter"), regex_str);
        return Err(ExitCode::from(EXIT_INVALID_ARGS));
    };

    let description_regex = if let Some(description) = description {
        let regex_str = convert_wildcard_to_regex(description);
        // strip the `^` and `$` anchors so the filter searches within the description text
        let regex_str = &regex_str[1..regex_str.len() - 1];
        let mut regex_builder = RegexBuilder::new(regex_str);
        regex_builder.case_insensitive(true);
        match regex_builder.build() {
            Ok(description_regex) => Some(description_regex),
            Err(_) => {
                error!("{}: {}", t!("subcommand.invalidFunctionDescriptionFilter"), regex_str);
                return Err(ExitCode::from(EXIT_INVALID_ARGS));
            }
        }
    } else {
        None
    };

    let mut functions_list = functions.list();
    functions_list.sort();
    for function in functions_list {
        if !regex.is_match(&function.name) {
            continue;
        }

        // all specified categories must be present on the function (AND filter)
        if !category.iter().all(|c| function.category.contains(c)) {
            continue;
        }

        if let Some(ref description_regex) = description_regex
            && !description_regex.is_match(&function.description) {
            continue;
        }

        if write_table {
            table.add_row(vec![
                function.category.iter().map(std::string::ToString::to_string).collect::<Vec<String>>().join(", "),
                function.name,
                function.requires_runtime.to_string(),
                function.syntax,
                function.description
            ]);
        }
        else {
            let json = match serde_json::to_string(&function) {
                Ok(json) => json,
                Err(err) => {
                    error!("JSON: {err}");
                    return Err(ExitCode::from(EXIT_JSON_ERROR));
                }
            };
            let format = match output_format {
                Some(ListOutputFormat::Json) => Some(OutputFormat::Json),
                Some(ListOutputFormat::PrettyJson) => Some(OutputFormat::PrettyJson),
                Some(ListOutputFormat::Yaml) => Some(OutputFormat::Yaml),
                _ => None,
            };
            write_object(&json, format.as_ref(), include_separator)?;
            include_separator = true;
            // insert newline separating instances if writing to console
            if io::stdout().is_terminal() { println!(); }
        }
    }

    if write_table {
        let truncate = output_format != Some(&ListOutputFormat::TableNoTruncate);
        table.print(truncate);
    }
    Ok(())
}

pub fn list_resources(
    dsc: &mut DscManager,
    resource_name: &TypeNameFilter,
    adapter_name: Option<&TypeNameFilter>,
    description: Option<&String>,
    tags: Option<&Vec<String>>,
    format: Option<&ListOutputFormat>,
    progress_format: ProgressFormat
) -> Result<(), ExitCode> {
    let mut write_table = false;
    let mut table = Table::new(&[
        t!("subcommand.tableHeader_type").to_string().as_ref(),
        t!("subcommand.tableHeader_kind").to_string().as_ref(),
        t!("subcommand.tableHeader_version").to_string().as_ref(),
        t!("subcommand.tableHeader_capabilities").to_string().as_ref(),
        t!("subcommand.tableHeader_adapter").to_string().as_ref(),
        t!("subcommand.tableHeader_registry").to_string().as_ref(),
        t!("subcommand.tableHeader_description").to_string().as_ref(),
    ]);
    if format == Some(&ListOutputFormat::TableNoTruncate) || (format.is_none() && io::stdout().is_terminal()) {
        // write as table if format is not specified and interactive
        write_table = true;
    }
    let mut include_separator = false;

    for manifest_resource in dsc.list_available(&DiscoveryKind::Resource, resource_name, adapter_name, progress_format) {
        if let ImportedManifest::Resource(mut resource) = manifest_resource {
            let capability_types = [
                (ResourceCapability::Get, "g"),
                (ResourceCapability::Set, "s"),
                (ResourceCapability::SetWhatIf, "w"),
                (ResourceCapability::SetHandlesExist, "x"),
                (ResourceCapability::Test, "t"),
                (ResourceCapability::Delete, "d"),
                (ResourceCapability::DeleteWhatIf, "W"),
                (ResourceCapability::Export, "e"),
                (ResourceCapability::Resolve, "r"),
            ];
            let mut capabilities = "-".repeat(capability_types.len());

            for (i, (capability, letter)) in capability_types.iter().enumerate() {
                if resource.capabilities.contains(capability) {
                    capabilities.replace_range(i..=i, letter);
                }
            }

            if description.is_some_and(|description| !resource.description.as_ref()
                .is_some_and(|value| value.to_lowercase().contains(&description.to_lowercase()))) {
                continue;
            }

            if let Some(ref manifest) = resource.manifest {
                // if tags is specified, skip if resource tags do not contain the tags
                if let Some(tags) = tags {
                    if manifest.tags.is_empty() { continue; }

                    let mut found = false;
                    for tag_to_find in tags {
                        for tag in manifest.tags.as_ref() {
                            if tag == tag_to_find {
                                found = true;
                                break;
                            }
                        }
                    }
                    if !found { continue; }
                }
            } else if let Some(config_resource) = resource.as_config_resource().map_err(|err| {
                error!("{err}");
                ExitCode::from(EXIT_DSC_ERROR)
            })? {
                if tags.is_some_and(|tags| !tags.iter().any(|tag| config_resource.manifest.tags.as_ref().iter().any(|value| value == tag))) {
                    continue;
                }
            } else if tags.is_some() {
                continue;
            }

            if write_table {
                table.add_row(vec![
                    resource.type_name.to_string(),
                    format!("{:?}", resource.kind),
                    resource.version.to_string(),
                    capabilities,
                    resource.require_adapter.unwrap_or_default().to_string(),
                    resource.registry.unwrap_or_default(),
                    resource.description.unwrap_or_default()
                ]);
            }
            else {
                if let Some(config_resource) = &mut resource.config_resource {
                    if let Some(outputs) = &mut config_resource.configuration.outputs {
                        outputs.retain(|_, output| !matches!(output.r#type, DataType::SecureString | DataType::SecureObject));
                    }
                    if let Some(parameters) = &mut config_resource.configuration.parameters {
                        for parameter in parameters.values_mut() {
                            if matches!(parameter.parameter_type, DataType::SecureString | DataType::SecureObject) {
                                parameter.default_value = None;
                                parameter.allowed_values = None;
                            }
                        }
                    }
                }
                // convert to json
                let json = match serde_json::to_string(&resource) {
                    Ok(json) => json,
                    Err(err) => {
                        error!("JSON: {err}");
                        return Err(ExitCode::from(EXIT_JSON_ERROR));
                    }
                };
                let format = match format {
                    Some(ListOutputFormat::Json) => Some(OutputFormat::Json),
                    Some(ListOutputFormat::PrettyJson) => Some(OutputFormat::PrettyJson),
                    Some(ListOutputFormat::Yaml) => Some(OutputFormat::Yaml),
                    _ => None,
                };
                write_object(&json, format.as_ref(), include_separator)?;
                include_separator = true;
                // insert newline separating instances if writing to console
                if io::stdout().is_terminal() { println!(); }
            }
        }
    }

    if write_table {
        let truncate = format != Some(&ListOutputFormat::TableNoTruncate);
        table.print(truncate);
    }
    Ok(())
}
