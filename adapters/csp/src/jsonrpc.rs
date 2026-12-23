// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Map, Value, json};

use crate::{
    InstanceOperation, InstanceResult,
    bridge::Bridge,
    invoke_instance,
    model::{AdapterError, class_name},
};

impl From<AdapterError> for RpcError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::Input(message) => Self::invalid_params(message),
            AdapterError::Resource(message) => Self::resource(message),
        }
    }
}

fn invoke(params: InvokeParams, bridge: &mut Option<Bridge>) -> Result<Value, RpcError> {
    if params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedWhatIf")));
    }
    class_name(&params.resource_type)?;
    let operation = match params.operation {
        Operation::Get => Some(InstanceOperation::Get),
        Operation::Set => Some(InstanceOperation::Set),
        Operation::Test => Some(InstanceOperation::Test),
        Operation::Export => None,
        operation => {
            return Err(RpcError::invalid_params(t!(
                "jsonrpc.unsupportedOperation",
                operation = operation.as_str()
            )));
        }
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

pub fn serve(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut bridge = None;
    dsc_lib_jsonrpc::serve(input, output, |params, _| invoke(params, &mut bridge))
}
