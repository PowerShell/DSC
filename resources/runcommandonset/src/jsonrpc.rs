// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::runcommand::RunCommand;
use crate::utils::run_command;

const RESOURCE_TYPE: &str = "Microsoft.DSC.Transitional/RunCommandOnSet";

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
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    if !matches!(params.operation.as_str(), "get" | "set") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }
    // The resource doesn't declare native what-if support, so never run the command for a preview.
    if params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedWhatIf")));
    }
    let properties = params.properties.filter(Value::is_object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    let mut command: RunCommand = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    if params.operation == "set" {
        // The protocol stream is this process's stdin, so the command must not inherit it.
        run_command(&mut command, false).map_err(|err| RpcError::new(-32000, err))?;
    }
    serde_json::to_value(command).map_err(|err| RpcError::new(-32603, err))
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

/// Serve JSON-RPC requests from `input` until the `exit` notification.
///
/// # Errors
///
/// Returns an error if reading or writing fails, or the session ends without a successful
/// shutdown followed by the exit notification.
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
        let method = method.unwrap_or_default();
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

    fn params(operation: &str, properties: Value) -> Value {
        json!({"operation": operation, "executionType": "actual", "resourceType": RESOURCE_TYPE,
            "properties": properties})
    }

    #[test]
    fn get_returns_command_without_running_it() {
        let properties = json!({"executable": "does-not-exist", "arguments": ["a"], "exitCode": 3});
        let responses = run(&[initialize(), request(2, params("get", properties.clone())), shutdown(), exit()]);
        assert_eq!(responses.len(), 3);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["result"], properties);
        assert_eq!(responses[2]["result"], Value::Null);
    }

    #[test]
    fn set_reports_missing_executable_as_error_and_continues() {
        let responses = run(&[
            initialize(),
            request(2, params("set", json!({"executable": "dsc-runcommandonset-missing-executable"}))),
            request(3, params("get", json!({"executable": "pwsh"}))),
            shutdown(), exit(),
        ]);
        assert_eq!(responses[1]["error"]["code"], -32000);
        assert!(responses[1]["error"]["message"].as_str().unwrap().contains("dsc-runcommandonset-missing-executable"));
        assert_eq!(responses[2]["result"], json!({"executable": "pwsh"}));
    }

    #[test]
    fn rejects_invalid_invocations() {
        let valid = params("get", json!({"executable": "pwsh"}));
        for (field, value) in [
            ("operation", json!("test")), ("operation", json!("delete")),
            ("executionType", json!("invalid")), ("executionType", json!("whatIf")),
            ("resourceType", json!("Other/Resource")), ("properties", json!([])),
            ("properties", Value::Null), ("properties", json!({"arguments": ["a"]})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(invoke(params).err().map(|err| err.code), Some(-32602), "{field}");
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
