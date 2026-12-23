// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Value, json};

const RESOURCE_TYPE: &str = "Microsoft.Windows/UpdateList";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if params.resource_type != RESOURCE_TYPE {
        return Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedResource",
            resource = params.resource_type
        )));
    }
    let operation = params.operation;
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Export) {
        return Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedOperation",
            operation = operation.as_str()
        )));
    }
    let input = match params.properties {
        Some(properties) => Value::Object(properties).to_string(),
        None if operation == Operation::Export => String::new(),
        None => return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties"))),
    };
    let output = run_operation(operation, &input, params.execution_type == ExecutionType::WhatIf)?;
    let result: Value = serde_json::from_str(&output).map_err(RpcError::internal)?;
    if operation == Operation::Export {
        return Ok(json!([result]));
    }
    Ok(result)
}

#[cfg(windows)]
fn run_operation(operation: Operation, input: &str, what_if: bool) -> Result<String, RpcError> {
    use crate::windows_update::{handle_export, handle_get, handle_set};
    use windows::Win32::Foundation::E_INVALIDARG;

    let result = match operation {
        Operation::Get => handle_get(input),
        Operation::Set => handle_set(input, what_if),
        _ => handle_export(input),
    };
    result.map_err(|err| {
        if err.code() == E_INVALIDARG {
            RpcError::invalid_params(err)
        } else {
            RpcError::resource(err)
        }
    })
}

#[cfg(not(windows))]
fn run_operation(_operation: Operation, _input: &str, _what_if: bool) -> Result<String, RpcError> {
    Err(RpcError::resource(t!("main.windowsUpdateOnlySupported")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn rejects_unsupported_invocations() {
        let properties = json!({"updates": [{"title": "Update"}]});
        for (operation, resource_type, properties) in [
            (Operation::Test, RESOURCE_TYPE, properties.clone()),
            (Operation::Delete, RESOURCE_TYPE, properties.clone()),
            (Operation::Schema, RESOURCE_TYPE, properties.clone()),
            (Operation::Get, "Microsoft.Windows/Registry", properties.clone()),
            (Operation::Get, RESOURCE_TYPE, Value::Null),
            (Operation::Set, RESOURCE_TYPE, Value::Null),
        ] {
            let error = invoke(params(operation, resource_type, properties)).unwrap_err();
            assert_eq!(error.code, -32602);
        }
    }

    #[cfg(windows)]
    #[test]
    fn returns_invalid_params_for_handler_validation_errors() {
        let error = invoke(params(Operation::Get, RESOURCE_TYPE, json!({"updates": []}))).unwrap_err();
        assert_eq!(error.code, -32602);
    }
}
