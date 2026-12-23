// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::types::{SecurityPolicyError, UserRightsAssignment};

const RESOURCE_TYPE: &str = "Microsoft.Windows/UserRightsAssignment";

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Uninitialized,
    Running,
    Shutdown,
}

pub struct RpcError {
    code: i32,
    message: String,
}

impl RpcError {
    fn new(code: i32, message: impl ToString) -> Self {
        Self { code, message: message.to_string() }
    }

    fn invalid_params(message: impl ToString) -> Self {
        Self::new(-32602, message)
    }
}

impl From<SecurityPolicyError> for RpcError {
    fn from(error: SecurityPolicyError) -> Self {
        Self::new(-32000, error)
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ExecutionType {
    Actual,
    WhatIf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: String,
    execution_type: ExecutionType,
    resource_type: String,
    properties: Option<Value>,
}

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

fn parse_request(params: Value) -> Result<Request, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let operation = params.operation.as_str();
    if !matches!(operation, "get" | "set" | "test" | "export") {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation)));
    }
    if operation == "export" {
        // The manifest declares that export doesn't support filtering.
        if params.properties.is_some() {
            return Err(RpcError::invalid_params(t!("jsonrpc.exportFilteringNotSupported")));
        }
        return Ok(Request::Export);
    }
    let properties = params.properties.filter(Value::is_object)
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
    let input: UserRightsAssignment = serde_json::from_value(properties).map_err(RpcError::invalid_params)?;
    Ok(match operation {
        "get" => Request::Get(input),
        "test" => Request::Test(input),
        _ => Request::Set { input, what_if: params.execution_type == ExecutionType::WhatIf },
    })
}

fn to_value(value: impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, err))
}

fn invoke(operations: &impl Operations, params: Value) -> Result<Value, RpcError> {
    match parse_request(params)? {
        Request::Get(input) => to_value(operations.get(&input)?),
        // The manifest declares that set returns the state for both actual and what-if execution.
        Request::Set { input, what_if } => to_value(operations.set(&input, what_if)?),
        Request::Test(input) => {
            let (state, diff) = operations.test(&input)?;
            Ok(json!({"actualState": to_value(state)?, "diff": diff}))
        },
        Request::Export => to_value(operations.export()?),
    }
}

fn dispatch(operations: &impl Operations, method: &str, params: Value, state: &mut State) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params.get("protocolVersions").and_then(Value::as_array)
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedVersion")));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1, "operations": ["get", "set", "test", "export"]}))
        },
        "dsc_invoke" if *state == State::Running => invoke(operations, params),
        "shutdown" if *state == State::Running => {
            *state = State::Shutdown;
            Ok(Value::Null)
        },
        "initialize" | "dsc_invoke" | "shutdown" => {
            Err(RpcError::new(-32600, t!("jsonrpc.invalidLifecycle")))
        },
        _ => Err(RpcError::new(-32601, t!("jsonrpc.methodNotFound", method = method))),
    }
}

fn write_response(output: &mut impl Write, id: &Value, result: Result<Value, RpcError>) -> io::Result<()> {
    let response = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(err) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": err.code, "message": err.message}}),
    };
    serde_json::to_writer(&mut *output, &response)?;
    writeln!(output)?;
    output.flush()
}

/// Serve JSON-RPC requests, one per line, until the `exit` notification.
///
/// # Errors
///
/// Returns an error when reading or writing fails, or when the input ends or `exit` arrives
/// before `shutdown`.
pub fn serve(operations: &impl Operations, input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut state = State::default();
    for line in input.lines() {
        let request: Value = match serde_json::from_str(&line?) {
            Ok(request) => request,
            Err(err) => {
                write_response(output, &Value::Null, Err(RpcError::new(-32700, err)))?;
                continue;
            },
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str);
        let Some(method) = method.filter(|_| request["jsonrpc"] == "2.0"
            && (request.get("id").is_none() || id.is_i64() || id.is_u64() || id.is_string()))
        else {
            write_response(output, &Value::Null, Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))))?;
            continue;
        };
        if request.get("id").is_none() {
            if method == "exit" {
                return if state == State::Shutdown {
                    Ok(())
                } else {
                    Err(io::Error::other(t!("jsonrpc.unexpectedExit").to_string()))
                };
            }
            continue;
        }
        let result = dispatch(operations, method, request.get("params").cloned().unwrap_or(Value::Null), &mut state);
        write_response(output, &id, result)?;
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, t!("jsonrpc.unexpectedEnd").to_string()))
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

    fn run(requests: &[Value]) -> Vec<Value> {
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let mut output = Vec::new();
        serve(&Fake, io::Cursor::new(input), &mut output).unwrap();
        String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn initialize() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersions": [1]}})
    }

    fn shutdown() -> Value {
        json!({"jsonrpc": "2.0", "id": 100, "method": "shutdown"})
    }

    fn exit() -> Value {
        json!({"jsonrpc": "2.0", "method": "exit"})
    }

    fn request(id: i64, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "dsc_invoke", "params": params})
    }

    fn params(operation: &str, execution_type: &str, properties: Option<Value>) -> Value {
        let mut params = json!({"operation": operation, "executionType": execution_type, "resourceType": RESOURCE_TYPE});
        if let Some(properties) = properties {
            params["properties"] = properties;
        }
        params
    }

    #[test]
    fn returns_the_shape_each_operation_declares() {
        let input = json!({"right": "SeDenyBatchLogonRight", "identity": ["BUILTIN\\Guests"], "setAction": "add"});
        let responses = run(&[
            initialize(),
            request(2, params("get", "actual", Some(json!({"right": "SeDenyBatchLogonRight"})))),
            request(3, params("set", "actual", Some(input.clone()))),
            request(4, params("set", "whatIf", Some(input.clone()))),
            request(5, params("test", "actual", Some(input))),
            request(6, params("export", "actual", None)),
            shutdown(), exit(),
        ]);
        assert_eq!(responses.len(), 7);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[0]["result"]["operations"], json!(["get", "set", "test", "export"]));
        assert_eq!(responses[1]["result"], json!({"right": "SeDenyBatchLogonRight"}));
        assert_eq!(responses[2]["result"], json!({"right": "SeDenyBatchLogonRight", "identity": ["BUILTIN\\Guests"]}));
        assert_eq!(responses[3]["result"]["_metadata"]["whatIf"], json!(["preview"]));
        assert_eq!(responses[4]["result"]["actualState"]["_inDesiredState"], false);
        assert_eq!(responses[4]["result"]["diff"], json!(["identity"]));
        assert_eq!(responses[5]["result"], json!([{"right": "SeTcbPrivilege", "identity": []}]));
        assert_eq!(responses[6]["result"], Value::Null);
    }

    #[test]
    fn rejects_invalid_invocations_and_continues() {
        let valid = params("get", "actual", Some(json!({"right": "SeDebugPrivilege"})));
        let mut requests = vec![initialize()];
        for (field, value) in [
            ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("invalid")), ("resourceType", json!("Microsoft.Windows/Registry")),
            ("properties", json!([])), ("properties", Value::Null), ("properties", json!({})),
            ("properties", json!({"right": "SeDebugPrivilege", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(request(2, params));
        }
        requests.extend([
            request(3, params("export", "actual", Some(json!({})))),
            request(4, Value::Null),
            request(5, valid),
            shutdown(), exit(),
        ]);
        let responses = run(&requests);
        for response in &responses[1..11] {
            assert_eq!(response["error"]["code"], -32602);
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
        assert_eq!(responses[11]["result"]["right"], "SeDebugPrivilege");
    }

    #[test]
    fn matches_the_resource_type_case_insensitively() {
        let mut params = params("get", "actual", Some(json!({"right": "SeDebugPrivilege"})));
        params["resourceType"] = json!("microsoft.windows/userrightsassignment");
        assert_eq!(invoke(&Fake, params).ok().map(|value| value["right"].clone()), Some(json!("SeDebugPrivilege")));
    }

    #[test]
    fn reports_resource_errors_without_ending_the_session() {
        let responses = run(&[
            initialize(),
            request(2, params("get", "actual", Some(json!({"right": "SeUnknown"})))),
            request(3, params("get", "actual", Some(json!({"right": "SeDebugPrivilege"})))),
            shutdown(), exit(),
        ]);
        assert_eq!(responses[1]["error"]["code"], -32000);
        assert_eq!(responses[1]["error"]["message"], "Unknown user right");
        assert_eq!(responses[2]["result"]["right"], "SeDebugPrivilege");
    }

    #[test]
    fn enforces_lifecycle_order() {
        let responses = run(&[
            request(0, json!({})), initialize(), initialize(), shutdown(),
            request(2, json!({})), exit(),
        ]);
        for index in [0, 2, 4] {
            assert_eq!(responses[index]["error"]["code"], -32600);
        }
    }

    #[test]
    fn rejects_unsupported_version_without_initializing() {
        let responses = run(&[
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersions": [2]}}),
            initialize(), shutdown(), exit(),
        ]);
        assert_eq!(responses[0]["error"]["code"], -32602);
        assert_eq!(responses[1]["result"]["protocolVersion"], 1);
    }

    #[test]
    fn handles_malformed_messages_and_unknown_methods() {
        let mut input = String::from("not json\n");
        for request in [
            json!([]), json!({"jsonrpc": "1.0", "id": 2, "method": "initialize"}),
            json!({"jsonrpc": "2.0", "id": true, "method": "initialize"}),
            initialize(), json!({"jsonrpc": "2.0", "id": "unknown", "method": "unknown"}),
            json!({"jsonrpc": "2.0", "method": "unknown"}), shutdown(), exit(),
        ] {
            input.push_str(&format!("{request}\n"));
        }
        let mut output = Vec::new();
        serve(&Fake, io::Cursor::new(input), &mut output).unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(responses.len(), 7);
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[0]["id"], Value::Null);
        for response in &responses[1..=3] {
            assert_eq!(response["error"]["code"], -32600);
        }
        assert_eq!(responses[5]["error"]["code"], -32601);
        assert_eq!(responses[5]["id"], "unknown");
    }

    #[test]
    fn requires_shutdown_and_exit() {
        assert!(serve(&Fake, io::Cursor::new(format!("{}\n", exit())), &mut Vec::new()).is_err());
        assert!(serve(&Fake, io::Cursor::new(format!("{}\n", initialize())), &mut Vec::new()).is_err());
    }
}
