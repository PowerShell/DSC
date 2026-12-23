// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use dsc_lib::{cache::{self, CacheSettings}, types::FullyQualifiedTypeName};
use rust_i18n::t;
use schemars::schema_for;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::differences;

const RESOURCE_TYPE: &str = "Microsoft.DSC.Cache/Settings";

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

// Errors are taken by value so these constructors can be passed directly to `map_err`.
#[allow(clippy::needless_pass_by_value)]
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
    resource_type: FullyQualifiedTypeName,
    properties: Option<Value>,
}

fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, err))
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    if params.resource_type != *RESOURCE_TYPE {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    // The manifest doesn't declare native what-if, so only actual set requests are valid.
    if !matches!(params.operation.as_str(), "schema" | "get" | "set" | "test")
        || (params.operation == "set" && params.execution_type == ExecutionType::WhatIf)
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }
    if params.operation == "schema" {
        return to_value(&schema_for!(CacheSettings));
    }
    let properties = match params.properties {
        Some(properties) if properties.is_object() => properties,
        None if params.operation == "get" => json!({}),
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
    };
    let input: CacheSettings = serde_json::from_value(properties)
        .map_err(|err| RpcError::invalid_params(t!("main.invalidInput", error = err)))?;
    let settings = if params.operation == "set" { cache::set_settings(&input) } else { cache::get_settings() }
        .map_err(|err| RpcError::new(-32000, err))?;
    if params.operation == "test" {
        return Ok(json!({"actualState": to_value(&settings)?, "diff": differences(&input, &settings)}));
    }
    to_value(&settings)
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

/// Serve resource requests over newline-delimited JSON-RPC until the exit notification.
///
/// # Errors
///
/// Returns an error if reading or writing fails, or if input ends without a valid shutdown and exit.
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
        let Some(method) = method.filter(|_| request.is_object() && request["jsonrpc"] == "2.0"
            && (request.get("id").is_none() || id.is_i64() || id.is_u64() || id.is_string()))
        else {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        };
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
    fn lifecycle_and_repeated_schema_requests() {
        let params = json!({"operation": "schema", "executionType": "actual", "resourceType": RESOURCE_TYPE});
        let responses = run(&[initialize(), request(2, params.clone()), request(3, params), shutdown(), exit()]);
        assert_eq!(responses.len(), 4);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["result"], serde_json::to_value(schema_for!(CacheSettings)).unwrap());
        assert_eq!(responses[1]["result"], responses[2]["result"]);
        assert_eq!(responses[3]["result"], Value::Null);
    }

    #[test]
    fn rejects_invalid_invocations() {
        let valid = json!({"operation": "test", "executionType": "actual",
            "resourceType": RESOURCE_TYPE, "properties": {"maxCacheSizeMB": 1}});
        for (field, value) in [
            ("operation", json!("delete")), ("operation", json!("export")),
            ("executionType", json!("invalid")), ("resourceType", json!("Other/Settings")),
            ("properties", json!([])), ("properties", Value::Null),
            ("properties", json!({"unknown": true})), ("properties", json!({"maxCacheSizeMB": -1})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(invoke(params).err().map(|err| err.code), Some(-32602), "{field}");
        }
        let schema = json!({"operation": "schema", "executionType": "actual",
            "resourceType": RESOURCE_TYPE.to_lowercase()});
        assert!(invoke(schema).is_ok());
        let mut params = valid;
        params["operation"] = json!("set");
        params["executionType"] = json!("whatIf");
        assert_eq!(invoke(params).err().map(|err| err.code), Some(-32602));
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
