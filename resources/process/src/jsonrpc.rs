// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{OperationError, export, get, process_info::ProcessInfo};

const RESOURCE_TYPE: &str = "Microsoft.System/Process";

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

impl From<OperationError> for RpcError {
    fn from(error: OperationError) -> Self {
        match error {
            OperationError::InvalidInput(message) => Self::invalid_params(message),
            OperationError::Resource(message) => Self::new(-32000, message),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ExecutionType {
    Actual,
    WhatIf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: String,
    // Validated for protocol conformance; the resource is read-only.
    #[allow(dead_code)]
    execution_type: ExecutionType,
    resource_type: String,
    #[serde(default, deserialize_with = "present")]
    properties: Option<Value>,
}

// Distinguishes an explicit null from an omitted field, which Option<Value> otherwise conflates.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let properties = match (params.operation.as_str(), params.properties) {
        ("get" | "export", Some(properties)) if properties.is_object() => properties,
        ("export", None) => json!({}),
        ("get" | "export", _) => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
        (operation, _) => {
            return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation)));
        },
    };
    let input: ProcessInfo = serde_json::from_value(properties)
        .map_err(|error| RpcError::invalid_params(t!("input.invalidJson", error = error)))?;
    let result = if params.operation == "get" {
        serde_json::to_value(get(input)?)
    } else {
        serde_json::to_value(export(input)?)
    };
    result.map_err(|error| RpcError::new(-32603, t!("main.serializationFailed", error = error)))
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

    fn params(operation: &str, properties: Option<Value>) -> Value {
        let mut params = json!({"operation": operation, "executionType": "actual", "resourceType": RESOURCE_TYPE});
        if let Some(properties) = properties {
            params["properties"] = properties;
        }
        params
    }

    #[test]
    fn gets_and_exports_current_process_in_one_session() {
        let pid = std::process::id();
        let responses = run(&[
            initialize(),
            request(2, params("get", Some(json!({"pid": pid})))),
            request(3, params("export", Some(json!({"pid": pid})))),
            request(4, params("export", None)),
            shutdown(), exit(),
        ]);
        assert_eq!(responses.len(), 5);
        assert_eq!(responses[1]["result"]["pid"], pid);
        assert!(responses[1]["result"]["cmdline"].is_array());
        let filtered = responses[2]["result"].as_array().unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0]["pid"], pid);
        assert!(responses[3]["result"].as_array().unwrap().iter().any(|process| process["pid"] == pid));
        assert_eq!(responses[4]["result"], Value::Null);
    }

    #[test]
    fn accepts_case_insensitive_resource_type() {
        let mut params = params("get", Some(json!({"pid": std::process::id()})));
        params["resourceType"] = json!("microsoft.system/process");
        assert_eq!(invoke(params).ok().map(|result| result["pid"].clone()), Some(json!(std::process::id())));
    }

    #[test]
    fn export_without_matches_returns_empty_array() {
        let result = invoke(params("export", Some(json!({"name": "dsc-nonexistent-process-36d97d78*"}))));
        assert_eq!(result.ok(), Some(json!([])));
    }

    #[test]
    fn rejects_invalid_invocations() {
        for (params, code) in [
            (params("get", None), -32602),
            (params("get", Some(json!({}))), -32602),
            (params("get", Some(json!({"name": "*"}))), -32602),
            (params("get", Some(json!({"pid": -1}))), -32602),
            (params("get", Some(json!({"unknown": true}))), -32602),
            (params("export", Some(json!([]))), -32602),
            (params("export", Some(Value::Null)), -32602),
            (params("export", Some(json!({"name": ""}))), -32602),
            (params("set", Some(json!({"pid": 1}))), -32602),
            (params("schema", None), -32602),
            (json!({"operation": "get", "executionType": "actual", "resourceType": "Other/Process",
                "properties": {"pid": 1}}), -32602),
            (json!({"operation": "get", "executionType": "invalid", "resourceType": RESOURCE_TYPE,
                "properties": {"pid": 1}}), -32602),
            (params("get", Some(json!({"name": "dsc-nonexistent-process-36d97d78"}))), -32000),
        ] {
            assert_eq!(invoke(params.clone()).err().map(|err| err.code), Some(code), "{params}");
        }
    }

    #[test]
    fn enforces_lifecycle_order() {
        let responses = run(&[
            request(0, json!({})), initialize(), initialize(), shutdown(),
            request(2, json!({})), exit(),
        ]);
        for index in [0, 2, 4] {
            assert_eq!(responses[index]["error"]["code"], -32600);
        }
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
