// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Value, json};

use crate::args::Setting;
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

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    let setting = RESOURCE_TYPES.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&params.resource_type))
        .map(|(_, setting)| setting.clone())
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)))?;
    let operation = params.operation;
    let supported = match operation {
        Operation::Get | Operation::Set => true,
        Operation::Export => setting == Setting::SshdConfig,
        // Only the Windows manifest uses a schema command; the others embed their schemas.
        Operation::Schema => setting == Setting::WindowsGlobal,
        _ => false,
    };
    if !supported {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    if operation == Operation::Schema {
        return serde_json::to_value(get_schema(&setting)).map_err(RpcError::internal);
    }
    let input = params.properties.map(|properties| Value::Object(properties).to_string());
    // Mirror the manifests: only sshd_config get/export and the Windows get accept missing input.
    let input_required = match operation {
        Operation::Set => true,
        Operation::Get => matches!(setting, Setting::SshdConfigRepeat | Setting::SshdConfigRepeatList),
        _ => false,
    };
    if input_required && input.is_none() {
        return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties")));
    }
    let what_if = params.execution_type == ExecutionType::WhatIf;
    let result = match (operation, &setting) {
        (Operation::Get, Setting::SshdConfig) => invoke_get(input.as_ref(), &setting),
        (Operation::Get, Setting::WindowsGlobal) => invoke_get(None, &setting),
        (Operation::Get, Setting::SshdConfigRepeat) => invoke_export(input.as_ref(), true),
        (Operation::Get, Setting::SshdConfigRepeatList) => invoke_export(input.as_ref(), false),
        (Operation::Export, _) => {
            // Match the executable, which emits no instance for an empty configuration.
            let state = invoke_export(input.as_ref(), false).map_err(RpcError::resource)?;
            return Ok(if state.is_empty() { json!([]) } else { json!([state]) });
        },
        _ => {
            let state = invoke_set(input.as_deref().unwrap_or_default(), &setting, what_if);
            if !what_if && state.is_ok() {
                return Ok(Value::Null);
            }
            state
        },
    }.map_err(RpcError::resource)?;
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn params(operation: Operation, execution_type: ExecutionType, resource_type: &str,
        properties: Option<Value>) -> InvokeParams
    {
        InvokeParams {
            operation,
            execution_type,
            resource_type: resource_type.into(),
            properties: properties.map(|properties| properties.as_object().cloned().unwrap_or_else(Map::new)),
            context: Default::default(),
        }
    }

    #[test]
    fn returns_windows_schema() {
        let result = invoke(params(Operation::Schema, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/Windows", None));
        assert_eq!(result.ok(), Some(serde_json::to_value(get_schema(&Setting::WindowsGlobal)).unwrap()));
    }

    #[test]
    fn rejects_invalid_invocations() {
        for (operation, execution_type, resource_type) in [
            (Operation::Test, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/sshd_config"),
            (Operation::Schema, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/sshd_config"),
            (Operation::Delete, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/Subsystem"),
            (Operation::Export, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/SubsystemList"),
            (Operation::Get, ExecutionType::Actual, "Other/Resource"),
            (Operation::Get, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/Subsystem"),
            (Operation::Get, ExecutionType::Actual, "Microsoft.OpenSSH.SSHD/SubsystemList"),
            (Operation::Set, ExecutionType::WhatIf, "Microsoft.OpenSSH.SSHD/sshd_config"),
        ] {
            let result = invoke(params(operation, execution_type, resource_type, None));
            assert_eq!(result.err().map(|err| err.code), Some(-32602));
        }
    }

    #[test]
    fn reports_resource_errors() {
        let result = invoke(params(Operation::Set, ExecutionType::WhatIf, "Microsoft.OpenSSH.SSHD/Windows",
            Some(json!({"shell": 1}))));
        assert_eq!(result.err().map(|err| err.code), Some(-32000));
    }
}
