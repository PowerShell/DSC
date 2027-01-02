// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::ValueEnum;
use dsc_lib_security_context::{SecurityContext, get_security_context};
use rust_i18n::t;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, env, io, path::{Path, PathBuf}, process::Stdio, sync::LazyLock};
use crate::{configure::{config_doc::{ExecutionKind, Operation, SecurityContextKind}, config_result::{ResourceGetResult, ResourceSetResult, ResourceTestResult}, context::Context, parameters::SECURE_VALUE_REDACTED, schema_cache::{SchemaVariant, cache_resource_schema, get_resource_schema}}, dscresources::resource_manifest::{ExportSchemaKind, ExportSchemaOrFiltering, SchemaArgKind}, settings::fields::ResourcePathResolvedSettings, types::ExitCodesMap, util::canonicalize_which};
use crate::dscerror::DscError;
use crate::configure::{input_diagnostic_schema, resolve::{ASSERTION, GROUP, INCLUDE}};
use crate::resources::{invoke_result::{DeleteResult, DeleteResultKind, GetResult, SetResult, TestResult, ValidateResult, ResolveResult, ExportResult, ResourceGetResponse, ResourceSetResponse, ResourceTestResponse, get_in_desired_state}, resource_invoke::process_expression_arg};
use crate::settings::global as global_settings;
use super::{
    dscresource::{get_diff_with_diagnostic_sensitivity, get_diff_without_logging, redact, redact_expression_inputs, redact_with_schemas, schema_error_message, schema_error_with_diagnostic_view, DscResource},
    resource_manifest::{
        AdapterInputKind, GetArgKind, SetDeleteArgKind, InputKind, Kind, ReturnKind, SchemaKind
    }
};
use tracing::{error, warn, info, debug, trace};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::Command};

pub const EXIT_PROCESS_TERMINATED: i32 = 0x102;

/// Set to `1` for the processes DSC starts in what-if mode.
///
/// Group and importer resources run a nested `dsc config` process for `get`, `set`, and `test`. The
/// nested process uses this variable to stay in what-if mode, at any depth and for every operation.
pub const DSC_CONFIG_WHAT_IF: &str = "DSC_CONFIG_WHAT_IF";

// Keep the process driver running between synchronous calls, including after a timeout.
static COMMAND_RUNTIME: LazyLock<io::Result<tokio::runtime::Runtime>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()
});

fn use_jsonrpc(resource: &DscResource, executable: &str, context: &Context) -> bool {
    resource.manifest.as_ref().is_some_and(|manifest| manifest.jsonrpc.is_some())
        && (executable.is_empty() || (context.reuse_resources && context.reuse_resource))
}

#[allow(clippy::too_many_arguments)]
fn invoke_native(
    resource: &DscResource, operation: &str, input: Option<&str>, context: &Context,
    returns: Option<&ReturnKind>, schema_kind: Option<&str>, executable: &str,
    fallback: impl FnOnce() -> Result<(i32, String, String), DscError>,
) -> Result<(i32, String, String), DscError> {
    invoke_native_with_diagnostics(resource, operation, input, context, returns, schema_kind, executable, false, fallback)
}

#[allow(clippy::too_many_arguments)]
fn invoke_native_with_diagnostics(
    resource: &DscResource, operation: &str, input: Option<&str>, context: &Context,
    returns: Option<&ReturnKind>, schema_kind: Option<&str>, executable: &str, redact_diagnostics: bool,
    fallback: impl FnOnce() -> Result<(i32, String, String), DscError>,
) -> Result<(i32, String, String), DscError> {
    resource.manifest.as_ref().ok_or_else(|| DscError::MissingManifest(resource.type_name.to_string()))?.validate_transport()?;
    if use_jsonrpc(resource, executable, context) {
        if let Some(result) = super::jsonrpc::invoke(resource, operation, input, schema_kind, returns, context, redact_diagnostics)? {
            return Ok(result);
        }
        if executable.is_empty() {
            return Err(super::jsonrpc::request_too_large(resource, operation, context));
        }
    }
    fallback()
}

fn resource_environment(context: &Context, env: Option<HashMap<String, String>>) -> Option<HashMap<String, String>> {
    if context.reuse_resources && context.config_root.is_none() && context.config_resource_stack.is_empty()
        && context.execution_type != ExecutionKind::WhatIf { return env; }
    let mut env = env.unwrap_or_default();
    if context.execution_type == ExecutionKind::WhatIf {
        env.insert("DSC_RESOURCE_INSTALL_FORBIDDEN".to_string(), "1".to_string());
        env.insert(DSC_CONFIG_WHAT_IF.to_string(), "1".to_string());
    }

    if !context.reuse_resources {
        env.insert("DSC_RESOURCE_REUSE_FORBIDDEN".to_string(), "1".to_string());
    }
    if let Some(root) = &context.config_root {
        env.insert("DSC_CONFIG_ROOT".to_string(), root.to_string_lossy().into_owned());
    }
    if !context.config_resource_stack.is_empty() {
        env.insert(super::config_resource::CONFIG_RESOURCE_STACK_ENV.to_string(), serde_json::json!(context.config_resource_stack).to_string());
    }
    Some(env)
}

pub(crate) fn prepare_resource_command<T>(sensitive: bool, prepare: impl FnOnce() -> Result<T, DscError>) -> Result<T, DscError> {
    if sensitive {
        crate::parser::evaluate_with_redacted_diagnostics(prepare, || {
            t!("dscresources.commandResource.sensitivePreparationFailed").to_string()
        })
    } else {
        prepare()
    }
}

pub(crate) fn parse_resource_output<T: serde::de::DeserializeOwned>(output: &str, sensitive: bool) -> Result<T, DscError> {
    serde_json::from_str(output).map_err(|error| {
        if sensitive {
            DscError::Operation(t!("dscresources.commandResource.invalidSensitiveOutput").to_string())
        } else {
            error.into()
        }
    })
}

/// Invoke the get operation on a resource
///
/// # Arguments
///
/// * `resource` - The resource
/// * `filter` - The filter to apply to the resource in JSON
/// * `target_resource` - The target resource, if applicable
///
/// # Errors
///
/// Error returned if the resource does not successfully get the current state
pub fn invoke_get(resource: &DscResource, filter: &str, context: &Context) -> Result<GetResult, DscError> {
    debug!("{}", t!("dscresources.commandResource.invokeGet", resource = &resource.type_name));
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(get) = &manifest.get else {
        return Err(DscError::NotImplemented("get".to_string()));
    };
    let command_resource = match context.target_resource.as_ref() {
        Some(target) => target,
        None => resource
    };
    validate_security_context(context.target_resource.as_ref(), &get.require_security_context, &command_resource.type_name, &Operation::Get)?;
    let filter = if filter.is_empty() && is_single_resource_adapter(resource, context) {
        let schema: Value = serde_json::from_str(&get_schema(resource, context)?)?;
        if schema.get("x-dsc-getRequired").and_then(Value::as_array).is_some() { "{}" } else { filter }
    } else {
        filter
    };
    if !filter.is_empty() {
        verify_json(resource, filter, context, ValidationKind::GetFilter)?;
    }

    info!("{}", t!("dscresources.commandResource.invokeGetUsing", resource = &resource.type_name, executable = &get.executable));
    let sensitive = get_args_are_sensitive(get.args.as_deref(), context)
        || operation_input_is_sensitive(resource, command_resource, filter, context);
    let (_exit_code, stdout, stderr) = invoke_native_with_diagnostics(resource, "get", Some(filter), context, None, None, &get.executable, sensitive, || {
        let (args, command_input) = prepare_resource_command(sensitive, || {
            let args = process_get_args(get.args.as_ref(), filter, command_resource, context)?;
            let command_input = if filter.is_empty() { CommandInput { env: None, stdin: None } }
                else { get_command_input(get.input.as_ref(), filter)? };
            Ok((args, command_input))
        })?;
        invoke_command_with_options(&get.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(),
            resource_environment(context, command_input.env), manifest.exit_codes.as_ref(), CommandInvocationOptions::redact(sensitive))
    })?;
    if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
        debug!("{}", t!("dscresources.commandResource.verifyOutputUsing", resource = &resource.type_name, executable = &get.executable));
        verify_json(resource, &stdout, context, ValidationKind::Output { sensitive })?;
    }

    let result: GetResult = if let Ok(group_response) = serde_json::from_str::<Vec<ResourceGetResult>>(&stdout) {
        GetResult::Group(group_response)
    } else {
        let result: Value = match serde_json::from_str(&stdout) {
            Ok(r) => {r},
            Err(_) if sensitive => return Err(DscError::Operation(t!("dscresources.commandResource.invalidSensitiveOutput").to_string())),
            Err(err) => {
                return Err(DscError::Operation(t!("dscresources.commandResource.failedParseJson", executable = &get.executable, stdout = stdout, stderr = stderr, err = err).to_string()))
            }
        };
        GetResult::Resource(ResourceGetResponse{
            actual_state: result,
        })
    };

    Ok(result)
}

/// Invoke the set operation on a resource
///
/// # Arguments
///
/// * `resource` - The resource
/// * `desired` - The desired state of the resource in JSON
/// * `skip_test` - If true, skip the test and directly invoke the set operation
/// * `execution_type` - Whether this is an actual set or what-if
/// * `target_resource` - The target resource, if applicable
///
/// # Errors
///
/// Error returned if the resource does not successfully set the desired state
#[allow(clippy::too_many_lines)]
pub fn invoke_set(resource: &DscResource, desired: &str, skip_test: bool, context: &Context) -> Result<SetResult, DscError> {
    debug!("{}", t!("dscresources.commandResource.invokeSet", resource = &resource.type_name));
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let operation_type: String;
    let mut is_synthetic_what_if = false;
    let command_resource = match context.target_resource.as_ref() {
        Some(target) => target,
        None => resource
    };
    let set_method = match context.execution_type {
        ExecutionKind::Actual => {
            operation_type = "set".to_string();
            &manifest.set
        },
        ExecutionKind::WhatIf => {
            operation_type = "whatif".to_string();
            // Check if set supports native what-if
            let has_native_whatif = manifest.set.as_ref().is_some_and(|set| {
                if use_jsonrpc(resource, &set.executable, context) {
                    set.supports_what_if == Some(true)
                } else {
                    set.args.as_ref().is_some_and(|args|
                        args.iter().any(|arg| matches!(arg, SetDeleteArgKind::WhatIf { .. })))
                }
            });

            if has_native_whatif {
                &manifest.set
            } else if manifest.what_if.is_some() {
                warn!("{}", t!("dscresources.commandResource.whatIfWarning", resource = &command_resource.type_name));
                &manifest.what_if
            } else {
                is_synthetic_what_if = true;
                &manifest.set
            }
        }
    };
    let Some(set) = set_method.as_ref() else {
        return Err(DscError::NotImplemented("set".to_string()));
    };
    validate_security_context(context.target_resource.as_ref(), &set.require_security_context, &command_resource.type_name, &Operation::Set)?;
    verify_json_from_manifest(resource, desired, context)?;

    // If the resource doesn't implement a pre-test, execute test first to see if a set is needed.
    if !skip_test && set.pre_test != Some(true) {
        info!("{}", t!("dscresources.commandResource.noPretest", resource = &command_resource.type_name));
        let test_result = invoke_test(resource, desired, context)?;
        if is_synthetic_what_if {
            context.synthetic_what_if.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if get_in_desired_state(&test_result) && (context.execution_type == ExecutionKind::Actual || is_synthetic_what_if) {
            let mut result: SetResult = test_result.into();
            let adapter_needs_get = resource.kind == Kind::Adapter
                && !is_single_resource_adapter(resource, context)
                && manifest.test.as_ref().and_then(|test| test.returns.as_ref()).is_some();
            if adapter_needs_get && let SetResult::Resource(response) = &mut result {
                // Full/sequence adapter tests can return only compliance flags rather than the observed resource properties.
                let GetResult::Resource(observed) = invoke_get(resource, desired, context)? else {
                    return Err(DscError::Operation(t!("dscresources.dscresource.invokeReturnedWrongResult",
                        operation = "get", resource = resource.type_name).to_string()));
                };
                response.before_state = observed.actual_state;
            }
            result.preserve_noop_state();
            if let SetResult::Resource(response) = &mut result {
                normalize_adapter_before_state(resource, &mut response.before_state);
            }
            return Ok(result);
        }
        if is_synthetic_what_if {
            return Ok(test_result.into());
        }
    }

    if is_synthetic_what_if {
        return Err(DscError::NotImplemented(t!("dscresources.commandResource.syntheticWhatIf").to_string()));
    }

    let return_kind = if context.execution_type == ExecutionKind::WhatIf {
        set.what_if_returns.as_ref().or(set.returns.as_ref())
    } else {
        set.returns.as_ref()
    };

    // The results of the nested resources include their state before the set. A get for all of them up
    // front can fail, because a nested resource might only support set or have a condition that uses the
    // outcome of an earlier one. It would also run nested actions an extra time. Other group and importer
    // resources can return any state, so DSC still gets their state before the set.
    let returns_nested_results = is_builtin_group_resource(command_resource)
        && return_kind == Some(&ReturnKind::State);
    let sensitive = set_delete_args_are_sensitive(set.args.as_deref(), context)
        || get_args_are_sensitive(manifest.get.as_ref().and_then(|get| get.args.as_deref()), context)
        || operation_input_is_sensitive(resource, command_resource, desired, context);
    let mut pre_state = if returns_nested_results {
        Value::Null
    } else {
        get_state_before_set(resource, desired, context, sensitive)?
    };

    let native_operation = if context.execution_type == ExecutionKind::WhatIf
        && std::ptr::eq(set_method, &manifest.what_if) { "whatIf" } else { "set" };
    let (exit_code, stdout, stderr) = invoke_native_with_diagnostics(resource, native_operation, Some(desired), context, return_kind, None, &set.executable, sensitive, || {
        let (args, env, stdin) = prepare_resource_command(sensitive, || {
            let (args, _) = process_set_delete_args(set.args.as_ref(), desired, command_resource, context)?;
            let (env, stdin) = match set.input.as_ref() {
                Some(InputKind::Env) => (Some(json_to_hashmap(desired)?), None),
                Some(InputKind::Stdin) => (None, Some(desired)),
                None => (None, None),
            };
            Ok((args, env, stdin))
        })?;
        invoke_command_with_options(&set.executable, args, stdin, resource.directory.as_deref(),
            resource_environment(context, env), manifest.exit_codes.as_ref(), CommandInvocationOptions::redact(sensitive))
    })?;

    if command_resource.kind == Kind::Group && return_kind == Some(&ReturnKind::State)
        && let Ok(group_set_response) = serde_json::from_str::<Vec<ResourceSetResult>>(&stdout) {
            return Ok(SetResult::Group(group_set_response));
    }

    match return_kind {
        Some(ReturnKind::State) => {

            if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
                debug!("{}", t!("dscresources.commandResource.setVerifyOutput", operation = operation_type, resource = &command_resource.type_name, executable = &set.executable));
                verify_json(resource, &stdout, context, ValidationKind::Output { sensitive })?;
            }

            let actual_value: Value = match serde_json::from_str(&stdout){
                Result::Ok(r) => {r},
                Err(_) if sensitive => return Err(DscError::Operation(t!("dscresources.commandResource.invalidSensitiveOutput").to_string())),
                Result::Err(err) => {
                    return Err(DscError::Operation(t!("dscresources.commandResource.failedParseJson", executable = &set.executable, stdout = stdout, stderr = stderr, err = err).to_string()))
                }
            };
            if returns_nested_results {
                pre_state = get_nested_before_state(&actual_value)?;
            }

            // for changed_properties, we compare post state to pre state
            let diff_properties = get_changed_properties(&pre_state, &actual_value, is_single_resource_adapter(resource, context), sensitive);
            pre_state = redact(&pre_state);
            Ok(SetResult::Resource(ResourceSetResponse{
                before_state: pre_state,
                after_state: actual_value,
                changed_properties: Some(diff_properties),
            }))
        },
        Some(ReturnKind::StateAndDiff) => {
            // command should be returning actual state as a JSON line and a list of properties that differ as separate JSON line
            let mut lines = stdout.lines();
            let Some(actual_line) = lines.next() else {
                return Err(DscError::Command(resource.type_name.to_string(), exit_code, t!("dscresources.commandResource.setUnexpectedOutput").to_string()));
            };

            if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
                verify_json(resource, actual_line, context, ValidationKind::Output { sensitive })?;
            }

            let actual_value: Value = parse_resource_output(actual_line, sensitive)?;
            // TODO: need schema for diff_properties to validate against
            let Some(diff_line) = lines.next() else {
                return Err(DscError::Command(resource.type_name.to_string(), exit_code, t!("dscresources.commandResource.setUnexpectedDiff").to_string()));
            };
            let diff_properties: Vec<String> = parse_resource_output(diff_line, sensitive)?;
            Ok(SetResult::Resource(ResourceSetResponse {
                before_state: pre_state,
                after_state: actual_value,
                changed_properties: Some(diff_properties),
            }))
        },
        None => {
            // perform a get and compare the result to the expected state
            let diagnostic_context = sensitive.then(|| {
                let mut child = context.clone();
                child.mark_inherited_inputs_sensitive();
                child
            });
            let get_result = invoke_get(resource, desired, diagnostic_context.as_ref().unwrap_or(context))?;
            // for changed_properties, we compare post state to pre state
            let actual_state = match get_result {
                GetResult::Group(results) => {
                    let mut result_array: Vec<Value> = Vec::new();
                    for result in results {
                        result_array.push(serde_json::to_value(result)?);
                    }
                    Value::from(result_array)
                },
                GetResult::Resource(response) => {
                    response.actual_state
                }
            };
            let diff_properties = get_changed_properties(&pre_state, &actual_state, is_single_resource_adapter(resource, context), sensitive);
            pre_state = redact(&pre_state);
            Ok(SetResult::Resource(ResourceSetResponse {
                before_state: pre_state,
                after_state: actual_state,
                changed_properties: Some(diff_properties),
            }))
        },
    }
}

/// Check whether a resource is one of the built-in resources that run a nested configuration.
///
/// The set of `Microsoft.DSC/Assertion`, `Microsoft.DSC/Group`, and `Microsoft.DSC/Include` always
/// returns the results of the nested resources. Other group and importer resources define their own
/// state.
///
/// # Arguments
///
/// * `resource` - The resource to check.
fn is_builtin_group_resource(resource: &DscResource) -> bool {
    [ASSERTION, GROUP, INCLUDE].iter().any(|type_name| resource.type_name == *type_name)
}

#[test]
fn only_builtin_group_resources_skip_the_get_before_set() {
    for (type_name, expected) in [
        ("Microsoft.DSC/Assertion", true), ("Microsoft.DSC/Group", true), ("Microsoft.DSC/Include", true),
        ("microsoft.dsc/group", true), ("Test/Group", false), ("Microsoft.DSC.Debug/Echo", false),
    ] {
        let mut resource = DscResource::new();
        resource.type_name = type_name.parse().unwrap();
        resource.kind = Kind::Group;
        assert_eq!(is_builtin_group_resource(&resource), expected, "{type_name}");
    }
}

/// Get the current state of a resource before its set runs.
///
/// # Arguments
///
/// * `resource` - The resource to get the state of.
/// * `desired` - The desired state of the resource in JSON.
/// * `context` - The context of the set operation.
/// * `sensitive` - Whether the input or arguments of the set are sensitive, so diagnostics are redacted.
///
/// # Errors
///
/// Error returned if the resource doesn't support get or doesn't successfully get the current state.
fn get_state_before_set(resource: &DscResource, desired: &str, context: &Context, sensitive: bool) -> Result<Value, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(get) = &manifest.get else {
        return Err(DscError::NotImplemented("get".to_string()));
    };
    let command_resource = match context.target_resource.as_ref() {
        Some(r) => r,
        None => resource,
    };
    validate_security_context(context.target_resource.as_ref(), &get.require_security_context, &command_resource.type_name, &Operation::Get)?;
    info!("{}", t!("dscresources.commandResource.setGetCurrent", resource = &command_resource.type_name, executable = &get.executable));
    let (exit_code, stdout, stderr) = invoke_native_with_diagnostics(resource, "get", Some(desired), context, None, None, &get.executable, sensitive, || {
        let (args, command_input) = prepare_resource_command(sensitive, || Ok((
            process_get_args(get.args.as_ref(), desired, command_resource, context)?,
            get_command_input(get.input.as_ref(), desired)?,
        )))?;
        invoke_command_with_options(&get.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(),
            resource_environment(context, command_input.env), manifest.exit_codes.as_ref(), CommandInvocationOptions::redact(sensitive))
    })?;

    if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
        debug!("{}", t!("dscresources.commandResource.setVerifyGet", resource = &resource.type_name, executable = &get.executable));
        verify_json(resource, &stdout, context, ValidationKind::Output { sensitive })?;
    }

    if exit_code != 0 {
        return Err(DscError::Command(resource.type_name.to_string(), exit_code, stderr));
    }
    let mut state: Value = parse_resource_output(&stdout, sensitive)?;
    normalize_adapter_before_state(resource, &mut state);
    Ok(state)
}

/// Get the state before the set from the results that a group or importer resource returned for its
/// nested resources.
///
/// # Arguments
///
/// * `results` - The output of the set. `Microsoft.DSC/Assertion` returns test results, because its set
///   only tests the nested resources.
///
/// # Returns
///
/// The get results of the nested resources, or `null` if the output isn't a list of results. DSC then
/// reports every returned property as changed. The built-in group resources always return a list.
///
/// # Errors
///
/// Error returned if the get results can't be serialized.
fn get_nested_before_state(results: &Value) -> Result<Value, DscError> {
    let before: Vec<ResourceGetResult> = if let Ok(set_results) = serde_json::from_value::<Vec<ResourceSetResult>>(results.clone()) {
        set_results.into_iter().map(Into::into).collect()
    } else if let Ok(test_results) = serde_json::from_value::<Vec<ResourceTestResult>>(results.clone()) {
        test_results.into_iter().map(Into::into).collect()
    } else {
        return Ok(Value::Null);
    };
    Ok(serde_json::to_value(before)?)
}

#[test]
fn nested_before_state_uses_child_results() {
    use serde_json::json;

    let child = |result: Value| json!({"name": "child", "type": "Test/Child", "result": result});
    let expected = json!([child(json!({"actualState": {"value": 1}}))]);
    let set = child(json!({"beforeState": {"value": 1}, "afterState": {"value": 2}, "changedProperties": ["value"]}));
    let test = child(json!({"desiredState": {"value": 2}, "actualState": {"value": 1}, "inDesiredState": false, "differingProperties": ["value"]}));

    assert_eq!(get_nested_before_state(&json!([set])).unwrap(), expected);
    assert_eq!(get_nested_before_state(&json!([test])).unwrap(), expected);
    assert_eq!(get_nested_before_state(&json!([])).unwrap(), json!([]));

    // A nested group returns its own results, and a nested importer returns them as its state
    let nested = json!([child(expected.clone())]);
    assert_eq!(get_nested_before_state(&json!([child(json!([set]))])).unwrap(), nested);
    let mut importer = child(json!({"beforeState": expected, "afterState": [set], "changedProperties": []}));
    importer["executionInformation"] = json!({"stateChanged": true});
    assert_eq!(get_nested_before_state(&json!([importer])).unwrap(), nested);
}

#[test]
fn nested_before_state_keeps_an_array_state_of_a_resource() {
    use serde_json::json;

    // An action or resource can return an array as its state, which isn't a list of nested results
    for state in [json!([]), json!([{"name": "child", "type": "Test/Child", "result": {"actualState": {}}}])] {
        let set = json!({"name": "action", "type": "Test/Action",
            "result": {"beforeState": state, "afterState": state, "changedProperties": []}});
        let expected = json!([{"name": "action", "type": "Test/Action", "result": {"actualState": state}}]);
        assert_eq!(get_nested_before_state(&json!([set])).unwrap(), expected);
    }
}

#[test]
fn nested_before_state_without_child_results_reports_a_change() {
    use serde_json::json;

    let state = json!({"value": 1});
    let before = get_nested_before_state(&state).unwrap();
    assert_eq!(before, Value::Null);
    assert!(get_changed_properties(&before, &state, false, false).contains(&"value".to_string()));
}

fn normalize_adapter_before_state(resource: &DscResource, before_state: &mut Value) {
    // Full adapters return `result` from get/test, but set callers expect `resources` in beforeState.
    if resource.kind == Kind::Adapter
        && resource.manifest.as_ref().and_then(|manifest| manifest.adapter.as_ref())
            .is_some_and(|adapter| adapter.input_kind == AdapterInputKind::Full)
        && let Some(state) = before_state.as_object_mut()
        && !state.contains_key("resources")
        && let Some(resources) = state.remove("result") {
            state.insert("resources".to_string(), resources);
    }
}

fn get_changed_properties(before: &Value, after: &Value, include_removed: bool, sensitive: bool) -> Vec<String> {
    let mut changed = get_diff_with_diagnostic_sensitivity(after, before, None, sensitive);
    if include_removed {
        for property in get_diff_without_logging(before, after) {
            if !changed.contains(&property) {
                changed.push(property);
            }
        }
    }
    changed
}

#[test]
fn set_changes_include_removed_optional_and_nested_properties() {
    use serde_json::json;
    let before = json!({"name": "test", "optional": "value", "nested": {"removed": 1}, "count": 1});
    let after = json!({"name": "test", "nested": {}, "count": 2});
    assert_eq!(get_changed_properties(&before, &after, true, false), vec!["count", "optional", "nested"]);
    assert_eq!(get_changed_properties(&before, &after, false, false), vec!["count"]);
    assert!(get_changed_properties(&after, &after, true, false).is_empty());
}

#[test]
fn set_changes_preserve_forward_diff_order_before_removed_properties() {
    use serde_json::json;
    let before = json!({"z": 0, "a": 0, "removed": 1});
    let after = json!({"z": 1, "a": 1});
    assert_eq!(get_changed_properties(&before, &after, true, false), vec!["z", "a", "removed"]);
    assert_eq!(get_changed_properties(&before, &after, false, false), vec!["z", "a"]);
}

#[test]
fn only_full_adapters_normalize_result_wrapper() {
    use serde_json::json;
    for (input_kind, expected) in [("single", json!({"result": "observed"})), ("full", json!({"resources": "observed"}))] {
        let mut adapter = DscResource::new();
        adapter.kind = Kind::Adapter;
        adapter.manifest = Some(serde_json::from_value(json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/BeforeState", "version": "1.0.0", "adapter": {"inputKind": input_kind}
        })).unwrap());
        let mut state = json!({"result": "observed"});
        normalize_adapter_before_state(&adapter, &mut state);
        assert_eq!(state, expected);
    }
}

/// Invoke the test operation against a command resource.
///
/// # Arguments
///
/// * `resource` - The resource manifest for the command resource.
/// * `expected` - The expected state of the resource in JSON.
/// * `target_resource` - The target resource, if applicable.
///
/// # Errors
///
/// Error is returned if the underlying command returns a non-zero exit code.
pub fn invoke_test(resource: &DscResource, expected: &str, context: &Context) -> Result<TestResult, DscError> {
    debug!("{}", t!("dscresources.commandResource.invokeTest", resource = &resource.type_name));
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(test) = &manifest.test else {
        info!("{}", t!("dscresources.commandResource.testSyntheticTest", resource = &resource.type_name));
        return invoke_synthetic_test(resource, expected, context);
    };

    verify_json_from_manifest(resource, expected, context)?;

    let command_resource = match context.target_resource.as_ref() {
        Some(r) => r,
        None => resource,
    };
    validate_security_context(context.target_resource.as_ref(), &test.require_security_context, &command_resource.type_name, &Operation::Test)?;
    info!("{}", t!("dscresources.commandResource.invokeTestUsing", resource = &command_resource.type_name, executable = &test.executable));
    let sensitive = get_args_are_sensitive(test.args.as_deref(), context)
        || operation_input_is_sensitive(resource, command_resource, expected, context);
    let (exit_code, stdout, stderr) = invoke_native_with_diagnostics(resource, "test", Some(expected), context, test.returns.as_ref(), None, &test.executable, sensitive, || {
        let (args, command_input) = prepare_resource_command(sensitive, || Ok((
            process_get_args(test.args.as_ref(), expected, command_resource, context)?,
            get_command_input(test.input.as_ref(), expected)?,
        )))?;
        invoke_command_with_options(&test.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(),
            resource_environment(context, command_input.env), manifest.exit_codes.as_ref(), CommandInvocationOptions::redact(sensitive))
    })?;

    if command_resource.kind == Kind::Importer {
        debug!("{}", t!("dscresources.commandResource.testGroupTestResponse"));
        let group_test_response: Vec<ResourceTestResult> = parse_resource_output(&stdout, sensitive)?;
        return Ok(TestResult::Group(group_test_response));
    }

    if command_resource.kind == Kind::Group
        && let Ok(group_test_response) = serde_json::from_str::<Vec<ResourceTestResult>>(&stdout) {
            return Ok(TestResult::Group(group_test_response));
    }

    let mut expected_value: Value = serde_json::from_str(expected)?;
    match test.returns {
        Some(ReturnKind::State) => {
            let schema = if command_resource.kind == Kind::Resource {
                debug!("{}", t!("dscresources.commandResource.testVerifyOutput", resource = &command_resource.type_name, executable = &test.executable));
                if is_single_resource_adapter(resource, context) {
                    // Use the same original schema for validation and comparison, even if it
                    // is not eligible for the shared cache.
                    let schema = get_schema(resource, context)?;
                    let comparison = serde_json::from_str::<Value>(&schema)?;
                    verify_json_with_schema(resource, &stdout, context, ValidationKind::Output { sensitive }, schema)?;
                    Some(comparison)
                } else {
                    verify_json(resource, &stdout, context, ValidationKind::Output { sensitive })?;
                    None
                }
            } else {
                None
            };

            let actual_value: Value = match serde_json::from_str(&stdout){
                Result::Ok(r) => {r},
                Err(_) if sensitive => return Err(DscError::Operation(t!("dscresources.commandResource.invalidSensitiveOutput").to_string())),
                Result::Err(err) => {
                    return Err(DscError::Operation(t!("dscresources.commandResource.failedParseJson", executable = &test.executable, stdout = stdout, stderr = stderr, err = err).to_string()))
                }
            };
            let in_desired_state = get_desired_state(&actual_value)?;
            let diff_properties = get_diff_with_diagnostic_sensitivity(&expected_value, &actual_value, schema.as_ref(), sensitive);
            expected_value = redact(&expected_value);
            Ok(TestResult::Resource(ResourceTestResponse {
                desired_state: expected_value,
                actual_state: actual_value,
                in_desired_state: in_desired_state.unwrap_or(diff_properties.is_empty()),
                diff_properties,
            }))
        },
        Some(ReturnKind::StateAndDiff) => {
            // command should be returning actual state as a JSON line and a list of properties that differ as separate JSON line
            let mut lines = stdout.lines();
            let Some(actual_value) = lines.next() else {
                return Err(DscError::Command(resource.type_name.to_string(), exit_code, t!("dscresources.commandResource.testNoActualState").to_string()));
            };

            if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
                debug!("{}", t!("dscresources.commandResource.testVerifyOutput", resource = &resource.type_name, executable = &test.executable));
                verify_json(resource, actual_value, context, ValidationKind::Output { sensitive })?;
            }

            let actual_value: Value = parse_resource_output(actual_value, sensitive)?;
            let Some(diff_properties) = lines.next() else {
                return Err(DscError::Command(resource.type_name.to_string(), exit_code, t!("dscresources.commandResource.testNoDiff").to_string()));
            };
            let diff_properties: Vec<String> = parse_resource_output(diff_properties, sensitive)?;
            expected_value = redact(&expected_value);
            let in_desired_state = get_desired_state(&actual_value)?;
            Ok(TestResult::Resource(ResourceTestResponse {
                desired_state: expected_value,
                actual_state: actual_value,
                in_desired_state: in_desired_state.unwrap_or(diff_properties.is_empty()),
                diff_properties,
            }))
        },
        None => {
            // perform a get and compare the result to the expected state
            let get_result = invoke_get(resource, expected, context)?;
            let actual_state = match get_result {
                GetResult::Group(results) => {
                    let mut result_array: Vec<Value> = Vec::new();
                    for result in results {
                        result_array.push(serde_json::to_value(&result)?);
                    }
                    Value::from(result_array)
                },
                GetResult::Resource(response) => {
                    response.actual_state
                }
            };
            let diff_properties = get_diff_with_diagnostic_sensitivity(&expected_value, &actual_state, None, sensitive);
            expected_value = redact(&expected_value);
            Ok(TestResult::Resource(ResourceTestResponse {
                desired_state: expected_value,
                actual_state,
                in_desired_state: diff_properties.is_empty(),
                diff_properties,
            }))
        },
    }
}

fn get_desired_state(actual: &Value) -> Result<Option<bool>, DscError> {
    // if actual state contains _inDesiredState, we use that to determine if the resource is in desired state
    let mut in_desired_state: Option<bool> = None;
    if let Some(in_desired_state_value) = actual.get("_inDesiredState") {
        if let Some(desired_state) = in_desired_state_value.as_bool() {
            in_desired_state = Some(desired_state);
        } else {
            return Err(DscError::Operation(t!("dscresources.commandResource.inDesiredStateNotBool").to_string()));
        }
    }
    Ok(in_desired_state)
}

fn invoke_synthetic_test(resource: &DscResource, expected: &str, context: &Context) -> Result<TestResult, DscError> {
    if is_single_resource_adapter(resource, context) {
        verify_json_from_manifest(resource, expected, context)?;
    }
    let get_result = invoke_get(resource, expected, context)?;
    let actual_state = match get_result {
        GetResult::Group(results) => {
            let mut result_array: Vec<Value> = Vec::new();
            for result in results {
                result_array.push(serde_json::to_value(&result)?);
            }
            Value::from(result_array)
        },
        GetResult::Resource(response) => {
            response.actual_state
        }
    };
    let expected_value: Value = serde_json::from_str(expected)?;
    let target = context.target_resource.as_ref().unwrap_or(resource);
    let schema: Option<Value> = match get_resource_schema(resource, target) {
        Some(schema) => Some(schema),
        None => {
            let schema = match get_uncached_schema(resource, target, context) {
                Ok(schema) => Some(schema),
                Err(DscError::SchemaNotAvailable(_)) => None,
                Err(err) if resource.manifest.as_ref().is_some_and(|manifest| manifest.jsonrpc.is_some()) => return Err(err),
                Err(_) => None,
            };
            if let Some(schema) = &schema {
                cache_resource_schema(resource, target, schema.clone());
            }
            schema
        },
    };
    let sensitive = operation_input_is_sensitive(resource, target, expected, context);
    let diff_properties = get_diff_with_diagnostic_sensitivity(&expected_value, &actual_state, schema.as_ref(), sensitive);
    Ok(TestResult::Resource(ResourceTestResponse {
        desired_state: expected_value,
        actual_state,
        in_desired_state: diff_properties.is_empty(),
        diff_properties,
    }))
}

/// Invoke the delete operation against a command resource.
///
/// # Arguments
///
/// * `resource` - The resource manifest for the command resource.
/// * `cwd` - The current working directory.
/// * `filter` - The filter to apply to the resource in JSON.
/// * `target_resource` - The target resource, if applicable.
/// * `execution_type` - Whether this is an actual delete or what-if.
///
/// # Errors
///
/// Error is returned if the underlying command returns a non-zero exit code.
pub fn invoke_delete(resource: &DscResource, filter: &str, context: &Context) -> Result<DeleteResultKind, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(delete) = &manifest.delete else {
        return Err(DscError::NotImplemented("delete".to_string()));
    };

    verify_json_from_manifest(resource, filter, context)?;

    let command_resource = context.target_resource.as_ref().unwrap_or(resource);
    validate_security_context(context.target_resource.as_ref(), &delete.require_security_context, &command_resource.type_name, &Operation::Delete)?;
    let prefers_jsonrpc = use_jsonrpc(resource, &delete.executable, context);
    let sensitive = set_delete_args_are_sensitive(delete.args.as_deref(), context)
        || operation_input_is_sensitive(resource, command_resource, filter, context);
    let (args, supports_whatif) = if prefers_jsonrpc {
        (None, delete.supports_what_if == Some(true))
    } else { prepare_resource_command(sensitive, || process_set_delete_args(delete.args.as_ref(), filter, command_resource, context))? };
    if context.execution_type == ExecutionKind::WhatIf && !supports_whatif {
        // perform a synthetic what-if by calling test and wrapping the TestResult in DeleteResultKind::SyntheticWhatIf
        let test_result = invoke_test(resource, filter, context)?;
        return Ok(DeleteResultKind::SyntheticWhatIf(test_result));
    }
    info!("{}", t!("dscresources.commandResource.invokeDeleteUsing", resource = &command_resource.type_name, executable = &delete.executable));
    let (_exit_code, stdout, _stderr) = invoke_native_with_diagnostics(resource, "delete", Some(filter), context, None, None, &delete.executable, sensitive, || {
        let (args, command_input) = prepare_resource_command(sensitive, || {
            let args = if prefers_jsonrpc { process_set_delete_args(delete.args.as_ref(), filter, command_resource, context)?.0 } else { args };
            Ok((args, get_command_input(delete.input.as_ref(), filter)?))
        })?;
        invoke_command_with_options(&delete.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(),
            resource_environment(context, command_input.env), manifest.exit_codes.as_ref(), CommandInvocationOptions::redact(sensitive))
    })?;
    let result = if context.execution_type == ExecutionKind::WhatIf {
        let delete_result: DeleteResult = parse_resource_output(&stdout, sensitive)?;
        DeleteResultKind::ResourceWhatIf(delete_result)
    } else {
        DeleteResultKind::ResourceActual
    };
    Ok(result)
}

/// Invoke the validate operation against a command resource.
///
/// # Arguments
///
/// * `resource` - The resource manifest for the command resource.
/// * `cwd` - The current working directory.
/// * `config` - The configuration to validate in JSON.
/// * `target_resource` - The target resource, if applicable.
///
/// # Returns
///
/// * `ValidateResult` - The result of the validate operation.
///
/// # Errors
///
/// Error is returned if the underlying command returns a non-zero exit code.
pub fn invoke_validate(resource: &DscResource, config: &str, context: &Context) -> Result<ValidateResult, DscError> {
    invoke_validate_with_diagnostics(resource, config, context, false)
}

fn invoke_validate_with_diagnostics(resource: &DscResource, config: &str, context: &Context, hide_values: bool) -> Result<ValidateResult, DscError> {
    trace!("{}", t!("dscresources.commandResource.invokeValidateConfig", resource = &resource.type_name,
        config = validation_input_diagnostics(resource, config, context, hide_values) : {:?}));
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    // TODO: use schema to validate config if validate is not implemented
    let Some(validate) = manifest.validate.as_ref() else {
        return Err(DscError::NotImplemented("validate".to_string()));
    };

    let target_resource = context.target_resource.as_ref().unwrap_or(resource);
    info!("{}", t!("dscresources.commandResource.invokeValidateUsing", resource = &resource.type_name, executable = &validate.executable));
    let redact_diagnostics = hide_values || validation_input_is_sensitive(resource, config, context);
    let invoke = || {
        let (_, stdout, _) = invoke_native_with_diagnostics(resource, "validate", Some(config), context, None, None,
            &validate.executable, redact_diagnostics, || {
                let prepare = || -> Result<_, DscError> {
                    Ok((process_get_args(validate.args.as_ref(), config, target_resource, context)?,
                        get_command_input(validate.input.as_ref(), config)?))
                };
                let (args, command_input) = if redact_diagnostics {
                    crate::parser::without_input_tracing(prepare)?
                } else {
                    prepare()?
                };
                invoke_command_with_options(&validate.executable, args, command_input.stdin.as_deref(),
                    resource.directory.as_deref(), resource_environment(context, command_input.env),
                    manifest.exit_codes.as_ref(), CommandInvocationOptions { redact_diagnostics, ..Default::default() })
            })?;
        Ok(serde_json::from_str(&stdout)?)
    };
    if redact_diagnostics {
        invoke().map_err(|error| {
            let message = t!("dscresources.commandResource.sensitiveValidatorInvocationFailed").to_string();
            match error {
                DscError::JsonRpc { resource, code, .. } => DscError::JsonRpc { resource, code, message, data: None },
                DscError::Command(_, code, _) | DscError::CommandExitFromManifest(_, code, _) =>
                    DscError::Command(validate.executable.clone(), code, message),
                _ => DscError::Operation(message),
            }
        })
    } else {
        invoke()
    }
}

/// Get the JSON schema for a resource
///
/// # Arguments
///
/// * `resource` - The resource manifest
/// * `context` - The operation context
///
/// # Errors
///
/// Error if schema is not available or if there is an error getting the schema
pub fn get_schema(resource: &DscResource, context: &Context) -> Result<String, DscError> {
    let target = context.target_resource.as_ref().unwrap_or(resource);
    if let Some(schema) = get_resource_schema(resource, target) {
        debug!("{}", t!("dscresources.commandResource.retrievedSchemaFromCache", resource = &target.type_name, version = &target.version));
        return Ok(serde_json::to_string(&schema)?);
    }

    let schema = get_uncached_schema(resource, target, context)?;
    let schema_text = serde_json::to_string(&schema)?;
    cache_resource_schema(resource, target, schema);
    Ok(schema_text)
}

fn get_uncached_schema(resource: &DscResource, target_resource: &DscResource, context: &Context) -> Result<Value, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };

    if let Some(schema) = &target_resource.schema {
        return Ok(Value::Object(schema.clone()));
    }

    let Some(schema_kind) = manifest.schema.as_ref() else {
        return Err(DscError::SchemaNotAvailable(target_resource.type_name.to_string()));
    };

    match schema_kind {
        SchemaKind::Command(command) => {
            let (_exit_code, stdout, _stderr) = invoke_native(resource, "schema", None, context, None, Some("resource"), &command.executable, || {
                let args = process_schema_args(command.args.as_ref(), target_resource)?;
                invoke_command(&command.executable, args, None, resource.directory.as_deref(), resource_environment(context, None), manifest.exit_codes.as_ref())
            })?;
            Ok(serde_json::from_str(&stdout)?)
        },
        SchemaKind::Embedded(schema) => Ok(schema.clone()),
    }
}

fn verify_with_export_schema(input: &str, resource: &DscResource, context: &Context) -> Result<bool, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };

    let Some(export) = manifest.export.as_ref() else {
        return Err(DscError::SchemaNotAvailable(resource.type_name.to_string()));
    };

    let command_resource = context.target_resource.as_ref().unwrap_or(resource);

    let schema = match export.schema_or_filtering {
        Some(ExportSchemaOrFiltering::Schema(ExportSchemaKind::Command(ref command))) => {
            let (_exit_code, stdout, _stderr) = invoke_native(resource, "schema", None, context, None, Some("exportInput"), &command.executable, || {
                let args = process_schema_args(command.args.as_ref(), command_resource)?;
                invoke_command(&command.executable, args, None, resource.directory.as_deref(), resource_environment(context, None), manifest.exit_codes.as_ref())
            })?;
            stdout
        },
        Some(ExportSchemaOrFiltering::Schema(ExportSchemaKind::Embedded(ref schema))) => {
            serde_json::to_string(schema)?
        },
        Some(ExportSchemaOrFiltering::SupportsFiltering(false)) => {
            return Err(DscError::Operation(t!("dscresources.commandResource.exportFilteringNotSupported", resource = &resource.type_name).to_string()));
        },
        Some(ExportSchemaOrFiltering::SupportsFiltering(true)) | None => {
            if manifest.validate.is_some() {
                let result = invoke_validate(resource, input, context)?;
                if result.valid {
                    return Ok(validation_input_is_sensitive(resource, input, context));
                }

                return Err(validation_failure(resource, input, context, false, result));
            }

            get_schema(resource, context)?
        }
    };
    let compiled = context.schema_validators.get_or_compile(schema, SchemaVariant::Original)?;
    let json: Value = serde_json::from_str(input)?;
    let explicit_schema = matches!(&export.schema_or_filtering, Some(ExportSchemaOrFiltering::Schema(_)));
    let target_schema = explicit_schema
        .then(|| input_diagnostic_schema(command_resource)
            .or_else(|| get_resource_schema(resource, command_resource)))
        .flatten();
    let hide_values = context.has_sensitive_evaluated_inputs()
        || (explicit_schema && target_schema.is_none()
            && (manifest.schema.is_some() || command_resource.require_adapter.is_some()));
    if let Err(err) = compiled.validator.validate(&json) {
        if hide_values {
            let hidden = Value::String(SECURE_VALUE_REDACTED.to_string());
            return Err(DscError::Schema(schema_error_with_diagnostic_view(&err, &json, &hidden)));
        }
        let diagnostic_schemas = std::iter::once(&compiled.schema).chain(target_schema.iter());
        return Err(DscError::Schema(schema_error_message(&err, &json, diagnostic_schemas)));
    }
    Ok(hide_values || redact_expression_inputs(&json, &compiled.schema) != json
        || target_schema.as_ref().is_some_and(|schema| redact_expression_inputs(&json, schema) != json))
}

#[test]
fn export_filter_errors_keep_target_sensitivity_without_target_constraints() {
    use serde_json::json;
    for adapted in [false, true] {
        let target_schema = json!({
            "type": "object", "required": ["desiredOnly"],
            "$defs": {"secret": {"type": "string", "writeOnly": true}},
            "properties": {"credential": {"$ref": "#/$defs/secret"}}
        });
        let mut manifest = json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/ExportSensitivity", "version": "1.0.0",
            "export": {"executable": "export-must-not-run", "schema": {"embedded": {
                "$defs": {"secret": {"type": "integer"}},
                "properties": {"credential": {"$ref": "#/$defs/secret"}}
            }}},
            "schema": {"embedded": target_schema}
        });
        let mut context = Context::new();
        if adapted {
            manifest["kind"] = json!("adapter");
            manifest["adapter"] = json!({"inputKind": "single"});
            manifest["schema"]["embedded"] = json!({"type": "object"});
            let mut target = DscResource::new();
            target.type_name = "Test/ExportSensitivityTarget".parse().unwrap();
            target.schema = Some(serde_json::from_value(target_schema).unwrap());
            context.target_resource = Some(target);
        }
        let mut resource = DscResource::new();
        resource.type_name = "Test/ExportSensitivity".parse().unwrap();
        resource.manifest = Some(serde_json::from_value(manifest).unwrap());
        assert!(verify_with_export_schema(r#"{"credential":42}"#, &resource, &context).is_ok());
        let error = verify_with_export_schema(r#"{"credential":"export-target-canary"}"#, &resource, &context)
            .unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("export-target-canary"), "{error}");
        resource.manifest.as_mut().unwrap().export.as_mut().unwrap().schema_or_filtering =
            Some(ExportSchemaOrFiltering::Schema(ExportSchemaKind::Embedded(json!({
                "properties": {"credential": {"type": "string"}}
            }))));
        assert!(verify_with_export_schema(r#"{"credential":"export-target-canary"}"#, &resource, &context).unwrap());
    }
}

#[test]
fn cold_export_filter_omits_values_without_invoking_main_schema() {
    use serde_json::json;
    let mut resource = DscResource::new();
    resource.type_name = "Test/ColdExportFilter".parse().unwrap();
    resource.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/ColdExportFilter", "version": "1.0.0",
        "schema": {"command": {"executable": "main-schema-must-not-run"}},
        "export": {"executable": "export-must-not-run", "schema": {
            "embedded": {"properties": {"credential": {"type": "integer"}}}
        }}
    })).unwrap());
    let context = Context::new();
    let error = verify_with_export_schema(r#"{"credential":"cold-export-canary"}"#, &resource, &context).unwrap_err();
    assert!(matches!(error, DscError::Schema(_)), "{error}");
    assert!(error.to_string().contains("redacted"), "{error}");
    assert!(!error.to_string().contains("cold-export-canary"), "{error}");
    assert!(verify_with_export_schema(r#"{"credential":42}"#, &resource, &context).unwrap());
}

#[test]
fn explicit_export_filter_does_not_require_resource_schema() {
    use serde_json::json;
    let mut resource = DscResource::new();
    resource.type_name = "Test/ExportFilterOnly".parse().unwrap();
    resource.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/ExportFilterOnly", "version": "1.0.0",
        "export": {"executable": "export-must-not-run", "schema": {
            "embedded": {"properties": {"count": {"type": "integer"}, "token": {"writeOnly": true}}}
        }}
    })).unwrap());
    assert!(!verify_with_export_schema(r#"{"count":1}"#, &resource, &Context::new()).unwrap());
    assert!(verify_with_export_schema(r#"{"token":"filter-canary"}"#, &resource, &Context::new()).unwrap());
    let error = verify_with_export_schema(r#"{"count":"invalid-public"}"#, &resource, &Context::new())
        .unwrap_err().to_string();
    assert!(error.contains("integer"), "{error}");
    assert!(error.contains("invalid-public"), "{error}");
    let mut context = Context::new();
    context.inherited_sensitive_inputs = true;
    let error = verify_with_export_schema(r#"{"count":"private-filter"}"#, &resource, &context)
        .unwrap_err().to_string();
    assert!(!error.contains("private-filter"), "{error}");
    assert!(verify_with_export_schema(r#"{"count":1}"#, &resource, &context).unwrap());
}

#[test]
fn export_schema_errors_redact_secure_wrappers() {
    use serde_json::json;
    for explicit_export_schema in [false, true] {
        let schema = json!({"properties": {"resources": {"type": "array"}}});
        let mut manifest = json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/ExportDiagnostics", "version": "1.0.0",
            "export": {"executable": "export-must-not-run"},
            "schema": {"embedded": schema}
        });
        if explicit_export_schema {
            manifest["export"]["schema"] = json!({"embedded": schema});
        }
        let mut resource = DscResource::new();
        resource.type_name = "Test/ExportDiagnostics".parse().unwrap();
        resource.manifest = Some(serde_json::from_value(manifest).unwrap());
        for marker in ["secureString", "secureObject"] {
            let input = json!({"resources": {marker: "export-canary"}}).to_string();
            let error = verify_with_export_schema(&input, &resource, &Context::new()).unwrap_err().to_string();
            assert!(error.contains("not compatible"), "{error}");
            assert!(!error.contains("export-canary"), "{error}");
        }
    }
}

/// Invoke the export operation on a resource
///
/// # Arguments
///
/// * `resource` - The resource manifest
/// * `cwd` - The current working directory
/// * `input` - Input to the command
/// * `target_resource` - The target resource, if applicable
///
/// # Returns
///
/// * `ExportResult` - The result of the export operation
///
/// # Errors
///
/// Error returned if the resource does not successfully export the current state
pub fn invoke_export(resource: &DscResource, input: Option<&str>, context: &Context) -> Result<ExportResult, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(export) = manifest.export.as_ref() else {
        // see if get is supported and use that instead
        if manifest.get.is_some() {
            info!("{}", t!("dscresources.commandResource.exportNotSupportedUsingGet", resource = &resource.type_name));
            let get_result = invoke_get(resource, input.unwrap_or(""), context)?;
            let mut instances: Vec<Value> = Vec::new();
            match get_result {
                GetResult::Group(group_response) => {
                    for result in group_response {
                        instances.push(serde_json::to_value(result)?);
                    }
                },
                GetResult::Resource(response) => {
                    if is_single_resource_adapter(resource, context) {
                        let target = context.target_resource.as_ref().unwrap_or(resource);
                        let filter = input.unwrap_or_default();
                        let sensitive = operation_input_is_sensitive(resource, target, filter, context);
                        verify_json(resource, &serde_json::to_string(&response.actual_state)?, context, ValidationKind::Export { sensitive })?;
                    }
                    instances.push(response.actual_state);
                }
            }
            return Ok(ExportResult {
                actual_state: instances,
            });
        }
        // if neither export nor get is supported, return an error
        return Err(DscError::Operation(t!("dscresources.commandResource.exportNotSupported", resource = &resource.type_name).to_string()))
    };

    let command_resource = context.target_resource.as_ref().unwrap_or(resource);
    validate_security_context(context.target_resource.as_ref(), &export.require_security_context, &command_resource.type_name, &Operation::Export)?;

    let mut export_context;
    let mut context = context;
    if let Some(input) = input.filter(|input| !input.is_empty()) {
        if matches!(export.schema_or_filtering, Some(ExportSchemaOrFiltering::SupportsFiltering(false))) {
            return Err(DscError::Operation(t!("dscresources.commandResource.exportFilteringNotSupported", resource = &resource.type_name).to_string()));
        }
        if verify_with_export_schema(input, resource, context)? {
            export_context = context.clone();
            export_context.inherited_sensitive_inputs = true;
            context = &export_context;
        }
    }

    let redact_diagnostics = get_args_are_sensitive(export.args.as_deref(), context)
        || context.has_sensitive_expression_inputs();
    let (_exit_code, stdout, stderr) = invoke_native_with_diagnostics(resource, "export", input, context, None, None, &export.executable, redact_diagnostics, || {
        let input = input.unwrap_or_default();
        let prepare = || -> Result<_, DscError> {
            let args = process_get_args(export.args.as_ref(), input, command_resource, context)?;
            let command_input = if input.is_empty() { CommandInput { env: None, stdin: None } }
                else { get_command_input(export.input.as_ref(), input)? };
            Ok((args, command_input))
        };
        let (args, command_input) = prepare_resource_command(redact_diagnostics, prepare)?;
        invoke_command_with_options(&export.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(),
            resource_environment(context, command_input.env), manifest.exit_codes.as_ref(),
            CommandInvocationOptions { redact_diagnostics, ..Default::default() })
    })?;
    let mut instances: Vec<Value> = Vec::new();
    for line in stdout.lines()
    {
        let instance: Value = match serde_json::from_str(line){
            Result::Ok(r) => {r},
            Result::Err(_) if redact_diagnostics => {
                return Err(DscError::Operation(t!("dscresources.commandResource.invalidSensitiveExportOutput").to_string()))
            },
            Result::Err(err) => {
                return Err(DscError::Operation(t!("dscresources.commandResource.failedParseJson", executable = &export.executable, stdout = stdout, stderr = stderr, err = err).to_string()))
            }
        };
        if resource.kind == Kind::Resource || is_single_resource_adapter(resource, context) {
            debug!("{}", t!("dscresources.commandResource.exportVerifyOutput", resource = &resource.type_name, executable = &export.executable));
            verify_json(resource, line, context, ValidationKind::Export { sensitive: redact_diagnostics })?;
        }
        instances.push(instance);
    }

    Ok(ExportResult {
        actual_state: instances,
    })
}

/// Invoke the resolve operation on a resource
///
/// # Arguments
///
/// * `resource` - The resource manifest
/// * `cwd` - The current working directory
/// * `input` - Input to the command
///
/// # Returns
///
/// * `ResolveResult` - The result of the resolve operation
///
/// # Errors
///
/// Error returned if the resource does not successfully resolve the input
pub fn invoke_resolve(resource: &DscResource, input: &str, context: &Context) -> Result<ResolveResult, DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };
    let Some(resolve) = &manifest.resolve else {
        return Err(DscError::Operation(t!("dscresources.commandResource.resolveNotSupported", resource = &resource.type_name).to_string()));
    };

    let mut command_resource = DscResource::new();
    command_resource.type_name = resource.type_name.clone();
    command_resource.path = resource.path.clone();
    info!("{}", t!("dscresources.commandResource.invokeResolveUsing", resource = &resource.type_name, executable = &resolve.executable));
    let (_exit_code, stdout, _stderr) = invoke_native(resource, "resolve", Some(input), context, None, None, &resolve.executable, || {
        let args = process_get_args(resolve.args.as_ref(), input, &command_resource, context)?;
        let command_input = get_command_input(resolve.input.as_ref(), input)?;
        invoke_command(&resolve.executable, args, command_input.stdin.as_deref(), resource.directory.as_deref(), resource_environment(context, command_input.env), manifest.exit_codes.as_ref())
    })?;
    let result: ResolveResult = serde_json::from_str(&stdout)?;
    Ok(result)
}

/// Asynchronously invoke a command and return the exit code, stdout, and stderr.
///
/// # Arguments
///
/// * `executable` - The command to execute
/// * `args` - Optional arguments to pass to the command
/// * `input` - Optional input to pass to the command
/// * `cwd` - Optional working directory to execute the command in
/// * `env` - Optional environment variable mappings to add or update
/// * `exit_codes` - Descriptions of exit codes, either defined by the manifest or using the
///   default descriptions for success and failure.
///
/// # Errors
///
/// Error is returned if the command fails to execute or stdin/stdout/stderr cannot be opened.
///
async fn run_process_async(executable: &str, args: Option<Vec<String>>, input: Option<&str>, cwd: Option<&Path>, env: Option<HashMap<String, String>>, exit_codes: &ExitCodesMap, redact_diagnostics: bool) -> Result<(i32, String, String), DscError> {

    // use somewhat large initial buffer to avoid early string reallocations;
    // the value is based on list result of largest of built-in adapters - WMI adapter ~500KB
    const INITIAL_BUFFER_CAPACITY: usize = 1024*1024;

    let mut command = Command::new(executable);
    command.kill_on_drop(true);
    if input.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    if let Some(args) = args {
        command.args(args);
    }
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    // Only the environment of this invocation says whether the process runs in what-if mode
    command.env_remove(DSC_CONFIG_WHAT_IF);
    if let Some(env) = env {
        command.envs(env);
    }
    command.envs(crate::settings::global::inherited_resource_environment()?);
    if executable == "dsc" && env::var("DEBUG_DSC").is_ok() {
        // remove this env var from child process as it will fail reading from keyboard to allow attaching
        command.env_remove("DEBUG_DSC");
    }

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Err(DscError::CommandOperation(e.to_string(), executable.to_string()))
        }
    };

    let Some(stdout) = child.stdout.take() else {
        return Err(DscError::CommandOperation(t!("dscresources.commandResource.processChildStdout").to_string(), executable.to_string()));
    };
    let Some(stderr) = child.stderr.take() else {
        return Err(DscError::CommandOperation(t!("dscresources.commandResource.processChildStderr").to_string(), executable.to_string()));
    };
    let mut stdout_reader = BufReader::new(stdout).lines();
    let mut stderr_reader = BufReader::new(stderr).lines();

    let Some(child_id) = child.id() else {
        return Err(DscError::CommandOperation(t!("dscresources.commandResource.processChildId").to_string(), executable.to_string()));
    };

    let stdin = child.stdin.take();
    let stdin_task = async move {
        if let Some(input) = input {
            if !redact_diagnostics {
                trace!("{}", t!("dscresources.commandResource.writingStdin"));
            }
            let Some(mut stdin) = stdin else {
                return Err(DscError::CommandOperation(t!("dscresources.commandResource.processChildStdin").to_string(), executable.to_string()));
            };
            if stdin.write_all(input.as_bytes()).await.is_err() {
                return Err(DscError::CommandOperation(t!("dscresources.commandResource.processWriteStdin").to_string(), executable.to_string()));
            }
        }
        Ok(())
    };

    let stdout_task = async move {
        let mut stdout_result = String::with_capacity(INITIAL_BUFFER_CAPACITY);
        while let Ok(Some(line)) = stdout_reader.next_line().await {
            stdout_result.push_str(&line);
            stdout_result.push('\n');
        }
        stdout_result
    };

    let stderr_task = async move {
        let mut filtered_stderr = String::with_capacity(INITIAL_BUFFER_CAPACITY);
        while let Ok(Some(stderr_line)) = stderr_reader.next_line().await {
            if redact_diagnostics {
                log_redacted_stderr_line(&stderr_line, &t!("dscresources.commandResource.redactedChildDiagnostic"), TraceLevel::Trace);
                continue;
            }
            let filtered_stderr_line = log_stderr_line(&child_id, &stderr_line);
            if !filtered_stderr_line.is_empty() {
                filtered_stderr.push_str(filtered_stderr_line);
                filtered_stderr.push('\n');
            }
        }
        filtered_stderr
    };

    let output_task = async {
        let (status, stdout, stderr) = tokio::join!(child.wait(), stdout_task, stderr_task);
        Ok((status?, stdout, stderr))
    };
    let ((), (status, stdout_result, stderr_result)) = tokio::try_join!(stdin_task, output_task)?;
    let exit_code = status.code();

    if let Some(code) = exit_code {
        debug!("{}", t!("dscresources.commandResource.processChildExit", executable = executable, id = child_id, code = code));

        if code != 0 {
            // Only use manifest-provided exit code mappings when the map is not empty/default,
            // so that default mappings do not suppress stderr-based diagnostics.
            if !exit_codes.is_empty_or_default()
                && let Some(error_message) = exit_codes.get_code(code) {
                    return Err(DscError::CommandExitFromManifest(
                        executable.to_string(),
                        code,
                        error_message.clone()
                    ));
                }
            let diagnostic = if redact_diagnostics {
                t!("dscresources.commandResource.redactedChildDiagnostic").to_string()
            } else {
                stderr_result
            };
            return Err(DscError::Command(executable.to_string(), code, diagnostic));
        }

        Ok((code, stdout_result, stderr_result))
    } else {
        debug!("{}", t!("dscresources.commandResource.processChildTerminated", executable = executable, id = child_id));
        Err(DscError::CommandOperation(t!("dscresources.commandResource.processTerminated").to_string(), executable.to_string()))
    }
}

pub fn verify_executable_is_invokable(executable: &Path) -> Result<(), DscError> {
    let ResourcePathResolvedSettings{
        directories,
        restricted,
        ..
    } = &global_settings::get_or_init().resolved().resource_path.clone();
    if !restricted.value {
        return Ok(())
    }

    let executable_folder = executable.parent().unwrap().to_path_buf();

    if !directories.value.clone().contains(&executable_folder) {
        return Err(DscError::CommandNotInRestrictedDirs {
            exe_name: executable.file_name().unwrap().to_string_lossy().trim_end_matches(".exe").to_string(),
            exe_folder: executable_folder,
            restricted_dirs: directories.value.clone(),
        });
    }

    Ok(())
}

/// Invoke a command and return the exit code, stdout, and stderr.
///
/// # Arguments
///
/// - `executable` - The command to execute
/// - `args` - Optional arguments to pass to the command
/// - `input` - Optional input to pass to the command
/// - `cwd` - Optional working directory to execute the command in
/// - `env` - Optional environment variable mappings to add or update
/// - `exit_codes` - Descriptions of exit codes, either defined by the manifest or using the
///   default descriptions for success and failure.
///
/// # Errors
///
/// This function returns an error when:
/// 
/// - The command isn't discoverable
/// - The DSC settings resolve with `resourcePath.restricted` as `true` and the executable isn't in
///   the `resourcePath.directories` list
/// - The command fails to execute
/// - The function can't open stdin, stdout, or stderr for the command
///
#[allow(clippy::implicit_hasher)]
pub fn invoke_command(executable: &str, args: Option<Vec<String>>, input: Option<&str>, cwd: Option<&Path>, env: Option<HashMap<String, String>>, exit_codes: &ExitCodesMap) -> Result<(i32, String, String), DscError> {
    invoke_command_with_options(executable, args, input, cwd, env, exit_codes, CommandInvocationOptions::default())
}

#[derive(Default)]
pub(crate) struct CommandInvocationOptions {
    pub deadline: Option<std::time::Instant>,
    pub redact_diagnostics: bool,
}

impl CommandInvocationOptions {
    pub(crate) fn redact(redact_diagnostics: bool) -> Self {
        Self { redact_diagnostics, ..Self::default() }
    }
}

/// Bound and redact secret provider invocations without changing ordinary command diagnostics.
pub(crate) fn invoke_command_with_options(executable: &str, args: Option<Vec<String>>, input: Option<&str>,
    cwd: Option<&Path>, env: Option<HashMap<String, String>>, exit_codes: &ExitCodesMap,
    options: CommandInvocationOptions) -> Result<(i32, String, String), DscError>
{
    let executable = canonicalize_which(executable, cwd)?;
    verify_executable_is_invokable(&PathBuf::from(&executable))?;

    let run_async = async {
        if !options.redact_diagnostics {
            trace!("{}", t!("dscresources.commandResource.commandInvoke", executable = executable,
                args = args.as_ref().map_or(0, Vec::len)));
        }
        if let Some(cwd) = cwd {
            trace!("{}", t!("dscresources.commandResource.commandCwd", cwd = cwd.display()));
        }

        let operation = run_process_async(&executable, args, input, cwd, env, exit_codes, options.redact_diagnostics);
        let result = if let Some(deadline) = options.deadline {
            tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), operation).await
                .map_err(|_| DscError::Operation(t!("extensions.jsonrpc.providerTimeout").to_string()))?
        } else {
            operation.await
        };
        match result {
            Ok((code, stdout, stderr)) => {
                Ok((code, stdout, stderr))
            },
            Err(err) => {
                if options.redact_diagnostics {
                    error!("{}", t!("dscresources.commandResource.redactedChildDiagnostic"));
                } else {
                    error!("{}", t!("dscresources.commandResource.runProcessError", executable = executable, error = err));
                }
                Err(err)
            }
        }
    };

    // Try to use existing runtime first (e.g. from gRPC or MCP server)
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            tokio::task::block_in_place(|| {
                handle.block_on(run_async)
            })
        },
        Err(_) => COMMAND_RUNTIME.as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))?
            .block_on(run_async),
    }
}

/// Process the arguments for a command resource's get operation.
///
/// # Arguments
///
/// * `args` - The Get arguments to process
/// * `value` - The value to use for JSON input arguments
///
/// # Returns
///
/// A vector of strings representing the processed arguments
pub fn process_get_args(args: Option<&Vec<GetArgKind>>, input: &str, resource: &DscResource, context: &Context) -> Result<Option<Vec<String>>, DscError> {
    let Some(arg_values) = args else {
        debug!("{}", t!("dscresources.commandResource.noArgs"));
        return Ok(None);
    };

    let mut processed_args = Vec::<String>::new();
    for arg in arg_values {
        match arg {
            GetArgKind::String(s) => {
                processed_args.push(s.clone());
            },
            GetArgKind::AdaptedContent { adapted_content_arg } => {
                processed_args.push(adapted_content_arg.clone());
                if let Some(adapted_content) = &resource.adapted_content {
                    match serde_json::to_string(&adapted_content) {
                        Err(e) => {
                            warn!("{}", t!("dscresources.commandResource.invalidAdaptedContent", resource = &resource.type_name, error = e));
                        }
                        Ok(s) => {
                            processed_args.push(s);
                        }
                    }
                } else {
                    debug!("{}", t!("dscresources.commandResource.noAdaptedContent", resource = &resource.type_name));
                }
            },
            GetArgKind::Expression { arg, expression, mandatory } => {
                process_expression_arg(&mut processed_args, expression, context, arg, mandatory)?;
            },
            GetArgKind::Json { json_input_arg, mandatory } => {
                if input.is_empty() && *mandatory != Some(true) {
                    continue;
                }

                processed_args.push(json_input_arg.clone());
                processed_args.push(input.to_string());
            },
            GetArgKind::ResourceType { resource_type_arg } => {
                processed_args.push(resource_type_arg.clone());
                processed_args.push(resource.type_name.to_string());
            },
            GetArgKind::ResourceVersion { resource_version_arg } => {
                processed_args.push(resource_version_arg.clone());
                processed_args.push(resource.version.to_string());
            },
            GetArgKind::ResourcePath { resource_path_arg, include_quotes} => {
                if let Some(path) = &resource.path {
                    processed_args.push(resource_path_arg.clone());
                    if *include_quotes {
                        processed_args.push(format!("\"{}\"", path.to_string_lossy()));
                    } else {
                        processed_args.push(path.to_string_lossy().to_string());
                    }
                }
            },
        }
    }

    Ok(Some(processed_args))
}

fn process_schema_args(args: Option<&Vec<SchemaArgKind>>, command_resource: &DscResource) -> Result<Option<Vec<String>>, DscError> {
    let Some(arg_values) = args else {
        debug!("{}", t!("dscresources.commandResource.noArgs"));
        return Ok(None);
    };

    let mut processed_args = Vec::<String>::new();
    for arg in arg_values {
        match arg {
            SchemaArgKind::String(s) => {
                processed_args.push(s.clone());
            },
            SchemaArgKind::ResourceType { resource_type_arg } => {
                processed_args.push(resource_type_arg.clone());
                processed_args.push(command_resource.type_name.to_string());
            },
            SchemaArgKind::ResourceVersion { resource_version_arg } => {
                processed_args.push(resource_version_arg.clone());
                processed_args.push(command_resource.version.to_string());
            },
        }
    }

    Ok(Some(processed_args))
}

/// Process the arguments for a command resource's set or delete operation.
///
/// # Arguments
///
/// * `args` - The Set/Delete arguments to process
/// * `value` - The value to use for JSON input arguments
///
/// # Returns
///
/// A vector of strings representing the processed arguments
fn process_set_delete_args(args: Option<&Vec<SetDeleteArgKind>>, input: &str, resource: &DscResource, context: &Context) -> Result<(Option<Vec<String>>, bool), DscError> {
    let Some(arg_values) = args else {
        debug!("{}", t!("dscresources.commandResource.noArgs"));
        return Ok((None, false));
    };

    let mut processed_args = Vec::<String>::new();
    let mut supports_whatif = false;
    for arg in arg_values {
        match arg {
            SetDeleteArgKind::Expression { arg, expression, mandatory } => {
                process_expression_arg(&mut processed_args, expression, context, arg, mandatory)?;
            },
            SetDeleteArgKind::String(s) => {
                processed_args.push(s.clone());
            },
            SetDeleteArgKind::AdaptedContent { adapted_content_arg } => {
                processed_args.push(adapted_content_arg.clone());
                if let Some(adapted_content) = &resource.adapted_content {
                    processed_args.push(serde_json::to_string(&adapted_content).unwrap());
                } else {
                    debug!("{}", t!("dscresources.commandResource.noAdaptedContent", resource = &resource.type_name));
                }
            },
            SetDeleteArgKind::Json { json_input_arg, mandatory } => {
                if input.is_empty() && *mandatory != Some(true) {
                    continue;
                }

                processed_args.push(json_input_arg.clone());
                processed_args.push(input.to_string());
            },
            SetDeleteArgKind::ResourcePath { resource_path_arg, include_quotes} => {
                if let Some(path) = &resource.path {
                    processed_args.push(resource_path_arg.clone());
                    if *include_quotes {
                        processed_args.push(format!("\"{}\"", path.to_string_lossy()));
                    } else {
                        processed_args.push(path.to_string_lossy().to_string());
                    }
                }
            },
            SetDeleteArgKind::ResourceType { resource_type_arg } => {
                processed_args.push(resource_type_arg.clone());
                processed_args.push(resource.type_name.to_string());
            },
            SetDeleteArgKind::ResourceVersion { resource_version_arg } => {
                processed_args.push(resource_version_arg.clone());
                processed_args.push(resource.version.to_string());
            },
            SetDeleteArgKind::WhatIf { what_if_arg } => {
                supports_whatif = true;
                if context.execution_type == ExecutionKind::WhatIf {
                    processed_args.push(what_if_arg.clone());
                }
            }
        }
    }

    Ok((Some(processed_args), supports_whatif))
}

struct CommandInput {
    env: Option<HashMap<String, String>>,
    stdin: Option<String>,
}

fn get_command_input(input_kind: Option<&InputKind>, input: &str) -> Result<CommandInput, DscError> {
    let mut env: Option<HashMap<String, String>> = None;
    let mut stdin: Option<String> = None;
    match input_kind {
        Some(InputKind::Env) => {
            debug!("{}", t!("dscresources.commandResource.parseAsEnvVars"));
            env = Some(json_to_hashmap(input)?);
        },
        Some(InputKind::Stdin) => {
            debug!("{}", t!("dscresources.commandResource.parseAsStdin"));
            stdin = Some(input.to_string());
        },
        None => {
            debug!("{}", t!("dscresources.commandResource.noInput"));
            // leave input as none
        },
    }

    Ok(CommandInput {
        env,
        stdin,
    })
}

pub(super) fn verify_json_from_manifest(resource: &DscResource, json: &str, context: &Context) -> Result<(), DscError> {
    verify_json(resource, json, context, ValidationKind::Input)
}

#[derive(Clone, Copy)]
enum ValidationKind {
    Input,
    GetFilter,
    Output { sensitive: bool },
    Export { sensitive: bool },
}

impl ValidationKind {
    fn is_returned_state(self) -> bool {
        matches!(self, Self::Output { .. } | Self::Export { .. })
    }

    fn hide_values(self, context: &Context) -> bool {
        matches!(self, Self::Output { sensitive: true } | Self::Export { sensitive: true })
            || context.has_sensitive_evaluated_inputs()
            || (self.is_returned_state() && context.has_sensitive_expression_inputs())
    }
}

#[test]
fn synthetic_adapter_tests_validate_full_input_before_get() {
    use crate::resources::resource_invoke::ResourceInvoke;
    use serde_json::json;

    let mut adapter = DscResource::new();
    adapter.type_name = "Test/SyntheticInputAdapter".parse().unwrap();
    adapter.kind = Kind::Adapter;
    adapter.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/SyntheticInputAdapter", "version": "1.0.0",
        "adapter": {"inputKind": "single"},
        "get": {"executable": "synthetic-test-must-not-invoke-get"}
    })).unwrap());
    let mut target = DscResource::new();
    target.type_name = "Test/SyntheticInputTarget".parse().unwrap();
    target.schema = Some(serde_json::from_value(json!({
        "type": "object", "required": ["name", "requiredValue"],
        "properties": {"name": {"type": "string"}, "requiredValue": {"type": "string"}},
        "x-dsc-getRequired": ["name"]
    })).unwrap());
    let mut context = Context::new();
    context.target_resource = Some(target);
    let input = r#"{"name":"test"}"#;
    for result in [adapter.test(input, &context), invoke_test(&adapter, input, &context)] {
        assert!(matches!(result, Err(DscError::Schema(_))), "{result:?}");
    }
}

#[test]
fn returned_adapter_state_uses_target_schema_instead_of_input_validator() {
    use serde_json::json;

    let mut adapter = DscResource::new();
    adapter.type_name = "Test/OutputAdapter".parse().unwrap();
    adapter.kind = Kind::Adapter;
    adapter.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/OutputAdapter", "version": "1.0.0",
        "adapter": {"inputKind": "single"},
        "validate": {"executable": "output-test-must-not-invoke-input-validator"}
    })).unwrap());
    let mut target = DscResource::new();
    target.type_name = "Test/OutputTarget".parse().unwrap();
    target.schema = Some(serde_json::from_value(json!({
        "type": "object", "required": ["name", "requiredValue"],
        "properties": {"name": {"type": "string"}, "requiredValue": {"type": "string"}},
        "x-dsc-outputSchema": {
            "type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}
        }
    })).unwrap());
    let mut context = Context::new();
    context.target_resource = Some(target);
    assert!(verify_json(&adapter, r#"{"name":"test"}"#, &context, ValidationKind::Output { sensitive: false }).is_ok());
    assert!(matches!(verify_json(&adapter, r#"{"name":1}"#, &context, ValidationKind::Output { sensitive: false }), Err(DscError::Schema(_))));
    assert!(verify_json(&adapter, r#"{"name":"test","requiredValue":"value"}"#, &context, ValidationKind::Export { sensitive: false }).is_ok());
    assert!(matches!(verify_json(&adapter, r#"{"name":"test"}"#, &context, ValidationKind::Export { sensitive: false }), Err(DscError::Schema(_))));
    for kind in [ValidationKind::Input, ValidationKind::GetFilter] {
        let error = verify_json(&adapter, r#"{"name":"test"}"#, &context, kind).unwrap_err();
        assert!(error.to_string().contains("output-test-must-not-invoke-input-validator"), "{error}");
    }
}

#[test]
#[cfg(unix)]
fn returned_adapter_state_compares_with_uncached_command_schema() {
    use serde_json::json;

    let mut adapter = DscResource::new();
    adapter.kind = Kind::Adapter;
    let schema = json!({
        "type": "object",
        "properties": {"name": {"type": "string"}, "secret": {"type": "string", "writeOnly": true}}
    });
    let actual = json!({"name": "test"});
    adapter.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/CommandSchemaAdapter", "version": "1.0.0",
        "adapter": {"inputKind": "single"},
        "schema": {"command": {"executable": "/bin/sh", "args": ["-c", "printf '%s' \"$1\"", "schema", schema.to_string()]}},
        "test": {"executable": "/bin/sh", "args": ["-c", "printf '%s' \"$1\"", "test", actual.to_string()], "return": "state"}
    })).unwrap());
    let mut target = DscResource::new();
    target.type_name = "Test/CommandSchemaTarget".parse().unwrap();
    let mut context = Context::new();
    context.target_resource = Some(target);
    let result = invoke_test(&adapter, r#"{"name":"test","secret":"write-only"}"#, &context).unwrap();
    let TestResult::Resource(result) = result else { panic!("expected a resource test result"); };
    assert!(result.in_desired_state, "{:?}", result.diff_properties);
    assert!(result.diff_properties.is_empty());
}

#[test]
fn output_diagnostics_retain_input_and_output_sensitivity_without_input_constraints() {
    use serde_json::json;
    let mut adapter = DscResource::new();
    adapter.kind = Kind::Adapter;
    adapter.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/SensitivityAdapter", "version": "1.0.0", "adapter": {"inputKind": "single"}
    })).unwrap());
    for input_sensitive in [false, true] {
        let mut target = DscResource::new();
        target.schema = Some(serde_json::from_value(json!({
            "type": "object", "required": ["desiredOnly"],
            "$defs": {"secret": {"type": "string", "writeOnly": input_sensitive}},
            "properties": {"credential": {"$ref": "#/$defs/secret"}},
            "x-dsc-outputSchema": {
                "$defs": {"secret": {"type": "integer", "writeOnly": !input_sensitive}},
                "properties": {"credential": {"$ref": "#/$defs/secret"}, "observed": {"type": "integer"}}
            }
        })).unwrap());
        let mut context = Context::new();
        context.target_resource = Some(target.clone());
        assert!(verify_json(&adapter, r#"{"credential":42}"#, &context, ValidationKind::Output { sensitive: false }).is_ok());
        let error = verify_json(&adapter, r#"{"credential":"output-canary"}"#, &context, ValidationKind::Output { sensitive: false })
            .unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("output-canary"), "{error}");

        context.set_resource_properties(&target, Some(serde_json::from_str(r#"{"credential":"echo-canary"}"#).unwrap()));
        let error = verify_json(&adapter, r#"{"observed":"echo-canary"}"#, &context, ValidationKind::Output { sensitive: false })
            .unwrap_err().to_string();
        assert_eq!(error.contains("echo-canary"), !input_sensitive, "{error}");
    }
}

#[test]
fn ordinary_and_full_adapter_synthetic_tests_do_not_add_input_validation() {
    use crate::resources::resource_invoke::ResourceInvoke;
    use serde_json::json;

    for full_adapter in [false, true] {
        let mut resource = DscResource::new();
        resource.type_name = "Test/SyntheticCompatibility".parse().unwrap();
        let mut manifest = json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/SyntheticCompatibility", "version": "1.0.0",
            "get": {"executable": "compatibility-test-must-invoke-get"},
            "validate": {"executable": "compatibility-test-must-not-add-validation"}
        });
        let mut context = Context::new();
        if full_adapter {
            resource.kind = Kind::Adapter;
            manifest["adapter"] = json!({"inputKind": "full"});
            context.target_resource = Some(DscResource::new());
        }
        resource.manifest = Some(serde_json::from_value(manifest).unwrap());
        for result in [resource.test("", &context), invoke_test(&resource, "", &context)] {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("compatibility-test-must-invoke-get"), "{error}");
        }
    }
}

pub(super) fn is_single_resource_adapter(resource: &DscResource, context: &Context) -> bool {
    context.target_resource.as_ref().is_some_and(|target| target.kind == Kind::Resource)
        && resource.manifest.as_ref().and_then(|manifest| manifest.adapter.as_ref())
            .is_some_and(|adapter| adapter.input_kind == AdapterInputKind::Single)
}

pub(super) fn validation_input_diagnostics(resource: &DscResource, input: &str, context: &Context, hide_values: bool) -> Value {
    if hide_values || context.has_sensitive_expression_inputs() {
        return Value::String(SECURE_VALUE_REDACTED.to_string());
    }
    if let Ok(value) = serde_json::from_str(input)
        && let Some(diagnostic) = classify_diagnostic_input(resource, &value, context) {
        return diagnostic;
    }
    Value::String(SECURE_VALUE_REDACTED.to_string())
}

fn classify_diagnostic_input(resource: &DscResource, value: &Value, context: &Context) -> Option<Value> {
    let target = if is_single_resource_adapter(resource, context) {
        context.target_resource.as_ref()
    } else if resource.kind == Kind::Resource {
        Some(resource)
    } else {
        None
    };
    let schema = input_diagnostic_schema(target?)?;
    let mut parser = crate::parser::Statement::new().ok()?;
    (!parser.value_may_use_sensitive_inputs(value, context)).then(|| redact_expression_inputs(value, &schema))
}

fn operation_input_is_sensitive(resource: &DscResource, target: &DscResource, input: &str, context: &Context) -> bool {
    context.sensitive_invocation_arguments.load(std::sync::atomic::Ordering::Relaxed)
        || context.has_sensitive_resource_inputs(target)
        || (!input.is_empty() && serde_json::from_str::<Value>(input).map_or(true, |value| {
            classify_diagnostic_input(resource, &value, context).as_ref() != Some(&value)
        }))
}

#[test]
fn operation_classification_keeps_earlier_argument_sensitivity() {
    let mut resource = DscResource::new();
    resource.schema = serde_json::json!({"type": "object"}).as_object().cloned();
    let context = Context::new();
    let input = r#"{"name":"public"}"#;
    assert!(!operation_input_is_sensitive(&resource, &resource, input, &context));
    assert!(crate::resources::resource_invoke::expression_args_are_sensitive(
        std::iter::once(r#"[json('{"secureString":"private-argument"}').secureString]"#), &context,
    ));
    assert!(operation_input_is_sensitive(&resource, &resource, input, &context));
}

fn get_args_are_sensitive(args: Option<&[GetArgKind]>, context: &Context) -> bool {
    crate::resources::resource_invoke::expression_args_are_sensitive(args.into_iter().flatten().filter_map(|arg| match arg {
        GetArgKind::Expression { expression, .. } => Some(expression.as_str()),
        _ => None,
    }), context)
}

fn set_delete_args_are_sensitive(args: Option<&[SetDeleteArgKind]>, context: &Context) -> bool {
    crate::resources::resource_invoke::expression_args_are_sensitive(args.into_iter().flatten().filter_map(|arg| match arg {
        SetDeleteArgKind::Expression { expression, .. } => Some(expression.as_str()),
        _ => None,
    }), context)
}

fn validation_input_is_sensitive(resource: &DscResource, input: &str, context: &Context) -> bool {
    get_args_are_sensitive(resource.manifest.as_ref().and_then(|manifest| manifest.validate.as_ref())
        .and_then(|validate| validate.args.as_deref()), context)
        || serde_json::from_str::<Value>(input).map_or(true, |value| {
        validation_input_diagnostics(resource, input, context, false) != value
    })
}

#[test]
#[cfg(unix)]
fn direct_resource_get_redacts_stderr_for_sensitive_filter() {
    use crate::resources::resource_invoke::ResourceInvoke;
    use serde_json::json;

    let mut resource = DscResource::new();
    resource.type_name = "Test/DirectDiagnostic".parse().unwrap();
    resource.kind = Kind::Resource;
    resource.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/DirectDiagnostic", "version": "1.0.0",
        "schema": {"embedded": {"type": "object", "properties": {"token": {"writeOnly": true}, "name": {"type": "string"}}}},
        "get": {"executable": "/bin/sh", "args": ["-c", "IFS= read -r line; printf '%s\\n' \"$line\" >&2; exit 1"], "input": "stdin"}
    })).unwrap());
    let context = Context::new();
    for (filter, visible) in [
        (r#"{"token":"direct-diagnostic-canary"}"#, false),
        (r#"{"name":"direct-diagnostic-canary"}"#, true),
    ] {
        let error = resource.get(filter, &context).unwrap_err();
        assert!(matches!(error, DscError::Command(_, 1, _)), "{error}");
        assert_eq!(error.to_string().contains("direct-diagnostic-canary"), visible, "{error}");
    }

    resource.manifest.as_mut().unwrap().get.as_mut().unwrap().args = Some(serde_json::from_value(json!([
        "-c", "printf '%s\\n' \"$1\" >&2; exit 1", "get",
        {"expression": "[json('{\"secureString\":\"private-argument-canary\"}').secureString]", "mandatory": true}
    ])).unwrap());
    let error = resource.get("", &context).unwrap_err();
    assert!(matches!(error, DscError::Command(_, 1, _)), "{error}");
    assert!(!error.to_string().contains("private-argument-canary"), "{error}");
}

fn validation_failure(resource: &DscResource, input: &str, context: &Context, hide_values: bool, result: ValidateResult) -> DscError {
    let reason = if hide_values || validation_input_is_sensitive(resource, input, context) {
        t!("dscresources.commandResource.sensitiveSchemaErrorMessage").to_string()
    } else {
        result.reason
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| t!("dscresources.commandResource.resourceInvalidJson").to_string())
    };
    DscError::Validation(reason)
}

#[test]
fn validator_argument_sensitivity_redacts_failure_reason() {
    use serde_json::json;
    let mut resource = DscResource::new();
    resource.schema = json!({"type": "object"}).as_object().cloned();
    resource.manifest = Some(serde_json::from_value(json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
        "type": "Test/ValidatorArgument", "version": "1.0.0",
        "validate": {"executable": "validator", "args": [
            {"expression": "[json('{\"secureString\":\"private-validator-argument\"}').secureString]"}
        ]}
    })).unwrap());
    let context = Context::new();
    let result = ValidateResult { valid: false, reason: Some("private-validator-argument".to_string()) };
    let error = validation_failure(&resource, r#"{"name":"public"}"#, &context, false, result).to_string();
    assert!(error.contains("redacted"), "{error}");
    assert!(!error.contains("private-validator-argument"), "{error}");
}

#[test]
fn configuration_validation_traces_mask_sensitive_and_unclassified_inputs() {
    use serde_json::json;

    let mut resource = DscResource::new();
    resource.kind = Kind::Resource;
    let context = Context::new();
    let input = r#"{"token":"private-canary","name":"public"}"#;
    let hidden = json!(SECURE_VALUE_REDACTED);
    assert_eq!(validation_input_diagnostics(&resource, input, &context, false), hidden);

    resource.schema = json!({"properties": {"token": {"writeOnly": true}}}).as_object().cloned();
    assert_eq!(validation_input_diagnostics(&resource, input, &context, false),
        json!({"token": SECURE_VALUE_REDACTED, "name": "public"}));
    for input in [r#"{"name":"[json('{\"secureString\":\"private-canary\"}').secureString]"}"#, "{\"name\":"] {
        assert_eq!(validation_input_diagnostics(&resource, input, &context, false), hidden);
    }
    for (input, hide_values, redacted) in [(input, false, true), (r#"{"name":"public"}"#, true, true), (r#"{"name":"public"}"#, false, false)] {
        let result = ValidateResult { valid: false, reason: Some("validator-canary".to_string()) };
        let error = validation_failure(&resource, input, &context, hide_values, result).to_string();
        assert_eq!(error.contains("validator-canary"), !redacted, "{error}");
    }
    assert_eq!(validation_input_diagnostics(&resource, input, &context, true), hidden);
    let mut sensitive_context = context.clone();
    sensitive_context.insert_reference("prior".to_string(), json!({"token": {"secureString": "private-canary"}}), false);
    assert_eq!(validation_input_diagnostics(&resource, input, &sensitive_context, false),
        json!({"token": SECURE_VALUE_REDACTED, "name": "public"}));
    assert_eq!(validation_input_diagnostics(&resource,
        r#"{"name":"[reference('prior').token]"}"#, &sensitive_context, false), hidden);
    resource.schema = json!({"type": "object"}).as_object().cloned();
    let mut export_context = Context::new();
    export_context.set_properties(serde_json::from_str(input).unwrap(), true);
    assert!(!export_context.has_sensitive_evaluated_inputs());
    assert_eq!(validation_input_diagnostics(&resource, input, &export_context, false), hidden);
    let result = ValidateResult { valid: false, reason: Some("invalid filter: private-canary".to_string()) };
    let error = validation_failure(&resource, input, &export_context, false, result).to_string();
    assert!(!error.contains("private-canary"), "{error}");
    for kind in [Kind::Group, Kind::Importer] {
        resource.kind = kind;
        assert_eq!(validation_input_diagnostics(&resource, input, &context, false), hidden);
    }
}

fn verify_json(resource: &DscResource, json: &str, context: &Context, validation_kind: ValidationKind) -> Result<(), DscError> {
    let Some(manifest) = &resource.manifest else {
        return Err(DscError::MissingManifest(resource.type_name.to_string()));
    };

    // An adapter's input validator does not define the target's returned-state contract.
    let adapter_output = is_single_resource_adapter(resource, context) && validation_kind.is_returned_state();
    if manifest.validate.is_some() && !adapter_output {
        let hide_values = validation_kind.hide_values(context);
        let result = invoke_validate_with_diagnostics(resource, json, context, hide_values)?;
        if result.valid {
            return Ok(());
        }

        return Err(validation_failure(resource, json, context, hide_values, result));
    }

    verify_json_with_schema(resource, json, context, validation_kind, get_schema(resource, context)?)
}

fn verify_json_with_schema(resource: &DscResource, json: &str, context: &Context, validation_kind: ValidationKind, schema: String) -> Result<(), DscError> {
    let variant = match (is_single_resource_adapter(resource, context), validation_kind) {
        (true, ValidationKind::GetFilter) => SchemaVariant::AdapterGetFilter,
        (true, ValidationKind::Output { .. }) => SchemaVariant::AdapterOutput,
        _ => SchemaVariant::Original,
    };
    let compiled = context.schema_validators.get_or_compile(schema, variant)?;
    let json: Value = if validation_kind.is_returned_state() {
        parse_resource_output(json, validation_kind.hide_values(context))?
    } else {
        serde_json::from_str(json)?
    };
    let diagnostic = || {
        if validation_kind.hide_values(context) {
            Value::String(SECURE_VALUE_REDACTED.to_string())
        } else if validation_kind.is_returned_state() {
            redact_with_schemas(&json, [&compiled.schema])
        } else if !is_single_resource_adapter(resource, context)
            && crate::configure::has_unclassified_input_envelope(resource) {
            Value::String(SECURE_VALUE_REDACTED.to_string())
        } else {
            redact_expression_inputs(&json, &compiled.schema)
        }
    };
    trace!("{}", t!("dscresources.commandResource.verifyJson", resource = resource.type_name,
        json = diagnostic() : {:?}));
    if let Err(err) = compiled.validator.validate(&json) {
        return Err(DscError::Schema(schema_error_with_diagnostic_view(&err, &json, &diagnostic())));
    }

    Ok(())
}

fn json_to_hashmap(json: &str) -> Result<HashMap<String, String>, DscError> {
    let mut map = HashMap::new();
    let json: Value = serde_json::from_str(json)?;
    if let Value::Object(obj) = json {
        for (key, value) in obj {
            match value {
                Value::String(s) => {
                    map.insert(key, s);
                },
                Value::Bool(b) => {
                    map.insert(key, b.to_string());
                },
                Value::Number(n) => {
                    map.insert(key, n.to_string());
                },
                Value::Array(a) => {
                    // only array of number or strings is supported
                    let mut array = Vec::new();
                    for v in a {
                        match v {
                            Value::String(s) => {
                                array.push(s);
                            },
                            Value::Number(n) => {
                                array.push(n.to_string());
                            },
                            _ => {
                                return Err(DscError::Operation(t!("dscresources.commandResource.invalidArrayKey", key = key).to_string()));
                            },
                        }
                    }
                    map.insert(key, array.join(","));
                },
                Value::Null => {
                    // ignore null values
                },
                Value::Object(_) => {
                    return Err(DscError::Operation(t!("dscresources.commandResource.invalidKey", key = key).to_string()));
                },
            }
        }
    }
    Ok(map)
}

/// Log output from a process as traces.
///
/// # Arguments
///
/// * `process_name` - The name of the process
/// * `process_id` - The ID of the process
/// * `trace_line` - The stderr line from the process
pub fn log_stderr_line<'a>(process_id: &u32, trace_line: &'a str) -> &'a str
{
    if !trace_line.is_empty()
    {
        if let Ok(trace_object) = serde_json::from_str::<Trace>(trace_line) {
            let mut include_target = trace_object.level == TraceLevel::Debug || trace_object.level == TraceLevel::Trace;
            let target = if let Some(t) = trace_object.target.as_deref() { t } else {
                include_target = false;
                ""
            };
            let line_number = if let Some(l) = trace_object.line_number { l } else {
                include_target = false;
                0
            };
            let trace_message = if include_target {
                t!(
                    "dscresources.commandResource.processTraceWithTarget",
                    process_id = process_id,
                    target = target,
                    line_number = line_number,
                    message = trace_object.fields.message
                ).to_string()
            } else {
                t!(
                    "dscresources.commandResource.processTrace",
                    process_id = process_id,
                    message = trace_object.fields.message
                ).to_string()
            };
            match trace_object.level {
                TraceLevel::Error => {
                    error!(trace_message);
                },
                TraceLevel::Warn => {
                    warn!(trace_message);
                },
                TraceLevel::Info => {
                    info!(trace_message);
                },
                TraceLevel::Debug => {
                    debug!(trace_message);
                },
                TraceLevel::Trace => {
                    trace!(trace_message);
                },
            }
        }
        else if let Ok(json_obj) = serde_json::from_str::<Value>(trace_line) {
            if let Some(msg) = json_obj.get("error") {
                error!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = msg.as_str().unwrap_or_default()));
            } else if let Some(msg) = json_obj.get("warn") {
                warn!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = msg.as_str().unwrap_or_default()));
            } else if let Some(msg) = json_obj.get("info") {
                info!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = msg.as_str().unwrap_or_default()));
            } else if let Some(msg) = json_obj.get("debug") {
                debug!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = msg.as_str().unwrap_or_default()));
            } else if let Some(msg) = json_obj.get("trace") {
                trace!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = msg.as_str().unwrap_or_default()));
            } else {
                // the line is a valid json, but not one of standard trace lines - return it as filtered stderr_line
                trace!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = trace_line));
                return trace_line;
            }
        } else {
            // the line is not a valid json - return it as filtered stderr_line
            trace!("{}", t!("dscresources.commandResource.processTrace", process_id = process_id, message = trace_line));
            return trace_line;
        }
    }

    ""
}

pub(super) fn log_redacted_stderr_line(line: &str, message: &str, fallback_level: TraceLevel) {
    if line.is_empty() {
        return;
    }
    let level = serde_json::from_str::<Trace>(line).ok().map(|trace| trace.level)
        .or_else(|| {
            let value: Value = serde_json::from_str(line).ok()?;
            [("error", TraceLevel::Error), ("warn", TraceLevel::Warn), ("info", TraceLevel::Info),
                ("debug", TraceLevel::Debug), ("trace", TraceLevel::Trace)]
                .into_iter().find_map(|(key, level)| value.get(key).map(|_| level))
        });
    match level.unwrap_or(fallback_level) {
        TraceLevel::Error => error!("{message}"),
        TraceLevel::Warn => warn!("{message}"),
        TraceLevel::Info => info!("{message}"),
        TraceLevel::Debug => debug!("{message}"),
        TraceLevel::Trace => trace!("{message}"),
    }
}

pub(crate)fn validate_security_context(target_resource: Option<&DscResource>, required_security_context: &Option<SecurityContextKind>, resource_type: &str, operation: &Operation) -> Result<(), DscError> {
    if let Some(resource) = target_resource && let Some(adapted_manifest) = &resource.adapted_manifest {
        let require_security_context = match operation {
            Operation::Get => {
                if let Some(get) = &adapted_manifest.get {
                    &get.require_security_context
                } else {
                    // if adapted manifest does not have get, fall back to original manifest
                    &None
                }
            },
            Operation::Set => {
                if let Some(set) = &adapted_manifest.set {
                    &set.require_security_context
                } else {
                    // if adapted manifest does not have get, fall back to original manifest
                    &None
                }
            },
            Operation::Delete => {
                if let Some(delete) = &adapted_manifest.delete {
                    &delete.require_security_context
                } else {
                    // if adapted manifest does not have get, fall back to original manifest
                    &None
                }
            },
            Operation::Test => {
                if let Some(test) = &adapted_manifest.test {
                    &test.require_security_context
                } else {
                    // if adapted manifest does not have get, fall back to original manifest
                    &None
                }
            },
            Operation::Export => {
                if let Some(export) = &adapted_manifest.export {
                    &export.require_security_context
                } else {
                    // if adapted manifest does not have get, fall back to original manifest
                    &None
                }
            },
            Operation::Invoke => {
                return Err(DscError::NotSupported(t!("dscresources.commandResource.invokeNotSupportedForResources").to_string()));
            }
        };
        if require_security_context.is_some() {
            return validate_security_context(None, require_security_context, &resource.type_name, operation);
        }
    }
    match required_security_context {
        Some(SecurityContextKind::Elevated) => {
            if get_security_context() != SecurityContext::Admin {
                return Err(DscError::SecurityContext(t!("dscresources.commandResource.securityContextRequired", operation = operation, resource = resource_type, context = "elevated").to_string()));
            }
        },
        Some(SecurityContextKind::Restricted) => {
            if get_security_context() != SecurityContext::User {
                return Err(DscError::SecurityContext(t!("dscresources.commandResource.securityContextRequired", operation = operation, resource = resource_type, context = "restricted").to_string()));
            }
        },
        None | Some(SecurityContextKind::Current) => {
            // no specific context required, so allow any context
        },
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, ValueEnum)]
pub enum TraceLevel {
    #[serde(rename = "ERROR")]
    Error,
    #[serde(rename = "WARN")]
    Warn,
    #[serde(rename = "INFO")]
    Info,
    #[serde(rename = "DEBUG")]
    Debug,
    #[serde(rename = "TRACE")]
    Trace,
}

#[derive(Deserialize)]
struct Fields {
    message: String,
}

#[derive(Deserialize)]
struct Trace {
    #[serde(rename = "timestamp")]
    _timestamp: String,
    level: TraceLevel,
    fields: Fields,
    target: Option<String>,
    // `tracing` crate uses snake_case, but we can allow for camelCase to be consistent with JSON
    #[serde(alias = "lineNumber")]
    line_number: Option<u32>,
    #[serde(rename = "span")]
    _span: Option<HashMap<String, Value>>,
    #[serde(rename = "spans")]
    _spans: Option<Vec<HashMap<String, Value>>>,
}
