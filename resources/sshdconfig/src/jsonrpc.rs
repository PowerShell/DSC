// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::args::Setting;
use crate::error::SshdConfigError;
use crate::export::invoke_export;
use crate::get::invoke_get;
use crate::get_schema;
use crate::set::invoke_set;

const RESOURCE_TYPES: [(&str, Setting); 4] = [
    ("Microsoft.OpenSSH.SSHD/sshd_config", Setting::SshdConfig),
    ("Microsoft.OpenSSH.SSHD/Windows", Setting::WindowsGlobal),
    ("Microsoft.OpenSSH.SSHD/Subsystem", Setting::SshdConfigRepeat),
    ("Microsoft.OpenSSH.SSHD/SubsystemList", Setting::SshdConfigRepeatList),
];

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

impl From<SshdConfigError> for RpcError {
    fn from(err: SshdConfigError) -> Self {
        Self::new(-32000, err)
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
    let setting = RESOURCE_TYPES.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&params.resource_type))
        .map(|(_, setting)| setting.clone())
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)))?;
    let operation = params.operation.as_str();
    let supported = match operation {
        "get" | "set" => true,
        "export" => setting == Setting::SshdConfig,
        // Only the Windows manifest uses a schema command; the others embed their schemas.
        "schema" => setting == Setting::WindowsGlobal,
        _ => false,
    };
    if !supported {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation)));
    }
    if operation == "schema" {
        return serde_json::to_value(get_schema(&setting)).map_err(|err| RpcError::new(-32603, err));
    }
    let input = match params.properties {
        Some(properties) if properties.is_object() => Some(properties.to_string()),
        None => None,
        Some(_) => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
    };
    // Mirror the manifests: only sshd_config get/export and the Windows get accept missing input.
    let input_required = match operation {
        "set" => true,
        "get" => matches!(setting, Setting::SshdConfigRepeat | Setting::SshdConfigRepeatList),
        _ => false,
    };
    if input_required && input.is_none() {
        return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams")));
    }
    let what_if = params.execution_type == ExecutionType::WhatIf;
    let result = match (operation, &setting) {
        ("get", Setting::SshdConfig) => invoke_get(input.as_ref(), &setting)?,
        ("get", Setting::WindowsGlobal) => invoke_get(None, &setting)?,
        ("get", Setting::SshdConfigRepeat) => invoke_export(input.as_ref(), true)?,
        ("get", Setting::SshdConfigRepeatList) => invoke_export(input.as_ref(), false)?,
        ("export", _) => {
            // Match the executable, which emits no instance for an empty configuration.
            let state = invoke_export(input.as_ref(), false)?;
            return Ok(if state.is_empty() { json!([]) } else { json!([state]) });
        },
        _ => {
            let state = invoke_set(input.as_deref().unwrap_or_default(), &setting, what_if)?;
            if !what_if {
                return Ok(Value::Null);
            }
            state
        },
    };
    Ok(Value::Object(result))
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

/// Serve resource operations over the DSC JSON-RPC resource protocol.
///
/// # Errors
///
/// Returns an error if the transport fails or the input ends without a valid shutdown and exit.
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

    #[test]
    fn returns_windows_schema() {
        let params = json!({"operation": "schema", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/Windows"});
        let responses = run(&[initialize(), request(2, params), shutdown(), exit()]);
        assert_eq!(responses.len(), 3);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["result"], serde_json::to_value(get_schema(&Setting::WindowsGlobal)).unwrap());
        assert_eq!(responses[2]["result"], Value::Null);
    }

    #[test]
    fn rejects_invalid_invocations_and_continues() {
        let mut requests = vec![initialize()];
        for params in [
            json!({"operation": "unsupported", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config"}),
            json!({"operation": "test", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config"}),
            json!({"operation": "schema", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config"}),
            json!({"operation": "delete", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/Subsystem"}),
            json!({"operation": "export", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/SubsystemList"}),
            json!({"operation": "get", "executionType": "invalid", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config"}),
            json!({"operation": "get", "executionType": "actual", "resourceType": "Other/Resource"}),
            json!({"operation": "get", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config", "properties": []}),
            json!({"operation": "get", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/Subsystem"}),
            json!({"operation": "get", "executionType": "actual", "resourceType": "Microsoft.OpenSSH.SSHD/SubsystemList"}),
            json!({"operation": "set", "executionType": "whatIf", "resourceType": "Microsoft.OpenSSH.SSHD/sshd_config"}),
        ] {
            requests.push(request(2, params));
        }
        requests.extend([request(3, Value::Null), shutdown(), exit()]);
        let responses = run(&requests);
        for response in &responses[1..13] {
            assert_eq!(response["error"]["code"], -32602);
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
        assert_eq!(responses[13]["result"], Value::Null);
    }

    #[test]
    fn reports_resource_errors() {
        let result = invoke(json!({"operation": "set", "executionType": "whatIf",
            "resourceType": "Microsoft.OpenSSH.SSHD/Windows", "properties": {"shell": 1}}));
        assert_eq!(result.err().map(|err| err.code), Some(-32000));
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
