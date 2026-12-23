// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use schemars::schema_for;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::settings::{self, RegistryList};

const RESOURCE_TYPE: &str = "Microsoft.Registry.OpenContainerInitiative/Registry";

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
    fn new(code: i32, message: &impl ToString) -> Self {
        Self { code, message: message.to_string() }
    }

    fn invalid_params(message: &impl ToString) -> Self {
        Self::new(-32602, message)
    }

    fn operation(message: &impl ToString) -> Self {
        Self::new(-32000, message)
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

fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, &err))
}

fn state_and_diff(result: Result<(RegistryList, Vec<String>), String>) -> Result<Value, RpcError> {
    let (state, diff) = result.map_err(|err| RpcError::operation(&err))?;
    Ok(json!({"actualState": to_value(&state)?, "diff": diff}))
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    // Serde treats an explicit null like an omitted field, so only omission may default to `{}`.
    let invalid_properties = params.get("properties").is_some_and(|properties| !properties.is_object());
    let params: InvokeParams = serde_json::from_value(params).map_err(|err| RpcError::invalid_params(&err))?;
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(&t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    if params.operation == "schema" {
        return to_value(&schema_for!(RegistryList));
    }
    if !matches!(params.operation.as_str(), "get" | "set" | "test" | "export") {
        return Err(RpcError::invalid_params(&t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }
    if invalid_properties {
        return Err(RpcError::invalid_params(&t!("jsonrpc.invalidParams")));
    }
    let properties = params.properties.unwrap_or_else(|| json!({}));
    let input: RegistryList = serde_json::from_value(properties).map_err(|err| RpcError::invalid_params(&err))?;
    let set = params.operation == "set";
    settings::validate_input(&input, set).map_err(|err| RpcError::invalid_params(&err))?;
    match params.operation.as_str() {
        "set" if params.execution_type == ExecutionType::WhatIf => state_and_diff(settings::preview(&input)),
        "set" => state_and_diff(settings::set(&input)),
        "test" => state_and_diff(settings::test(&input)),
        operation => {
            let mut state = settings::get(&input).map_err(|err| RpcError::operation(&err))?;
            if operation == "export" {
                state.name = Some(t!("main.exportName").to_string());
                Ok(json!([to_value(&state)?]))
            } else {
                to_value(&state)
            }
        },
    }
}

fn dispatch(method: &str, params: Value, state: &mut State) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params.get("protocolVersions").and_then(Value::as_array)
                .ok_or_else(|| RpcError::invalid_params(&t!("jsonrpc.invalidParams")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(&t!("jsonrpc.unsupportedVersion")));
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
            Err(RpcError::new(-32600, &t!("jsonrpc.invalidLifecycle")))
        },
        _ => Err(RpcError::new(-32601, &t!("jsonrpc.methodNotFound", method = method))),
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

fn serve_lines(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut state = State::default();
    for line in input.lines() {
        let request: Value = match serde_json::from_str(&line?) {
            Ok(request) => request,
            Err(err) => {
                write_response(output, &Value::Null, Err(RpcError::new(-32700, &err)))?;
                continue;
            },
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str);
        let Some(method) = method.filter(|_| {
            request.is_object() && request["jsonrpc"] == "2.0"
                && (request.get("id").is_none() || id.is_i64() || id.is_u64() || id.is_string())
        }) else {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, &t!("jsonrpc.invalidRequest"))))?;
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

/// Serve the Registry resource over the DSC JSON-RPC resource protocol until the exit notification.
///
/// # Errors
///
/// Returns an error when I/O fails or the host ends the session without a successful shutdown and exit.
pub fn serve(input: impl BufRead, output: &mut impl Write) -> Result<(), String> {
    serve_lines(input, output).map_err(|err| err.to_string())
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
        assert_eq!(responses[1]["result"], serde_json::to_value(schema_for!(RegistryList)).unwrap());
        assert_eq!(responses[1]["result"], responses[2]["result"]);
        assert_eq!(responses[3]["result"], Value::Null);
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
    fn rejects_invalid_invocations_before_touching_settings() {
        let valid = json!({"operation": "set", "executionType": "actual", "resourceType": RESOURCE_TYPE,
            "properties": {"registries": {"public": {"location": "example.com"}}}});
        for (field, value) in [
            ("operation", json!("delete")), ("operation", json!("whatIf")),
            ("executionType", json!("invalid")), ("resourceType", json!("Other/Registry")),
            ("properties", json!([])), ("properties", json!({})),
            ("properties", json!({"registries": {"local": {"location": "example.com"}}})),
            ("properties", json!({"policy": true, "registries": {}})),
            ("properties", json!({"unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(invoke(params).err().map(|err| err.code), Some(-32602), "{field}");
        }
    }

    #[test]
    fn accepts_any_resource_type_casing_and_rejects_null_properties() {
        let schema = invoke(json!({"operation": "schema", "executionType": "actual",
            "resourceType": RESOURCE_TYPE.to_lowercase()}));
        assert_eq!(schema.ok(), Some(serde_json::to_value(schema_for!(RegistryList)).unwrap()));
        for operation in ["get", "test", "export"] {
            let result = invoke(json!({"operation": operation, "executionType": "actual",
                "resourceType": RESOURCE_TYPE, "properties": null}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602), "{operation}");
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
