// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::Value;

#[cfg(windows)]
use crate::types::AuditError;

#[cfg(windows)]
fn audit_error(error: AuditError) -> RpcError {
    match error {
        AuditError::InvalidInput(_) => RpcError::invalid_params(error),
        AuditError::ElevationRequired | AuditError::Audit(_) => RpcError::resource(error),
    }
}

#[derive(Clone, Copy)]
enum Target {
    Subcategory,
    SubcategoryList,
    Option,
}

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    // Resource type names are case-insensitive, like DSC discovery.
    let target = [
        ("Microsoft.Windows/AuditPolicy", Target::Subcategory),
        ("Microsoft.Windows/AuditPolicyList", Target::SubcategoryList),
        ("Microsoft.Windows/AuditPolicyOption", Target::Option),
    ].into_iter()
        .find_map(|(name, target)| name.eq_ignore_ascii_case(&params.resource_type).then_some(target))
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)))?;
    let operation = params.operation;
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Export) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    // Only set can be previewed; every other operation never changes the system.
    let what_if = operation == Operation::Set && params.execution_type == ExecutionType::WhatIf;
    // Export doesn't support filtering, so any properties are ignored just like the CLI does.
    let properties = if operation == Operation::Export {
        Value::Null
    } else {
        params.properties.map(Value::Object)
            .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?
    };
    // The schema requires at least one entry, but direct protocol clients skip schema validation.
    if matches!(target, Target::SubcategoryList)
        && properties.get("policies").and_then(Value::as_array).is_some_and(Vec::is_empty)
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.emptyPolicies")));
    }
    run(target, operation, properties, what_if)
}

fn parse<T: serde::de::DeserializeOwned>(properties: Value) -> Result<T, RpcError> {
    serde_json::from_value(properties).map_err(RpcError::invalid_params)
}

#[cfg(windows)]
fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(RpcError::internal)
}

#[cfg(windows)]
fn run(target: Target, operation: Operation, properties: Value, what_if: bool) -> Result<Value, RpcError> {
    use crate::{audit, options, types::{AuditPolicy, AuditPolicyList, AuditPolicyOption}};

    match (target, operation) {
        (Target::Subcategory, Operation::Get) => to_value(&audit::get_audit_policy(&parse::<AuditPolicy>(properties)?).map_err(audit_error)?),
        (Target::Subcategory, Operation::Set) => to_value(&audit::set_audit_policy(&parse::<AuditPolicy>(properties)?, what_if).map_err(audit_error)?),
        (Target::Subcategory, _) => to_value(&audit::export_audit_policies().map_err(audit_error)?),
        (Target::SubcategoryList, Operation::Get) => to_value(&audit::get_audit_policy_list(&parse::<AuditPolicyList>(properties)?).map_err(audit_error)?),
        (Target::SubcategoryList, Operation::Set) => to_value(&audit::set_audit_policy_list(&parse::<AuditPolicyList>(properties)?, what_if).map_err(audit_error)?),
        (Target::SubcategoryList, _) => to_value(&[audit::export_audit_policy_list().map_err(audit_error)?]),
        (Target::Option, Operation::Get) => to_value(&options::get_option(&parse::<AuditPolicyOption>(properties)?).map_err(audit_error)?),
        (Target::Option, Operation::Set) => to_value(&options::set_option(&parse::<AuditPolicyOption>(properties)?, what_if).map_err(audit_error)?),
        (Target::Option, _) => to_value(&options::export_options().map_err(audit_error)?),
    }
}

#[cfg(not(windows))]
fn run(target: Target, operation: Operation, properties: Value, _what_if: bool) -> Result<Value, RpcError> {
    use crate::types::{AuditPolicy, AuditPolicyList, AuditPolicyOption};

    // Validate the input so protocol behavior matches Windows up to the point where the OS is used.
    if operation != Operation::Export {
        match target {
            Target::Subcategory => { parse::<AuditPolicy>(properties)?; },
            Target::SubcategoryList => { parse::<AuditPolicyList>(properties)?; },
            Target::Option => { parse::<AuditPolicyOption>(properties)?; },
        }
    }
    Err(RpcError::resource(t!("main.windowsOnly")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn invoke_json(params: Value) -> Result<Value, RpcError> {
        invoke(serde_json::from_value(params).unwrap())
    }

    #[test]
    fn rejects_unsupported_operations_and_resources() {
        let valid = json!({"operation": "get", "executionType": "actual",
            "resourceType": "Microsoft.Windows/AuditPolicy", "properties": {"subcategory": "Logon"}});
        for (field, value) in [
            ("operation", json!("test")), ("operation", json!("delete")), ("operation", json!("schema")),
            ("resourceType", json!("Microsoft.Windows/Registry")),
            ("properties", json!({"subcategory": "Logon", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(invoke_json(params).err().map(|err| err.code), Some(-32602), "{field}");
        }
        let mut params = valid;
        params.as_object_mut().unwrap().remove("properties");
        assert_eq!(invoke_json(params).err().map(|err| err.code), Some(-32602));
    }

    #[test]
    fn rejects_properties_that_do_not_match_each_resource_type() {
        for (resource_type, properties) in [
            ("Microsoft.Windows/AuditPolicy", json!({"name": "CrashOnAuditFail"})),
            ("Microsoft.Windows/AuditPolicyList", json!({"policies": {}})),
            ("Microsoft.Windows/AuditPolicyOption", json!({"subcategory": "Logon"})),
        ] {
            let result = invoke_json(json!({"operation": "set", "executionType": "whatIf",
                "resourceType": resource_type, "properties": properties}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602), "{resource_type}");
        }
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        for resource_type in ["microsoft.windows/auditpolicy", "MICROSOFT.WINDOWS/AUDITPOLICYOPTION"] {
            let result = invoke_json(json!({"operation": "get", "executionType": "actual",
                "resourceType": resource_type, "properties": {"unknown": true}}));
            // Properties are validated only after the resource type is accepted.
            let err = result.err().unwrap();
            assert!(!err.message.contains(resource_type), "{resource_type}: {}", err.message);
        }
    }

    #[test]
    fn rejects_empty_policy_lists() {
        for (operation, execution) in [("get", "actual"), ("set", "actual"), ("set", "whatIf")] {
            let result = invoke_json(json!({"operation": operation, "executionType": execution,
                "resourceType": "Microsoft.Windows/AuditPolicyList", "properties": {"policies": []}}));
            let err = result.err().unwrap();
            assert_eq!(err.code, -32602);
            assert_eq!(err.message, t!("jsonrpc.emptyPolicies"));
        }
    }
}
