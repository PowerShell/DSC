// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::Value;

#[cfg(windows)]
use crate::service;
use crate::types::WindowsService;

const RESOURCE_TYPE: &str = "Microsoft.Windows/Service";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedResource",
            resource = params.resource_type
        )));
    }
    match params.operation {
        Operation::Export => export(),
        Operation::Get | Operation::Set => {
            let properties = params
                .properties
                .map(Value::Object)
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.missingProperties")))?;
            let input: WindowsService =
                serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
            if params.operation == Operation::Get {
                get(&input)
            } else {
                set(&input, params.execution_type == ExecutionType::WhatIf)
            }
        }
        operation => Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedOperation",
            operation = operation.as_str()
        ))),
    }
}

#[cfg(windows)]
fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(RpcError::internal)
}

#[cfg(windows)]
fn get(input: &WindowsService) -> Result<Value, RpcError> {
    to_value(&service::get_service(input).map_err(RpcError::resource)?)
}

#[cfg(windows)]
fn set(input: &WindowsService, what_if: bool) -> Result<Value, RpcError> {
    // Match the CLI's what-if routing so `_exist: false` previews a delete.
    let result = if what_if && matches!(input.exist, Some(false)) {
        service::what_if_delete_service(input)
    } else {
        service::set_service(input, what_if)
    };
    to_value(&result.map_err(RpcError::resource)?)
}

#[cfg(windows)]
fn export() -> Result<Value, RpcError> {
    to_value(&service::export_services().map_err(RpcError::resource)?)
}

#[cfg(not(windows))]
fn get(_input: &WindowsService) -> Result<Value, RpcError> {
    Err(RpcError::resource(t!("main.windowsOnly")))
}

#[cfg(not(windows))]
fn set(_input: &WindowsService, _what_if: bool) -> Result<Value, RpcError> {
    Err(RpcError::resource(t!("main.windowsOnly")))
}

#[cfg(not(windows))]
fn export() -> Result<Value, RpcError> {
    Err(RpcError::resource(t!("main.windowsOnly")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(operation: Operation, resource_type: &str, properties: Value) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: resource_type.into(),
            properties: properties.as_object().cloned(),
            context: Default::default(),
        }
    }

    #[test]
    fn rejects_unsupported_operations_resources_and_properties() {
        for (operation, resource_type, properties) in [
            (Operation::Delete, RESOURCE_TYPE, json!({"name": "wuauserv"})),
            (Operation::Test, RESOURCE_TYPE, json!({"name": "wuauserv"})),
            (Operation::Schema, RESOURCE_TYPE, Value::Null),
            (Operation::Get, "Microsoft.Windows/Registry", json!({"name": "wuauserv"})),
            (Operation::Get, RESOURCE_TYPE, Value::Null),
            (Operation::Set, RESOURCE_TYPE, Value::Null),
            (Operation::Get, RESOURCE_TYPE, json!({"status": "Unknown"})),
            (Operation::Set, RESOURCE_TYPE, json!({"name": "Spooler", "startTyp": "Disabled"})),
        ] {
            let error = invoke(params(operation, resource_type, properties)).unwrap_err();
            assert_eq!(error.code, -32602);
        }
    }

    #[test]
    fn matches_resource_type_case_insensitively() {
        let error = invoke(params(Operation::Delete, &RESOURCE_TYPE.to_lowercase(), Value::Null)).unwrap_err();
        assert_eq!(error.message, t!("jsonrpc.unsupportedOperation", operation = "delete"));
    }
}
