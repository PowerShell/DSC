// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::{cache::{self, CacheSettings}, types::FullyQualifiedTypeName};
use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use schemars::schema_for;
use serde_json::{Map, Value, json};

use crate::differences;

const RESOURCE_TYPE: &str = "Microsoft.DSC.Cache/Settings";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if params.resource_type.parse::<FullyQualifiedTypeName>().ok().is_none_or(|name| name != RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let operation = params.operation;
    // The manifest doesn't declare native what-if, so only actual set requests are valid.
    if !matches!(operation, Operation::Schema | Operation::Get | Operation::Set | Operation::Test)
        || (operation == Operation::Set && params.execution_type == ExecutionType::WhatIf)
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    if operation == Operation::Schema {
        return serde_json::to_value(schema_for!(CacheSettings)).map_err(RpcError::internal);
    }
    let properties = match params.properties {
        Some(properties) => properties,
        None if operation == Operation::Get => Map::new(),
        None => return Err(RpcError::invalid_params(t!("jsonrpc.missingProperties"))),
    };
    let input: CacheSettings = serde_json::from_value(Value::Object(properties))
        .map_err(|err| RpcError::invalid_params(t!("main.invalidInput", error = err)))?;
    let settings = if operation == Operation::Set { cache::set_settings(&input) } else { cache::get_settings() }
        .map_err(RpcError::resource)?;
    let state = serde_json::to_value(&settings).map_err(RpcError::internal)?;
    if operation == Operation::Test {
        return Ok(json!({"actualState": state, "diff": differences(&input, &settings)}));
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(operation: Operation, resource_type: &str, properties: Option<Value>) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: resource_type.into(),
            properties: properties.and_then(|value| value.as_object().cloned()),
            context: Default::default(),
        }
    }

    #[test]
    fn returns_schema_with_case_insensitive_resource_type() {
        for resource_type in [RESOURCE_TYPE.to_string(), RESOURCE_TYPE.to_lowercase()] {
            let result = invoke(params(Operation::Schema, &resource_type, None)).unwrap();
            assert_eq!(result, serde_json::to_value(schema_for!(CacheSettings)).unwrap());
        }
    }

    #[test]
    fn rejects_invalid_invocations() {
        let valid = Some(json!({"maxCacheSizeMB": 1}));
        for (operation, resource_type, properties) in [
            (Operation::Delete, RESOURCE_TYPE, valid.clone()),
            (Operation::Export, RESOURCE_TYPE, valid.clone()),
            (Operation::Test, "Other/Settings", valid.clone()),
            (Operation::Test, "not a type", valid.clone()),
            (Operation::Test, RESOURCE_TYPE, None),
            (Operation::Set, RESOURCE_TYPE, None),
            (Operation::Test, RESOURCE_TYPE, Some(json!({"unknown": true}))),
            (Operation::Test, RESOURCE_TYPE, Some(json!({"maxCacheSizeMB": -1}))),
        ] {
            let error = invoke(params(operation, resource_type, properties)).unwrap_err();
            assert_eq!(error.code, -32602, "{operation:?} {resource_type}");
        }
        let mut what_if = params(Operation::Set, RESOURCE_TYPE, valid);
        what_if.execution_type = ExecutionType::WhatIf;
        assert_eq!(invoke(what_if).unwrap_err().code, -32602);
    }
}
