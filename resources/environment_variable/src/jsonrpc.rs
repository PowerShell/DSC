// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Value, json};

use crate::{EXIT_INVALID_ARGS, EXIT_INVALID_INPUT, InputKind, OperationOutput};

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    let kind = match params.resource_type.to_ascii_lowercase().as_str() {
        "microsoft.windows/environmentvariable" => InputKind::Scalar,
        "microsoft.windows/environmentpathvariable" => InputKind::Path,
        "microsoft.windows/environmentvariablelist" => InputKind::List,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type))),
    };
    let operation = params.operation;
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Test | Operation::Export) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    // The manifests don't declare native what-if, so DSC synthesizes it from test.
    if params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.whatIfNotSupported")));
    }
    let input = match params.properties {
        Some(properties) => Some(Value::Object(properties).to_string()),
        None if operation == Operation::Export => None,
        None => return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties"))),
    };
    match crate::run(operation.as_str(), kind, input) {
        Ok(OperationOutput::State(state)) => Ok(state),
        Ok(OperationOutput::Test { actual_state, diff }) => Ok(json!({"actualState": actual_state, "diff": diff})),
        Ok(OperationOutput::Export(instances)) => Ok(Value::Array(instances)),
        Err((message, exit_code)) => {
            let code = if matches!(exit_code, EXIT_INVALID_ARGS | EXIT_INVALID_INPUT) { -32602 } else { -32000 };
            Err(RpcError::new(code, message))
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke_json(params: Value) -> Result<Value, RpcError> {
        invoke(serde_json::from_value(params).unwrap())
    }

    fn serve(requests: &[Value]) -> Vec<Value> {
        let input = requests.iter().map(|request| format!("{request}\n")).collect::<String>();
        let mut output = Vec::new();
        dsc_lib_jsonrpc::serve(std::io::Cursor::new(input), &mut output, |params, _| invoke(params)).unwrap();
        String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    #[test]
    fn rejects_invalid_invocations_and_continues() {
        let valid = json!({"operation": "set", "executionType": "actual",
            "resourceType": "Microsoft.Windows/EnvironmentVariable",
            "properties": {"name": "DSC_JsonRpc", "value": "text"}});
        let mut requests = vec![json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersions": [1]}})];
        let mut cases = vec![
            ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("invalid")), ("executionType", json!("whatIf")),
            ("resourceType", json!("Microsoft.Windows/Registry")), ("properties", json!([])),
            ("properties", Value::Null), ("properties", json!({"name": "DSC_JsonRpc"})),
            ("properties", json!({"name": "DSC_JsonRpc", "value": "text", "unknown": true})),
        ];
        for (field, value) in cases.drain(..) {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(json!({"jsonrpc": "2.0", "id": 2, "method": "dsc_invoke", "params": params}));
        }
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("properties");
        requests.push(json!({"jsonrpc": "2.0", "id": 3, "method": "dsc_invoke", "params": missing}));
        requests.extend([
            json!({"jsonrpc": "2.0", "id": 100, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ]);
        let responses = serve(&requests);
        assert_eq!(responses.len(), 12);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        for response in &responses[1..11] {
            assert_eq!(response["error"]["code"], -32602, "{response}");
            assert!(response.get("result").is_none());
        }
        assert_eq!(responses[11]["result"], Value::Null);
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        let error = invoke_json(json!({"operation": "get", "executionType": "actual",
            "resourceType": "microsoft.windows/ENVIRONMENTPATHVARIABLE",
            "properties": {"name": "Path", "value": "not-an-array"}})).err().unwrap();
        assert_eq!(error.code, -32602);
        assert!(!error.message.contains("Unsupported JSON-RPC resource type"));
    }

    #[test]
    fn validates_input_shape_for_each_resource_type() {
        for (resource_type, properties) in [
            ("Microsoft.Windows/EnvironmentPathVariable", json!({"name": "Path", "value": "not-an-array"})),
            ("Microsoft.Windows/EnvironmentVariableList", json!({"environmentVariables": []})),
            ("Microsoft.Windows/EnvironmentVariableList", json!({"name": "Scalar"})),
        ] {
            let result = invoke_json(json!({"operation": "get", "executionType": "actual",
                "resourceType": resource_type, "properties": properties}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602));
        }
        let result = invoke_json(json!({"operation": "export", "executionType": "actual",
            "resourceType": "Microsoft.Windows/EnvironmentPathVariable",
            "properties": {"name": "Path", "delimiter": ""}}));
        assert_eq!(result.err().map(|err| err.code), Some(-32602));
    }

    #[cfg(not(windows))]
    #[test]
    fn reports_valid_operations_as_resource_errors_off_windows() {
        for (operation, properties) in [
            ("get", Some(json!({"name": "DSC_JsonRpc"}))),
            ("export", None),
        ] {
            let mut params = json!({"operation": operation, "executionType": "actual",
                "resourceType": "Microsoft.Windows/EnvironmentVariable"});
            if let Some(properties) = properties {
                params["properties"] = properties;
            }
            assert_eq!(invoke_json(params).err().map(|err| err.code), Some(-32000));
        }
    }
}
