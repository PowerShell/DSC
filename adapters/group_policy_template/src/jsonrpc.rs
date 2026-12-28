// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::Value;

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    let operation = params.operation;
    if !matches!(operation, Operation::Get | Operation::Set) || params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    let Some(path) = params.context.target_resource.as_ref()
        .and_then(|target| target.get("path"))
        .and_then(Value::as_str) else {
        return Err(RpcError::invalid_params(t!("jsonrpc.missingTargetResource")));
    };
    let input = match params.properties {
        Some(properties) => Value::Object(properties).to_string(),
        None if operation == Operation::Get => String::new(),
        None => return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties"))),
    };
    invoke_operation(operation, &input, &params.resource_type, path)
}

#[cfg(windows)]
fn invoke_operation(operation: Operation, input: &str, resource_type: &str, resource_path: &str) -> Result<Value, RpcError> {
    let lines = if operation == Operation::Get {
        crate::registry::get(input, resource_type, resource_path)
    } else {
        crate::registry::set(input, resource_type, resource_path)
    }.map_err(|err| if err.is_input_error() {
        RpcError::invalid_params(err)
    } else {
        RpcError::resource(err)
    })?;
    let line = lines.first().ok_or_else(|| RpcError::internal(t!("jsonrpc.missingResult")))?;
    serde_json::from_str(line).map_err(RpcError::internal)
}

#[cfg(not(windows))]
fn invoke_operation(_operation: Operation, _input: &str, _resource_type: &str, _resource_path: &str) -> Result<Value, RpcError> {
    Err(RpcError::resource(t!("main.windowsOnly")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(value: Value) -> InvokeParams {
        serde_json::from_value(value).unwrap()
    }

    fn valid() -> Value {
        json!({"operation": "set", "executionType": "actual", "resourceType": "GPO.Test/Category",
            "properties": {}, "context": {"targetResource": {"path": "test.admx"}}})
    }

    #[test]
    fn rejects_invalid_invocations() {
        for (field, value) in [
            ("operation", json!("test")), ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("whatIf")),
            ("context", json!({})), ("context", json!({"targetResource": null})),
            ("context", json!({"targetResource": {"path": 1}})),
        ] {
            let mut request = valid();
            request[field] = value;
            assert_eq!(invoke(params(request)).unwrap_err().code, -32602, "{field}");
        }
        let mut request = valid();
        request.as_object_mut().unwrap().remove("properties");
        assert_eq!(invoke(params(request)).unwrap_err().code, -32602);
    }

    #[test]
    fn serves_lifecycle_through_shared_server() {
        let mut request = valid();
        request["operation"] = json!("test");
        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersions": [1]}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "dsc_invoke", "params": request}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ].iter().map(|r| format!("{r}\n")).collect::<String>();
        let mut output = Vec::new();
        dsc_lib_jsonrpc::serve(std::io::Cursor::new(input), &mut output, |p, _| invoke(p)).unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["error"]["code"], -32602);
        assert_eq!(responses[2]["result"], Value::Null);
    }
}
