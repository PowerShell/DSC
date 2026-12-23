// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    InstanceOperation, InstanceResult,
    bridge::Bridge,
    invoke_instance,
    model::{AdapterError, class_name},
};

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
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }
}

impl From<AdapterError> for RpcError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::Input(message) => Self::invalid_params(message),
            AdapterError::Resource(message) => Self::new(-32000, message),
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
enum Operation {
    Get,
    Set,
    Test,
    Export,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: Operation,
    execution_type: ExecutionType,
    resource_type: String,
    properties: Option<Map<String, Value>>,
}

fn invoke(params: Value, bridge: &mut Option<Bridge>) -> Result<Value, RpcError> {
    if params
        .get("properties")
        .is_some_and(|value| !value.is_object())
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.invalidProperties")));
    }
    let params: InvokeParams = serde_json::from_value(params)
        .map_err(|error| RpcError::invalid_params(error.to_string()))?;
    if matches!(params.execution_type, ExecutionType::WhatIf) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedWhatIf")));
    }
    class_name(&params.resource_type)?;
    let operation = match params.operation {
        Operation::Get => Some(InstanceOperation::Get),
        Operation::Set => Some(InstanceOperation::Set),
        Operation::Test => Some(InstanceOperation::Test),
        Operation::Export => None,
    };
    let input = match params.properties {
        Some(input) => input,
        None if operation.is_none() => Map::new(),
        None => return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties"))),
    };
    let bridge = match bridge {
        Some(bridge) => bridge,
        None => bridge.insert(Bridge::new()?),
    };
    let class = bridge.class(&params.resource_type)?;
    class.validate_input(&input, operation.is_none())?;
    if let Some(operation) = operation {
        return match invoke_instance(bridge, operation, &class, &input)? {
            InstanceResult::State(actual) => Ok(actual),
            InstanceResult::StateAndDiff(actual, diff) => {
                Ok(json!({"actualState": actual, "diff": diff}))
            }
        };
    }

    Bridge::check_context(&class)?;
    let states = bridge.export(&class, &input)?;
    Ok(Value::Array(
        states.into_iter().map(Value::Object).collect(),
    ))
}

fn dispatch(
    method: &str,
    params: Value,
    state: &mut State,
    bridge: &mut Option<Bridge>,
) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params["protocolVersions"]
                .as_array()
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidVersions")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedVersion")));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1}))
        }
        "dsc_invoke" if *state == State::Running => invoke(params, bridge),
        "shutdown" if *state == State::Running => {
            *state = State::Shutdown;
            Ok(Value::Null)
        }
        "initialize" | "dsc_invoke" | "shutdown" => {
            Err(RpcError::new(-32600, t!("jsonrpc.invalidLifecycle")))
        }
        _ => Err(RpcError::new(
            -32601,
            t!("jsonrpc.methodNotFound", method = method),
        )),
    }
}

fn write_response(
    output: &mut impl Write,
    id: &Value,
    result: Result<Value, RpcError>,
) -> io::Result<()> {
    let response = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({
            "jsonrpc": "2.0", "id": id,
            "error": {"code": error.code, "message": error.message}
        }),
    };
    serde_json::to_writer(&mut *output, &response)?;
    writeln!(output)?;
    output.flush()
}

pub fn serve(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut state = State::default();
    let mut bridge = None;
    for line in input.lines() {
        let request: Value = match serde_json::from_str(&line?) {
            Ok(request) => request,
            Err(error) => {
                write_response(
                    output,
                    &Value::Null,
                    Err(RpcError::new(-32700, error.to_string())),
                )?;
                continue;
            }
        };
        let id = request.get("id");
        let method = request["method"].as_str().filter(|_| {
            request["jsonrpc"] == "2.0"
                && id.is_none_or(|id| id.is_i64() || id.is_u64() || id.is_string())
        });
        let Some(method) = method else {
            write_response(
                output,
                &Value::Null,
                Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))),
            )?;
            continue;
        };
        if let Some(id) = id {
            let result = dispatch(method, request["params"].clone(), &mut state, &mut bridge);
            write_response(output, id, result)?;
        } else if method == "exit" {
            return if state == State::Shutdown {
                Ok(())
            } else {
                Err(io::Error::other(t!("jsonrpc.unexpectedExit").to_string()))
            };
        }
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        t!("jsonrpc.unexpectedEnd").to_string(),
    ))
}
