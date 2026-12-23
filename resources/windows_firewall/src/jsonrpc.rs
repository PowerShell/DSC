// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::types::{FirewallError, FirewallRuleList};

const RESOURCE_TYPE: &str = "Microsoft.Windows/FirewallRuleList";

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

impl From<FirewallError> for RpcError {
    fn from(err: FirewallError) -> Self {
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

#[cfg(windows)]
use crate::firewall::{export_rules, get_rules, set_rules};

#[cfg(not(windows))]
fn get_rules(_: &FirewallRuleList) -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

#[cfg(not(windows))]
fn set_rules(_: &FirewallRuleList, _: bool) -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

#[cfg(not(windows))]
fn export_rules() -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

fn parse_rules(properties: Option<Value>) -> Result<FirewallRuleList, RpcError> {
    let properties = properties.filter(Value::is_object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    serde_json::from_value(properties).map_err(RpcError::invalid_params)
}

fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, err))
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    match params.operation.as_str() {
        "get" => to_value(&get_rules(&parse_rules(params.properties)?)?),
        "set" => {
            let input = parse_rules(params.properties)?;
            to_value(&set_rules(&input, params.execution_type == ExecutionType::WhatIf)?)
        },
        "export" => {
            // The manifest declares that export doesn't support filtering.
            if params.properties.is_some() {
                return Err(RpcError::invalid_params(t!("jsonrpc.exportFilteringNotSupported")));
            }
            to_value(&[export_rules()?])
        },
        _ => Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation))),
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

/// Serve newline-delimited JSON-RPC requests until the `exit` notification.
///
/// # Errors
///
/// Returns an error when the input or output stream fails, when input ends before `exit`, or
/// when `exit` is received before a successful `shutdown`.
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
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        };
        if request["jsonrpc"] != "2.0"
            || (request.get("id").is_some() && !(id.is_i64() || id.is_u64() || id.is_string()))
        {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        }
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
        let valid = json!({"operation": "get", "executionType": "actual",
            "resourceType": RESOURCE_TYPE, "properties": {"rules": []}});
        let mut requests = vec![initialize()];
        for (field, value) in [
            ("operation", json!("test")), ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("invalid")), ("resourceType", json!("Microsoft.Windows/Registry")),
            ("properties", json!([])), ("properties", json!({})),
            ("properties", json!({"rules": {}})),
            ("properties", json!({"rules": [{"name": "rule", "protocol": "tcp"}]})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(request(2, params));
        }
        requests.push(request(3, json!({"operation": "get", "executionType": "actual", "resourceType": RESOURCE_TYPE})));
        requests.push(request(4, json!({"operation": "export", "executionType": "actual",
            "resourceType": RESOURCE_TYPE, "properties": {"rules": []}})));
        requests.extend([request(5, Value::Null), shutdown(), exit()]);
        let responses = run(&requests);
        assert_eq!(responses.len(), requests.len() - 1);
        for response in &responses[1..responses.len() - 1] {
            assert_eq!(response["error"]["code"], -32602, "{response}");
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
        assert_eq!(responses[responses.len() - 1]["result"], Value::Null);
    }

    #[test]
    fn matches_resource_type_case_insensitively() {
        let result = invoke(json!({"operation": "unsupported", "executionType": "actual",
            "resourceType": RESOURCE_TYPE.to_lowercase()}));
        assert!(result.err().is_some_and(|err| err.message.contains("operation")));
    }

    #[test]
    fn ignores_engine_context() {
        let result = invoke(json!({"operation": "unsupported", "executionType": "actual",
            "resourceType": RESOURCE_TYPE, "context": {"targetResource": null}}));
        assert!(result.err().is_some_and(|err| err.message.contains("unsupported")));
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
