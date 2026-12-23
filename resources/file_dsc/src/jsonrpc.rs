// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde::Serialize;
use serde_json::Value;

use crate::file;
use crate::types::{FileAccessControlList, FileContent};

const CONTENT_TYPE: &str = "Microsoft.Filesystem.File/Content";
const ACL_TYPE: &str = "Microsoft.Windows.Filesystem/AccessControlList";

fn to_value<T: Serialize>(result: Result<T, String>) -> Result<Value, RpcError> {
    let value = result.map_err(RpcError::resource)?;
    serde_json::to_value(value).map_err(RpcError::internal)
}

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    let acl = match params.resource_type.as_str() {
        name if name.eq_ignore_ascii_case(CONTENT_TYPE) => false,
        name if name.eq_ignore_ascii_case(ACL_TYPE) => true,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type))),
    };
    let operation = params.operation;
    // Only the ACL resource declares native what-if support for set.
    let what_if = params.execution_type == ExecutionType::WhatIf;
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Test)
        || (what_if && (operation != Operation::Set || !acl))
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    let properties = params.properties.map(Value::Object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.missingProperties")))?;
    if acl {
        let input: FileAccessControlList = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
        return invoke_acl(operation, what_if, &input);
    }
    let input: FileContent = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    match operation {
        Operation::Get => to_value(file::get(&input)),
        Operation::Set => to_value(file::set(&input)),
        _ => to_value(file::test(&input)),
    }
}

#[cfg(windows)]
fn invoke_acl(operation: Operation, what_if: bool, input: &FileAccessControlList) -> Result<Value, RpcError> {
    match operation {
        Operation::Get => to_value(crate::acl::get(input)),
        Operation::Set => to_value(crate::acl::set(input, what_if)),
        _ => to_value(crate::acl::test(input)),
    }
}

#[cfg(not(windows))]
fn invoke_acl(_operation: Operation, _what_if: bool, _input: &FileAccessControlList) -> Result<Value, RpcError> {
    Err(RpcError::resource(t!("acl.windowsOnly")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(params: Value) -> Result<Value, RpcError> {
        invoke(serde_json::from_value(params).unwrap())
    }

    fn content(operation: &str, properties: Value) -> Value {
        json!({"operation": operation, "executionType": "actual", "resourceType": CONTENT_TYPE, "properties": properties})
    }

    #[test]
    fn rejects_unsupported_invocations() {
        let valid = content("get", json!({"path": "file.txt"}));
        for (field, value) in [
            ("operation", json!("export")), ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("whatIf")), ("resourceType", json!("Other/File")),
            ("properties", json!({"path": "file.txt", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(call(params).err().map(|err| err.code), Some(-32602), "{field}");
        }
        let mut missing = valid;
        missing.as_object_mut().unwrap().remove("properties");
        assert_eq!(call(missing).err().map(|err| err.code), Some(-32602));
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        let mut params = content("get", json!({"path": ""}));
        params["resourceType"] = json!(CONTENT_TYPE.to_lowercase());
        assert_eq!(call(params).err().map(|err| err.code), Some(-32000));
    }

    #[test]
    fn rejects_what_if_for_acl_operations_other_than_set() {
        for operation in ["get", "test"] {
            let result = call(json!({"operation": operation, "executionType": "whatIf",
                "resourceType": ACL_TYPE, "properties": {"path": "file.txt"}}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602));
        }
    }

    #[test]
    fn manages_file_content() {
        let directory = std::env::temp_dir().join(format!("file_dsc_jsonrpc_{}", std::process::id()));
        let path = directory.join("nested").join("file.txt");
        let path = path.to_string_lossy();
        let set = call(content("set", json!({"path": path, "content": "hello"})));
        let get = call(content("get", json!({"path": path})));
        let matching = call(content("test", json!({"path": path, "content": "hello"})));
        let different = call(content("test", json!({"path": path, "content": "other"})));
        let removed = call(content("set", json!({"path": path, "_exist": false})));
        let missing_content = call(content("set", json!({"path": path})));
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(set.ok().unwrap()["content"], "hello");
        assert_eq!(get.ok().unwrap()["sha256"],
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
        assert_eq!(matching.ok().unwrap()["_inDesiredState"], true);
        assert_eq!(different.ok().unwrap()["_inDesiredState"], false);
        assert_eq!(removed.ok().unwrap()["_exist"], false);
        assert_eq!(missing_content.err().map(|err| err.code), Some(-32000));
    }

    #[cfg(not(windows))]
    #[test]
    fn reports_acl_as_windows_only() {
        let result = call(json!({"operation": "get", "executionType": "actual",
            "resourceType": ACL_TYPE, "properties": {"path": "file.txt"}}));
        assert_eq!(result.err().map(|err| err.code), Some(-32000));
    }
}
