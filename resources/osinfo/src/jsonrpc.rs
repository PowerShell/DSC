// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{InvokeParams, Operation, RpcError};
use dsc_lib_osinfo::{OsInfo, perform_test};
use rust_i18n::t;
use serde_json::Value;

const RESOURCE_TYPE: &str = "Microsoft/OSInfo";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    // Like the executable commands, get and export ignore input; DSC validates it against the manifest schema.
    let result = match params.operation {
        Operation::Get => serde_json::to_value(OsInfo::new(false)),
        Operation::Test => {
            let properties = Value::Object(params.properties.unwrap_or_default());
            let result = perform_test(&properties.to_string()).map_err(RpcError::invalid_params)?;
            serde_json::to_value(result)
        },
        Operation::Export => serde_json::to_value(vec![OsInfo::new(true)]),
        operation => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str()))),
    };
    result.map_err(RpcError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsc_lib_jsonrpc::ExecutionType;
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
    fn get_test_and_export() {
        let actual = serde_json::to_value(OsInfo::new(false)).unwrap();
        assert_eq!(invoke(params(Operation::Get, Value::Null)).ok(), Some(actual.clone()));
        let matching = invoke(params(Operation::Test, json!({"family": actual["family"]}))).ok().unwrap();
        assert_eq!(matching["_inDesiredState"], true);
        let mismatching = invoke(params(Operation::Test, json!({"version": "0.0.0-nonexistent"}))).ok().unwrap();
        assert_eq!(mismatching["_inDesiredState"], false);
        assert_eq!(invoke(params(Operation::Export, Value::Null)).ok(),
            Some(serde_json::to_value(vec![OsInfo::new(true)]).unwrap()));
    }

    #[test]
    fn rejects_invalid_invocations() {
        let mut other = params(Operation::Get, Value::Null);
        other.resource_type = "Other/OSInfo".into();
        let mut invalid = vec![other, params(Operation::Set, json!({})), params(Operation::Schema, Value::Null)];
        for properties in [json!({"unknown": true}), json!({"family": 123})] {
            invalid.push(params(Operation::Test, properties));
        }
        for params in invalid {
            assert_eq!(invoke(params).err().map(|err| err.code), Some(-32602));
        }
    }

    #[test]
    fn get_and_export_accept_schema_valid_input() {
        let properties = json!({"$id": "id", "bitness": 64.0});
        assert!(invoke(params(Operation::Get, properties.clone())).is_ok());
        assert!(invoke(params(Operation::Export, properties)).is_ok());
    }
}
