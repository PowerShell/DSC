// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{EXIT_INVALID_ARGS, EXIT_INVALID_INPUT, InputKind, OperationOutput};

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Uninitialized,
    Running,
    Shutdown,
}

struct RpcError {
    code: i32,
    message: String,
}

impl RpcError {
    fn new(code: i32, message: impl ToString) -> Self {
        Self { code, message: message.to_string() }
    }

    fn invalid_params(message: impl ToString) -> Self {
        Self::new(-32602, message)
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ExecutionType {
    Actual,
    WhatIf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: String,
    execution_type: ExecutionType,
    resource_type: String,
    properties: Option<Value>,
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    let kind = match params.resource_type.to_ascii_lowercase().as_str() {
        "microsoft.windows/environmentvariable" => InputKind::Scalar,
        "microsoft.windows/environmentpathvariable" => InputKind::Path,
        "microsoft.windows/environmentvariablelist" => InputKind::List,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type))),
    };
    if !matches!(params.operation.as_str(), "get" | "set" | "test" | "export") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }
    // The manifests don't declare native what-if, so DSC synthesizes it from test.
    if params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.whatIfNotSupported")));
    }
    let input = match params.properties {
        Some(properties) if properties.is_object() => Some(properties.to_string()),
        None if params.operation == "export" => None,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
    };
    match crate::run(&params.operation, kind, input) {
        Ok(OperationOutput::State(state)) => Ok(state),
        Ok(OperationOutput::Test { actual_state, diff }) => Ok(json!({"actualState": actual_state, "diff": diff})),
        Ok(OperationOutput::Export(instances)) => Ok(Value::Array(instances)),
        Err((message, exit_code)) => {
            let code = if matches!(exit_code, EXIT_INVALID_ARGS | EXIT_INVALID_INPUT) { -32602 } else { -32000 };
            Err(RpcError::new(code, message))
        },
    }
}

fn dispatch(method: &str, params: Value, state: &mut State) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params.get("protocolVersions").and_then(Value::as_array)
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedVersion")));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1}))
        },
        "dsc_invoke" if *state == State::Running => invoke(params),
        "shutdown" if *state == State::Running => {
            *state = State::Shutdown;
            Ok(Value::Null)
        },
        "initialize" | "dsc_invoke" | "shutdown" => {
            Err(RpcError::new(-32600, t!("jsonrpc.invalidLifecycle")))
        },
        _ => Err(RpcError::new(-32601, t!("jsonrpc.methodNotFound", method = method))),
    }
}

fn write_response(output: &mut impl Write, id: &Value, result: Result<Value, RpcError>) -> io::Result<()> {
    let response = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(err) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": err.code, "message": err.message}}),
    };
    serde_json::to_writer(&mut *output, &response)?;
    writeln!(output)?;
    output.flush()
}

/// Serves resource operations over newline-delimited JSON-RPC until the `exit`
/// notification follows a successful `shutdown`.
pub fn serve(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut state = State::default();
    for line in input.lines() {
        let request: Value = match serde_json::from_str(&line?) {
            Ok(request) => request,
            Err(err) => {
                write_response(output, &Value::Null, Err(RpcError::new(-32700, err)))?;
                continue;
            },
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str);
        if !request.is_object() || request["jsonrpc"] != "2.0" || method.is_none()
            || (request.get("id").is_some() && !(id.is_i64() || id.is_u64() || id.is_string()))
        {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        }
        let method = method.unwrap();
        if request.get("id").is_none() {
            if method == "exit" {
                return if state == State::Shutdown {
                    Ok(())
                } else {
                    Err(io::Error::other(t!("jsonrpc.unexpectedExit").to_string()))
                };
            }
            continue;
        }
        let result = dispatch(method, request.get("params").cloned().unwrap_or(Value::Null), &mut state);
        write_response(output, &id, result)?;
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, t!("jsonrpc.unexpectedEnd").to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(requests: &[Value]) -> Vec<Value> {
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output).unwrap();
        String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn initialize() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersions": [1]}})
    }

    fn shutdown() -> Value {
        json!({"jsonrpc": "2.0", "id": 100, "method": "shutdown"})
    }

    fn exit() -> Value {
        json!({"jsonrpc": "2.0", "method": "exit"})
    }

    fn request(id: i64, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "dsc_invoke", "params": params})
    }

    #[test]
    fn enforces_lifecycle_order() {
        let responses = run(&[
            request(0, json!({})), initialize(), initialize(), shutdown(),
            request(2, json!({})), exit(),
        ]);
        assert_eq!(responses.len(), 5);
        for index in [0, 2, 4] {
            assert_eq!(responses[index]["error"]["code"], -32600);
        }
        assert_eq!(responses[1]["result"]["protocolVersion"], 1);
        assert_eq!(responses[3]["result"], Value::Null);
    }

    #[test]
    fn rejects_unsupported_version_without_initializing() {
        let responses = run(&[
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersions": [2]}}),
            initialize(), shutdown(), exit(),
        ]);
        assert_eq!(responses[0]["error"]["code"], -32602);
        assert_eq!(responses[1]["result"]["protocolVersion"], 1);
    }

    #[test]
    fn rejects_invalid_invocations_and_continues() {
        let valid = json!({"operation": "set", "executionType": "actual",
            "resourceType": "Microsoft.Windows/EnvironmentVariable",
            "properties": {"name": "DSC_JsonRpc", "value": "text"}});
        let mut requests = vec![initialize()];
        for (field, value) in [
            ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("invalid")), ("executionType", json!("whatIf")),
            ("resourceType", json!("Microsoft.Windows/Registry")), ("properties", json!([])),
            ("properties", Value::Null), ("properties", json!({"name": "DSC_JsonRpc"})),
            ("properties", json!({"name": "DSC_JsonRpc", "value": "text", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(request(2, params));
        }
        requests.extend([request(3, Value::Null), shutdown(), exit()]);
        let responses = run(&requests);
        assert_eq!(responses.len(), 12);
        for response in &responses[1..11] {
            assert_eq!(response["error"]["code"], -32602, "{response}");
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        let result = invoke(json!({"operation": "get", "executionType": "actual",
            "resourceType": "microsoft.windows/ENVIRONMENTPATHVARIABLE",
            "properties": {"name": "Path", "value": "not-an-array"}}));
        let error = result.err().unwrap();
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
            let result = invoke(json!({"operation": "get", "executionType": "actual",
                "resourceType": resource_type, "properties": properties}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602));
        }
        let result = invoke(json!({"operation": "export", "executionType": "actual",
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
            assert_eq!(invoke(params).err().map(|err| err.code), Some(-32000));
        }
    }

    #[test]
    fn handles_malformed_messages_and_unknown_methods() {
        let mut input = String::from("not json\n");
        for request in [
            json!([]), json!({"jsonrpc": "1.0", "id": 2, "method": "initialize"}),
            initialize(), json!({"jsonrpc": "2.0", "id": "unknown", "method": "unknown"}),
            json!({"jsonrpc": "2.0", "method": "unknown"}), shutdown(), exit(),
        ] {
            input.push_str(&format!("{request}\n"));
        }
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output).unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(responses.len(), 6);
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[0]["id"], Value::Null);
        assert_eq!(responses[1]["error"]["code"], -32600);
        assert_eq!(responses[2]["error"]["code"], -32600);
        assert_eq!(responses[4]["error"]["code"], -32601);
        assert_eq!(responses[4]["id"], "unknown");
    }

    #[test]
    fn requires_shutdown_and_exit() {
        assert!(serve(io::Cursor::new(format!("{}\n", exit())), &mut Vec::new()).is_err());
        assert!(serve(io::Cursor::new(format!("{}\n", initialize())), &mut Vec::new()).is_err());
    }
}
