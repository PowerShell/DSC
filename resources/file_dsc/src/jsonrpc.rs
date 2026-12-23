// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::file;
use crate::types::{FileAccessControlList, FileContent};

const CONTENT_TYPE: &str = "Microsoft.Filesystem.File/Content";
const ACL_TYPE: &str = "Microsoft.Windows.Filesystem/AccessControlList";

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

fn to_value<T: Serialize>(result: Result<T, String>) -> Result<Value, RpcError> {
    let value = result.map_err(|err| RpcError::new(-32000, err))?;
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, err))
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    let acl = match params.resource_type.as_str() {
        name if name.eq_ignore_ascii_case(CONTENT_TYPE) => false,
        name if name.eq_ignore_ascii_case(ACL_TYPE) => true,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type))),
    };
    // Only the ACL resource declares native what-if support for set.
    let what_if = params.execution_type == ExecutionType::WhatIf;
    if !matches!(params.operation.as_str(), "get" | "set" | "test")
        || (what_if && (params.operation != "set" || !acl))
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }
    let properties = params.properties.filter(Value::is_object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    if acl {
        let input: FileAccessControlList = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
        return invoke_acl(&params.operation, what_if, &input);
    }
    let input: FileContent = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    match params.operation.as_str() {
        "get" => to_value(file::get(&input)),
        "set" => to_value(file::set(&input)),
        _ => to_value(file::test(&input)),
    }
}

#[cfg(windows)]
fn invoke_acl(operation: &str, what_if: bool, input: &FileAccessControlList) -> Result<Value, RpcError> {
    match operation {
        "get" => to_value(crate::acl::get(input)),
        "set" => to_value(crate::acl::set(input, what_if)),
        _ => to_value(crate::acl::test(input)),
    }
}

#[cfg(not(windows))]
fn invoke_acl(_operation: &str, _what_if: bool, _input: &FileAccessControlList) -> Result<Value, RpcError> {
    Err(RpcError::new(-32000, t!("acl.windowsOnly")))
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
            "resourceType": CONTENT_TYPE, "properties": {"path": "file.txt"}});
        let mut requests = vec![initialize()];
        for (field, value) in [
            ("operation", json!("export")), ("operation", json!("delete")),
            ("executionType", json!("invalid")), ("executionType", json!("whatIf")),
            ("resourceType", json!("Other/File")), ("properties", json!([])),
            ("properties", Value::Null), ("properties", json!({"path": "file.txt", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(request(2, params));
        }
        requests.extend([request(3, Value::Null), shutdown(), exit()]);
        let responses = run(&requests);
        assert_eq!(responses.len(), 11);
        for response in &responses[1..10] {
            assert_eq!(response["error"]["code"], -32602);
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        let result = invoke(json!({"operation": "get", "executionType": "actual",
            "resourceType": CONTENT_TYPE.to_lowercase(), "properties": {"path": ""}}));
        assert_eq!(result.err().map(|err| err.code), Some(-32000));
    }

    #[test]
    fn rejects_what_if_for_acl_operations_other_than_set() {
        for operation in ["get", "test"] {
            let result = invoke(json!({"operation": operation, "executionType": "whatIf",
                "resourceType": ACL_TYPE, "properties": {"path": "file.txt"}}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602));
        }
    }

    #[test]
    fn manages_file_content_in_one_process() {
        let directory = std::env::temp_dir().join(format!("file_dsc_jsonrpc_{}", std::process::id()));
        let path = directory.join("nested").join("file.txt");
        let path = path.to_string_lossy();
        let invoke = |id: i64, operation: &str, properties: Value| request(id, json!({
            "operation": operation, "executionType": "actual", "resourceType": CONTENT_TYPE, "properties": properties,
        }));
        let responses = run(&[
            initialize(),
            invoke(2, "set", json!({"path": path, "content": "hello"})),
            invoke(3, "get", json!({"path": path})),
            invoke(4, "test", json!({"path": path, "content": "hello"})),
            invoke(5, "test", json!({"path": path, "content": "other"})),
            invoke(6, "set", json!({"path": path, "_exist": false})),
            invoke(7, "get", json!({"path": path})),
            invoke(8, "set", json!({"path": path})),
            shutdown(), exit(),
        ]);
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(responses[1]["result"]["content"], "hello");
        assert_eq!(responses[2]["result"]["content"], "hello");
        assert_eq!(responses[2]["result"]["sha256"],
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
        assert_eq!(responses[3]["result"]["_inDesiredState"], true);
        assert_eq!(responses[4]["result"]["_inDesiredState"], false);
        assert_eq!(responses[5]["result"]["_exist"], false);
        assert_eq!(responses[6]["result"]["_exist"], false);
        assert_eq!(responses[7]["error"]["code"], -32000);
        assert_eq!(responses[8]["result"], Value::Null);
    }

    #[cfg(not(windows))]
    #[test]
    fn reports_acl_as_windows_only() {
        let result = invoke(json!({"operation": "get", "executionType": "actual",
            "resourceType": ACL_TYPE, "properties": {"path": "file.txt"}}));
        assert_eq!(result.err().map(|err| err.code), Some(-32000));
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
