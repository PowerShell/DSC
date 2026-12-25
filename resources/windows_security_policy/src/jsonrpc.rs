// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Value, json};

use crate::types::{SecurityPolicyError, UserRightsAssignment};

const RESOURCE_TYPE: &str = "Microsoft.Windows/UserRightsAssignment";

/// A validated `dsc_invoke` request.
pub enum Request {
    Get(UserRightsAssignment),
    Set { input: UserRightsAssignment, what_if: bool },
    Test(UserRightsAssignment),
    Export,
}

/// The operations that carry out validated requests, so that the protocol can be exercised
/// without changing the local security policy.
pub trait Operations {
    fn get(&self, input: &UserRightsAssignment) -> Result<UserRightsAssignment, SecurityPolicyError>;
    fn set(&self, input: &UserRightsAssignment, what_if: bool) -> Result<UserRightsAssignment, SecurityPolicyError>;
    fn test(&self, input: &UserRightsAssignment) -> Result<(UserRightsAssignment, Vec<String>), SecurityPolicyError>;
    fn export(&self) -> Result<Vec<UserRightsAssignment>, SecurityPolicyError>;
}

/// The operations backed by the local security policy.
#[cfg(windows)]
pub struct UserRights;

#[cfg(windows)]
impl Operations for UserRights {
    fn get(&self, input: &UserRightsAssignment) -> Result<UserRightsAssignment, SecurityPolicyError> {
        crate::user_rights::get(input)
    }

    fn set(&self, input: &UserRightsAssignment, what_if: bool) -> Result<UserRightsAssignment, SecurityPolicyError> {
        crate::user_rights::set(input, what_if)
    }

    fn test(&self, input: &UserRightsAssignment) -> Result<(UserRightsAssignment, Vec<String>), SecurityPolicyError> {
        crate::user_rights::test(input)
    }

    fn export(&self) -> Result<Vec<UserRightsAssignment>, SecurityPolicyError> {
        crate::user_rights::export()
    }
}

fn parse_request(params: InvokeParams) -> Result<Request, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let operation = params.operation;
    if operation == Operation::Export {
        // The manifest declares that export doesn't support filtering.
        if params.properties.is_some() {
            return Err(RpcError::invalid_params(t!("jsonrpc.exportFilteringNotSupported")));
        }
        return Ok(Request::Export);
    }
    if !matches!(operation, Operation::Get | Operation::Set | Operation::Test) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str())));
    }
    let properties = params.properties
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    let input: UserRightsAssignment = serde_json::from_value(Value::Object(properties))
        .map_err(RpcError::invalid_params)?;
    Ok(match operation {
        Operation::Get => Request::Get(input),
        Operation::Test => Request::Test(input),
        _ => Request::Set { input, what_if: params.execution_type == ExecutionType::WhatIf },
    })
}

fn to_value(value: impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(RpcError::internal)
}

/// Handle a `dsc_invoke` request for [`dsc_lib_jsonrpc::serve`].
///
/// # Errors
///
/// Returns invalid parameters for unsupported requests or input, and a resource error when the
/// operation fails.
pub fn invoke(operations: &impl Operations, params: InvokeParams) -> Result<Value, RpcError> {
    let result = match parse_request(params)? {
        Request::Get(input) => operations.get(&input).map(to_value),
        // The manifest declares that set returns the state for both actual and what-if execution.
        Request::Set { input, what_if } => operations.set(&input, what_if).map(to_value),
        Request::Test(input) => operations.test(&input).map(|(state, diff)| {
            Ok(json!({"actualState": to_value(state)?, "diff": diff}))
        }),
        Request::Export => operations.export().map(to_value),
    };
    result.map_err(RpcError::resource)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Metadata;

    /// Echoes its input so that tests can observe how requests are routed.
    struct Fake;

    fn echo(input: &UserRightsAssignment) -> Result<UserRightsAssignment, SecurityPolicyError> {
        if input.right == "SeUnknown" {
            return Err(SecurityPolicyError::InvalidInput("Unknown user right".to_string()));
        }
        Ok(UserRightsAssignment { right: input.right.clone(), identity: input.identity.clone(), ..Default::default() })
    }

    impl Operations for Fake {
        fn get(&self, input: &UserRightsAssignment) -> Result<UserRightsAssignment, SecurityPolicyError> {
            echo(input)
        }

        fn set(&self, input: &UserRightsAssignment, what_if: bool) -> Result<UserRightsAssignment, SecurityPolicyError> {
            let mut state = echo(input)?;
            if what_if {
                state.metadata = Metadata::from_messages(vec!["preview".to_string()]);
            }
            Ok(state)
        }

        fn test(&self, input: &UserRightsAssignment) -> Result<(UserRightsAssignment, Vec<String>), SecurityPolicyError> {
            let mut state = echo(input)?;
            state.in_desired_state = Some(false);
            Ok((state, vec!["identity".to_string()]))
        }

        fn export(&self) -> Result<Vec<UserRightsAssignment>, SecurityPolicyError> {
            Ok(vec![UserRightsAssignment { right: "SeTcbPrivilege".to_string(), identity: Some(Vec::new()), ..Default::default() }])
        }
    }

    fn params(operation: Operation, execution_type: ExecutionType, properties: Option<Value>) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type,
            resource_type: RESOURCE_TYPE.to_string(),
            properties: properties.map(|properties| properties.as_object().cloned().unwrap()),
            context: Default::default(),
        }
    }

    fn get(properties: Value) -> InvokeParams {
        params(Operation::Get, ExecutionType::Actual, Some(properties))
    }

    #[test]
    fn returns_the_shape_each_operation_declares() {
        let input = json!({"right": "SeDenyBatchLogonRight", "identity": ["BUILTIN\\Guests"], "setAction": "add"});
        let result = |params| invoke(&Fake, params).ok().unwrap();
        assert_eq!(result(get(json!({"right": "SeDenyBatchLogonRight"}))), json!({"right": "SeDenyBatchLogonRight"}));
        assert_eq!(
            result(params(Operation::Set, ExecutionType::Actual, Some(input.clone()))),
            json!({"right": "SeDenyBatchLogonRight", "identity": ["BUILTIN\\Guests"]})
        );
        let what_if = result(params(Operation::Set, ExecutionType::WhatIf, Some(input.clone())));
        assert_eq!(what_if["_metadata"]["whatIf"], json!(["preview"]));
        let test = result(params(Operation::Test, ExecutionType::Actual, Some(input)));
        assert_eq!(test["actualState"]["_inDesiredState"], false);
        assert_eq!(test["diff"], json!(["identity"]));
        assert_eq!(
            result(params(Operation::Export, ExecutionType::Actual, None)),
            json!([{"right": "SeTcbPrivilege", "identity": []}])
        );
    }

    #[test]
    fn rejects_invalid_invocations() {
        let mut requests = vec![
            params(Operation::Delete, ExecutionType::Actual, Some(json!({"right": "SeDebugPrivilege"}))),
            params(Operation::Schema, ExecutionType::Actual, None),
            params(Operation::Get, ExecutionType::Actual, None),
            get(json!({})),
            get(json!({"right": "SeDebugPrivilege", "unknown": true})),
            params(Operation::Export, ExecutionType::Actual, Some(json!({}))),
        ];
        let mut other = get(json!({"right": "SeDebugPrivilege"}));
        other.resource_type = "Microsoft.Windows/Registry".to_string();
        requests.push(other);
        for params in requests {
            let error = invoke(&Fake, params).err().unwrap();
            assert_eq!(error.code, -32602);
            assert!(!error.message.is_empty());
        }
    }

    #[test]
    fn matches_the_resource_type_case_insensitively() {
        let mut params = get(json!({"right": "SeDebugPrivilege"}));
        params.resource_type = "microsoft.windows/userrightsassignment".to_string();
        assert_eq!(invoke(&Fake, params).ok().map(|value| value["right"].clone()), Some(json!("SeDebugPrivilege")));
    }

    #[test]
    fn reports_resource_errors() {
        let error = invoke(&Fake, get(json!({"right": "SeUnknown"}))).err().unwrap();
        assert_eq!(error.code, -32000);
        assert_eq!(error.message, "Unknown user right");
    }

    #[test]
    fn serves_requests_until_exit() {
        let requests = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersions": [1]}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "dsc_invoke", "params": {
                "operation": "get", "executionType": "actual", "resourceType": RESOURCE_TYPE,
                "properties": {"right": "SeUnknown"}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "dsc_invoke", "params": {
                "operation": "get", "executionType": "actual", "resourceType": RESOURCE_TYPE,
                "properties": {"right": "SeDebugPrivilege"}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ];
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let mut output = Vec::new();
        dsc_lib_jsonrpc::serve(std::io::Cursor::new(input), &mut output, |params, _| invoke(&Fake, params)).unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(responses.len(), 4);
        assert_eq!(responses[1]["error"]["code"], -32000);
        assert_eq!(responses[2]["result"]["right"], "SeDebugPrivilege");
    }
}
