// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use schemars::schema_for;
use serde_json::{Value, json};

use crate::settings::{self, RegistryList};

const RESOURCE_TYPE: &str = "Microsoft.Registry.OpenContainerInitiative/Registry";

fn state_and_diff(result: Result<(RegistryList, Vec<String>), String>) -> Result<Value, RpcError> {
    let (state, diff) = result.map_err(RpcError::resource)?;
    Ok(json!({"actualState": serde_json::to_value(state).map_err(RpcError::internal)?, "diff": diff}))
}

/// Handle a `dsc_invoke` request for the Registry resource.
///
/// # Errors
///
/// Returns invalid parameters for unsupported resource types, operations, or input, and a resource
/// error when reading or writing settings fails.
pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let operation = params.operation;
    if operation == Operation::Schema {
        return serde_json::to_value(schema_for!(RegistryList)).map_err(RpcError::internal);
    }
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Test | Operation::Export) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    let properties = Value::Object(params.properties.unwrap_or_default());
    let input: RegistryList = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    settings::validate_input(&input, operation == Operation::Set).map_err(RpcError::invalid_params)?;
    match operation {
        Operation::Set if params.execution_type == ExecutionType::WhatIf => state_and_diff(settings::preview(&input)),
        Operation::Set => state_and_diff(settings::set(&input)),
        Operation::Test => state_and_diff(settings::test(&input)),
        _ => {
            let mut state = settings::get(&input).map_err(RpcError::resource)?;
            let export = operation == Operation::Export;
            if export {
                state.name = Some(t!("main.exportName").to_string());
            }
            let state = serde_json::to_value(state).map_err(RpcError::internal)?;
            Ok(if export { json!([state]) } else { state })
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(operation: Operation, resource_type: &str, properties: Value) -> InvokeParams {
        serde_json::from_value(json!({
            "operation": operation.as_str(), "executionType": "actual",
            "resourceType": resource_type, "properties": properties,
        })).unwrap()
    }

    #[test]
    fn returns_schema_for_any_resource_type_casing() {
        let expected = serde_json::to_value(schema_for!(RegistryList)).unwrap();
        for resource_type in [RESOURCE_TYPE.to_string(), RESOURCE_TYPE.to_lowercase()] {
            let result = invoke(params(Operation::Schema, &resource_type, json!({})));
            assert_eq!(result.ok(), Some(expected.clone()));
        }
    }

    #[test]
    fn rejects_invalid_invocations_before_touching_settings() {
        let valid = json!({"registries": {"public": {"location": "example.com"}}});
        for (operation, resource_type, properties) in [
            (Operation::Delete, RESOURCE_TYPE, valid.clone()),
            (Operation::WhatIf, RESOURCE_TYPE, valid.clone()),
            (Operation::Set, "Other/Registry", valid.clone()),
            (Operation::Set, RESOURCE_TYPE, json!({})),
            (Operation::Set, RESOURCE_TYPE, json!({"registries": {"local": {"location": "example.com"}}})),
            (Operation::Set, RESOURCE_TYPE, json!({"policy": true, "registries": {}})),
            (Operation::Get, RESOURCE_TYPE, json!({"unknown": true})),
        ] {
            let result = invoke(params(operation, resource_type, properties));
            assert_eq!(result.err().map(|err| err.code), Some(-32602), "{}", operation.as_str());
        }
    }

    #[test]
    fn rejects_null_properties_at_the_protocol_layer() {
        let result = serde_json::from_value::<InvokeParams>(json!({
            "operation": "get", "executionType": "actual", "resourceType": RESOURCE_TYPE, "properties": null,
        }));
        assert!(result.is_err());
    }
}
