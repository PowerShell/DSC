// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{InvokeParams, Operation, RpcError};
use rust_i18n::t;
use schemars::schema_for;
use serde_json::Value;

use crate::{echo::Echo, echo_state};

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case("Microsoft.DSC.Debug/Echo") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let operation = params.operation;
    if operation == Operation::Schema {
        return serde_json::to_value(schema_for!(Echo)).map_err(RpcError::internal);
    }
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Test | Operation::Export) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }

    let properties = params.properties
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidProperties")))?;
    let echo: Echo = serde_json::from_value(Value::Object(properties))
        .map_err(|err| RpcError::invalid_params(format!("{}: {err}", t!("main.invalidJson"))))?;
    // Set and test don't declare return output; DSC calls get to obtain the state.
    if matches!(operation, Operation::Set | Operation::Test) {
        return Ok(Value::Null);
    }

    let state = serde_json::to_value(echo_state(echo)).map_err(RpcError::internal)?;
    if operation == Operation::Export {
        Ok(Value::Array(vec![state]))
    } else {
        Ok(state)
    }
}
