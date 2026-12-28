// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::Value;

use crate::runcommand::RunCommand;
use crate::utils::run_command;

const RESOURCE_TYPE: &str = "Microsoft.DSC.Transitional/RunCommandOnSet";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    if !matches!(params.operation, Operation::Get | Operation::Set) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation.as_str())));
    }
    // The resource doesn't declare native what-if support, so never run the command for a preview.
    if params.execution_type == ExecutionType::WhatIf {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedWhatIf")));
    }
    let properties = params.properties.ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    let mut command: RunCommand = serde_json::from_value(Value::Object(properties)).map_err(RpcError::invalid_params)?;
    if params.operation == Operation::Set {
        // The protocol stream is this process's stdin, so the command must not inherit it.
        run_command(&mut command, false).map_err(RpcError::resource)?;
    }
    serde_json::to_value(command).map_err(RpcError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(operation: Operation, properties: Value) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: RESOURCE_TYPE.into(),
            properties: properties.as_object().cloned(),
            context: Default::default(),
        }
    }

    #[test]
    fn get_returns_command_without_running_it() {
        let properties = json!({"executable": "does-not-exist", "arguments": ["a"], "exitCode": 3});
        assert_eq!(invoke(params(Operation::Get, properties.clone())).ok(), Some(properties));
    }

    #[test]
    fn set_reports_missing_executable_as_resource_error() {
        let err = invoke(params(Operation::Set, json!({"executable": "dsc-runcommandonset-missing-executable"}))).unwrap_err();
        assert_eq!(err.code, -32000);
        assert!(err.message.contains("dsc-runcommandonset-missing-executable"));
    }

    #[test]
    fn rejects_invalid_invocations() {
        let valid = || params(Operation::Get, json!({"executable": "pwsh"}));
        let mut cases = Vec::new();
        for operation in [Operation::Test, Operation::Delete, Operation::Schema] {
            let mut p = valid();
            p.operation = operation;
            cases.push(p);
        }
        let mut p = valid();
        p.execution_type = ExecutionType::WhatIf;
        cases.push(p);
        let mut p = valid();
        p.resource_type = "Other/Resource".into();
        cases.push(p);
        cases.push(params(Operation::Get, Value::Null));
        cases.push(params(Operation::Get, json!({"arguments": ["a"]})));
        for case in cases {
            assert_eq!(invoke(case).err().map(|err| err.code), Some(-32602));
        }
    }
}
