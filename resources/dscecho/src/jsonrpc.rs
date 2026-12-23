// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use schemars::schema_for;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{echo::Echo, echo_state};

#[derive(Default, PartialEq, Eq)]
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
    #[serde(rename = "executionType")]
    _execution_type: ExecutionType,
    resource_type: String,
    properties: Option<Value>,
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params)
        .map_err(|_| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    if !params.resource_type.eq_ignore_ascii_case("Microsoft.DSC.Debug/Echo") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    if params.operation == "schema" {
        return serde_json::to_value(schema_for!(Echo)).map_err(|err| RpcError::new(-32603, err));
    }
    if !matches!(params.operation.as_str(), "get" | "set" | "test" | "export") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation)));
    }

    let properties = params.properties.filter(Value::is_object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidProperties")))?;
    let echo: Echo = serde_json::from_value(properties)
        .map_err(|err| RpcError::invalid_params(format!("{}: {err}", t!("main.invalidJson"))))?;
    // Set and test don't declare return output; DSC calls get to obtain the state.
    if matches!(params.operation.as_str(), "set" | "test") {
        return Ok(Value::Null);
    }

    let state = serde_json::to_value(echo_state(echo)).map_err(|err| RpcError::new(-32603, err))?;
    if params.operation == "export" {
        Ok(Value::Array(vec![state]))
    } else {
        Ok(state)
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
        let id = request.get("id");
        let Some(method) = request.get("method").and_then(Value::as_str).filter(|_| {
            request["jsonrpc"] == "2.0"
                && id.is_none_or(|id| id.is_i64() || id.is_u64() || id.is_string())
        }) else {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        };
        if let Some(id) = id {
            let params = request.get("params").cloned().unwrap_or(Value::Null);
            write_response(output, id, dispatch(method, params, &mut state))?;
        } else if method == "exit" {
            return if state == State::Shutdown {
                Ok(())
            } else {
                Err(io::Error::other(t!("jsonrpc.unexpectedExit").to_string()))
            };
        }
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, t!("jsonrpc.unexpectedEnd").to_string()))
}
