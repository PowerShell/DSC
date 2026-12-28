// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::Value;

use crate::{OperationError, export, get, process_info::ProcessInfo};

const RESOURCE_TYPE: &str = "Microsoft.System/Process";

impl From<OperationError> for RpcError {
    fn from(error: OperationError) -> Self {
        match error {
            OperationError::InvalidInput(message) => Self::invalid_params(message),
            OperationError::Resource(message) => Self::resource(message),
        }
    }
}

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let properties = match (params.operation, params.properties) {
        (Operation::Get | Operation::Export, Some(properties)) => properties,
        (Operation::Export, None) => serde_json::Map::new(),
        (Operation::Get, None) => return Err(RpcError::invalid_params(t!("input.missingIdentity"))),
        (operation, _) => {
            return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
        },
    };
    // Option fields would otherwise treat an explicit null as an omitted filter.
    if let Some((property, _)) = properties.iter().find(|(_, value)| value.is_null()) {
        return Err(RpcError::invalid_params(t!("input.nullProperty", property = property)));
    }
    let input: ProcessInfo = serde_json::from_value(Value::Object(properties))
        .map_err(|error| RpcError::invalid_params(t!("input.invalidJson", error = error)))?;
    let result = if params.operation == Operation::Get {
        serde_json::to_value(get(input)?)
    } else {
        serde_json::to_value(export(input)?)
    };
    result.map_err(|error| RpcError::internal(t!("main.serializationFailed", error = error)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsc_lib_jsonrpc::ExecutionType;
    use serde_json::json;

    fn params(operation: Operation, properties: Option<Value>) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: RESOURCE_TYPE.into(),
            properties: properties.map(|properties| properties.as_object().cloned().unwrap()),
            context: Default::default(),
        }
    }

    #[test]
    fn gets_and_exports_current_process() {
        let pid = std::process::id();
        assert_eq!(invoke(params(Operation::Get, Some(json!({"pid": pid})))).unwrap()["pid"], pid);
        let filtered = invoke(params(Operation::Export, Some(json!({"pid": pid})))).unwrap();
        assert_eq!(filtered.as_array().unwrap().len(), 1);
        assert_eq!(filtered[0]["pid"], pid);
        let all = invoke(params(Operation::Export, None)).unwrap();
        assert!(all.as_array().unwrap().iter().any(|process| process["pid"] == pid));
    }

    #[test]
    fn get_without_properties_reports_missing_identity() {
        let error = invoke(params(Operation::Get, None)).unwrap_err();
        assert_eq!(error.code, -32602);
        assert_eq!(error.message, t!("input.missingIdentity"));
    }

    #[test]
    fn accepts_case_insensitive_resource_type() {
        let mut params = params(Operation::Get, Some(json!({"pid": std::process::id()})));
        params.resource_type = "microsoft.system/process".into();
        assert_eq!(invoke(params).unwrap()["pid"], std::process::id());
    }

    #[test]
    fn export_without_matches_returns_empty_array() {
        let result = invoke(params(Operation::Export, Some(json!({"name": "dsc-nonexistent-process-36d97d78*"}))));
        assert_eq!(result.ok(), Some(json!([])));
    }

    #[test]
    fn rejects_invalid_invocations() {
        let mut other_type = params(Operation::Get, Some(json!({"pid": 1})));
        other_type.resource_type = "Other/Process".into();
        for (params, code) in [
            (params(Operation::Get, None), -32602),
            (params(Operation::Get, Some(json!({}))), -32602),
            (params(Operation::Get, Some(json!({"name": "*"}))), -32602),
            (params(Operation::Get, Some(json!({"pid": -1}))), -32602),
            (params(Operation::Get, Some(json!({"unknown": true}))), -32602),
            (params(Operation::Export, Some(json!({"name": ""}))), -32602),
            (params(Operation::Export, Some(json!({"pid": null}))), -32602),
            (params(Operation::Export, Some(json!({"name": null}))), -32602),
            (params(Operation::Get, Some(json!({"pid": 1, "cmdline": null}))), -32602),
            (params(Operation::Set, Some(json!({"pid": 1}))), -32602),
            (params(Operation::Schema, None), -32602),
            (other_type, -32602),
            (params(Operation::Get, Some(json!({"name": "dsc-nonexistent-process-36d97d78"}))), -32000),
        ] {
            assert_eq!(invoke(params).err().map(|err| err.code), Some(code));
        }
    }
}
