// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use dsc_lib_registry::{RegistryHelper, config::Registry};
use rust_i18n::t;
use schemars::schema_for;
use serde_json::{Value, json};

use crate::types::RegistryList;

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    let list = match params.resource_type.as_str() {
        name if name.eq_ignore_ascii_case("Microsoft.Windows/Registry") => false,
        name if name.eq_ignore_ascii_case("Microsoft.Windows/RegistryList") => true,
        _ => {
            return Err(RpcError::invalid_params(t!(
                "jsonrpc.unsupportedResource",
                resource = params.resource_type
            )));
        }
    };
    let operation = params.operation;
    if operation == Operation::Schema {
        let schema = if list {
            schema_for!(RegistryList)
        } else {
            schema_for!(Registry)
        };
        return serde_json::to_value(schema).map_err(RpcError::internal);
    }
    if !matches!(
        operation,
        Operation::Get | Operation::Set | Operation::Test | Operation::Delete
    ) || (list && operation == Operation::Delete)
    {
        return Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedOperation",
            operation = operation.as_str()
        )));
    }
    let properties = params
        .properties
        .map(Value::Object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.missingProperties")))?;
    if list {
        let mut registry_list: RegistryList =
            serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
        registry_list.inherit_registry_file_path();
        let mut entries = Vec::new();
        for registry in registry_list.registry_entries {
            let result = invoke_registry(operation, params.execution_type, &registry)?;
            if matches!(operation, Operation::Get | Operation::Test)
                || params.execution_type == ExecutionType::WhatIf
            {
                entries.push(result);
            }
        }
        return if operation == Operation::Set && params.execution_type == ExecutionType::Actual {
            Ok(Value::Null)
        } else if operation == Operation::Test {
            let in_desired_state = entries.iter().all(|entry| entry["_inDesiredState"] == true);
            Ok(json!({"registryEntries": entries, "_inDesiredState": in_desired_state}))
        } else {
            Ok(json!({"registryEntries": entries}))
        };
    }
    let registry: Registry =
        serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    invoke_registry(operation, params.execution_type, &registry)
}

fn invoke_registry(
    operation: Operation,
    execution_type: ExecutionType,
    registry: &Registry,
) -> Result<Value, RpcError> {
    let mut helper =
        RegistryHelper::new_from_registry(registry).map_err(RpcError::invalid_params)?;
    if execution_type == ExecutionType::WhatIf {
        helper.enable_what_if();
    }
    let result = match operation {
        Operation::Get => helper.get().map(Some),
        Operation::Test => helper.test().map(Some),
        Operation::Delete => helper.remove(),
        // Match the CLI's _exist handling, including synthetic deletion during set.
        Operation::Set if registry.exist == Some(false) => helper.remove(),
        Operation::Set => helper.set(),
        _ => {
            return Err(RpcError::invalid_params(t!(
                "jsonrpc.unsupportedOperation",
                operation = operation.as_str()
            )));
        }
    }
    .map_err(RpcError::resource)?;
    if matches!(operation, Operation::Set | Operation::Delete)
        && execution_type == ExecutionType::Actual
    {
        return Ok(Value::Null);
    }
    // An offline delete of a missing key has no preview; return its unchanged state.
    let result = match result {
        Some(registry) => registry,
        None => helper.get().map_err(RpcError::resource)?,
    };
    serde_json::to_value(result).map_err(RpcError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(operation: Operation, resource_type: &str, properties: Value) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: resource_type.into(),
            properties: properties.as_object().cloned(),
            context: Default::default(),
        }
    }

    #[test]
    fn selects_schema_for_each_resource_type_case_insensitively() {
        for (resource_types, schema) in [
            (
                ["Microsoft.Windows/Registry", "microsoft.windows/registry"],
                schema_for!(Registry),
            ),
            (
                [
                    "Microsoft.Windows/RegistryList",
                    "MICROSOFT.Windows/REGISTRYLIST",
                ],
                schema_for!(RegistryList),
            ),
        ] {
            let expected = serde_json::to_value(schema).unwrap();
            for resource_type in resource_types {
                let result = invoke(params(Operation::Schema, resource_type, Value::Null)).unwrap();
                assert_eq!(result, expected, "{resource_type}");
            }
        }
    }

    #[test]
    fn rejects_unsupported_resource_type() {
        let error = invoke(params(Operation::Schema, "Other/Registry", Value::Null)).unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[test]
    fn empty_list_preserves_operation_return_contracts() {
        for (operation, execution, expected) in [
            (
                Operation::Get,
                ExecutionType::Actual,
                json!({"registryEntries": []}),
            ),
            (
                Operation::Test,
                ExecutionType::Actual,
                json!({"registryEntries": [], "_inDesiredState": true}),
            ),
            (Operation::Set, ExecutionType::Actual, Value::Null),
            (
                Operation::Set,
                ExecutionType::WhatIf,
                json!({"registryEntries": []}),
            ),
        ] {
            let mut params = params(
                operation,
                "Microsoft.Windows/RegistryList",
                json!({"registryEntries": []}),
            );
            params.execution_type = execution;
            assert_eq!(invoke(params).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_invalid_list_input_and_undeclared_delete() {
        for (operation, properties) in [
            (Operation::Delete, json!({"registryEntries": []})),
            (Operation::Get, json!({})),
            (Operation::Set, json!({"registryEntries": {}})),
            (
                Operation::Set,
                json!({"registryEntries": [{"keyPath": "HKCU"}, {}]}),
            ),
        ] {
            let error = invoke(params(
                operation,
                "Microsoft.Windows/RegistryList",
                properties,
            ))
            .unwrap_err();
            assert_eq!(error.code, -32602);
        }
    }

    #[test]
    fn rejects_invalid_properties() {
        for properties in [
            Value::Null,
            json!({}),
            json!({"keyPath": "INVALID\\Key"}),
            json!({"keyPath": "HKCU", "unknown": true}),
        ] {
            let error = invoke(params(
                Operation::Get,
                "Microsoft.Windows/Registry",
                properties,
            ))
            .unwrap_err();
            assert_eq!(error.code, -32602);
        }
    }
}
