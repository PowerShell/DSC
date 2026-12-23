// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(windows)]
use crate::types::AuditError;

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Uninitialized,
    Running,
    Shutdown,
}

struct RpcError {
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

#[cfg(windows)]
impl From<AuditError> for RpcError {
    fn from(error: AuditError) -> Self {
        match error {
            AuditError::InvalidInput(_) => Self::invalid_params(error),
            AuditError::ElevationRequired | AuditError::Audit(_) => Self::new(-32000, error),
        }
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ExecutionType {
    Actual,
    WhatIf,
}

#[derive(Clone, Copy)]
enum Target {
    Subcategory,
    SubcategoryList,
    Option,
}

#[derive(Clone, Copy)]
enum Operation {
    Get,
    Set,
    Export,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: String,
    execution_type: ExecutionType,
    resource_type: String,
    properties: Option<Value>,
}

fn invoke(params: Value) -> Result<Value, RpcError> {
    let params: InvokeParams = serde_json::from_value(params).map_err(RpcError::invalid_params)?;
    // Resource type names are case-insensitive, like DSC discovery.
    let target = [
        ("Microsoft.Windows/AuditPolicy", Target::Subcategory),
        ("Microsoft.Windows/AuditPolicyList", Target::SubcategoryList),
        ("Microsoft.Windows/AuditPolicyOption", Target::Option),
    ].into_iter()
        .find_map(|(name, target)| name.eq_ignore_ascii_case(&params.resource_type).then_some(target))
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)))?;
    let operation = match params.operation.as_str() {
        "get" => Operation::Get,
        "set" => Operation::Set,
        "export" => Operation::Export,
        _ => return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = params.operation))),
    };
    // Only set can be previewed; every other operation never changes the system.
    let what_if = matches!(operation, Operation::Set) && params.execution_type == ExecutionType::WhatIf;
    // Export doesn't support filtering, so any properties are ignored just like the CLI does.
    let properties = match operation {
        Operation::Export => Value::Null,
        Operation::Get | Operation::Set => params.properties.filter(Value::is_object)
            .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?,
    };
    // The schema requires at least one entry, but direct protocol clients skip schema validation.
    if matches!(target, Target::SubcategoryList)
        && properties.get("policies").and_then(Value::as_array).is_some_and(Vec::is_empty)
    {
        return Err(RpcError::invalid_params(t!("jsonrpc.emptyPolicies")));
    }
    run(target, operation, properties, what_if)
}

fn parse<T: serde::de::DeserializeOwned>(properties: Value) -> Result<T, RpcError> {
    serde_json::from_value(properties).map_err(RpcError::invalid_params)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|err| RpcError::new(-32603, err))
}

#[cfg(windows)]
fn run(target: Target, operation: Operation, properties: Value, what_if: bool) -> Result<Value, RpcError> {
    use crate::{audit, options, types::{AuditPolicy, AuditPolicyList, AuditPolicyOption}};

    match (target, operation) {
        (Target::Subcategory, Operation::Get) => to_value(&audit::get_audit_policy(&parse::<AuditPolicy>(properties)?)?),
        (Target::Subcategory, Operation::Set) => to_value(&audit::set_audit_policy(&parse::<AuditPolicy>(properties)?, what_if)?),
        (Target::Subcategory, Operation::Export) => to_value(&audit::export_audit_policies()?),
        (Target::SubcategoryList, Operation::Get) => to_value(&audit::get_audit_policy_list(&parse::<AuditPolicyList>(properties)?)?),
        (Target::SubcategoryList, Operation::Set) => to_value(&audit::set_audit_policy_list(&parse::<AuditPolicyList>(properties)?, what_if)?),
        (Target::SubcategoryList, Operation::Export) => to_value(&[audit::export_audit_policy_list()?]),
        (Target::Option, Operation::Get) => to_value(&options::get_option(&parse::<AuditPolicyOption>(properties)?)?),
        (Target::Option, Operation::Set) => to_value(&options::set_option(&parse::<AuditPolicyOption>(properties)?, what_if)?),
        (Target::Option, Operation::Export) => to_value(&options::export_options()?),
    }
}

#[cfg(not(windows))]
fn run(target: Target, operation: Operation, properties: Value, _what_if: bool) -> Result<Value, RpcError> {
    use crate::types::{AuditPolicy, AuditPolicyList, AuditPolicyOption};

    // Validate the input so protocol behavior matches Windows up to the point where the OS is used.
    if !matches!(operation, Operation::Export) {
        match target {
            Target::Subcategory => { parse::<AuditPolicy>(properties)?; },
            Target::SubcategoryList => { parse::<AuditPolicyList>(properties)?; },
            Target::Option => { parse::<AuditPolicyOption>(properties)?; },
        }
    }
    Err(RpcError::new(-32000, t!("main.windowsOnly")))
}

fn dispatch(method: &str, params: Value, state: &mut State) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params.get("protocolVersions").and_then(Value::as_array)
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedVersion")));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1}))
        },
        "dsc_invoke" if *state == State::Running => invoke(params),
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

/// Serve resource operations over newline-delimited JSON-RPC until the `exit` notification.
///
/// # Errors
///
/// Returns an error when reading or writing fails, the input ends before `exit`, or `exit`
/// arrives before a successful `shutdown`.
pub fn serve(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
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
        let Some(method) = method.filter(|_| request.is_object() && request["jsonrpc"] == "2.0"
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
        let result = dispatch(method, request.get("params").cloned().unwrap_or(Value::Null), &mut state);
        write_response(output, &id, result)?;
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, t!("jsonrpc.unexpectedEnd").to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(requests: &[Value]) -> Vec<Value> {
        let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output).unwrap();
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

    #[test]
    fn lifecycle_round_trip() {
        let responses = run(&[initialize(), shutdown(), exit()]);
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0]["id"], 1);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["id"], 100);
        assert_eq!(responses[1]["result"], Value::Null);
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
    fn rejects_invalid_invocations_and_continues() {
        let valid = json!({"operation": "get", "executionType": "actual",
            "resourceType": "Microsoft.Windows/AuditPolicy", "properties": {"subcategory": "Logon"}});
        let mut requests = vec![initialize()];
        for (field, value) in [
            ("operation", json!("test")), ("operation", json!("delete")), ("operation", json!("schema")),
            ("executionType", json!("invalid")), ("resourceType", json!("Microsoft.Windows/Registry")),
            ("properties", json!([])), ("properties", Value::Null),
            ("properties", json!({"subcategory": "Logon", "unknown": true})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            requests.push(request(2, params));
        }
        requests.extend([request(3, Value::Null), shutdown(), exit()]);
        let responses = run(&requests);
        assert_eq!(responses.len(), 11);
        for response in &responses[1..10] {
            assert_eq!(response["error"]["code"], -32602);
            assert!(response.get("result").is_none());
            assert!(response["error"]["message"].is_string());
        }
        assert_eq!(responses[10]["result"], Value::Null);
    }

    #[test]
    fn rejects_properties_that_do_not_match_each_resource_type() {
        for (resource_type, properties) in [
            ("Microsoft.Windows/AuditPolicy", json!({"name": "CrashOnAuditFail"})),
            ("Microsoft.Windows/AuditPolicyList", json!({"policies": {}})),
            ("Microsoft.Windows/AuditPolicyOption", json!({"subcategory": "Logon"})),
        ] {
            let result = invoke(json!({"operation": "set", "executionType": "whatIf",
                "resourceType": resource_type, "properties": properties}));
            assert_eq!(result.err().map(|err| err.code), Some(-32602), "{resource_type}");
        }
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        for resource_type in ["microsoft.windows/auditpolicy", "MICROSOFT.WINDOWS/AUDITPOLICYOPTION"] {
            let result = invoke(json!({"operation": "get", "executionType": "actual",
                "resourceType": resource_type, "properties": {"unknown": true}}));
            // Properties are validated only after the resource type is accepted.
            let err = result.err().unwrap();
            assert!(!err.message.contains(resource_type), "{resource_type}: {}", err.message);
        }
    }

    #[test]
    fn rejects_empty_policy_lists() {
        for (operation, execution) in [("get", "actual"), ("set", "actual"), ("set", "whatIf")] {
            let result = invoke(json!({"operation": operation, "executionType": execution,
                "resourceType": "Microsoft.Windows/AuditPolicyList", "properties": {"policies": []}}));
            let err = result.err().unwrap();
            assert_eq!(err.code, -32602);
            assert_eq!(err.message, t!("jsonrpc.emptyPolicies"));
        }
    }

    #[test]
    fn handles_malformed_messages_and_unknown_methods() {
        let mut input = String::from("not json\n");
        for request in [
            json!([]), json!({"jsonrpc": "1.0", "id": 2, "method": "initialize"}),
            initialize(), json!({"jsonrpc": "2.0", "id": "unknown", "method": "unknown"}),
            json!({"jsonrpc": "2.0", "id": true, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "unknown"}), shutdown(), exit(),
        ] {
            input.push_str(&format!("{request}\n"));
        }
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output).unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(responses.len(), 7);
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[0]["id"], Value::Null);
        assert_eq!(responses[1]["error"]["code"], -32600);
        assert_eq!(responses[2]["error"]["code"], -32600);
        assert_eq!(responses[4]["error"]["code"], -32601);
        assert_eq!(responses[4]["id"], "unknown");
        assert_eq!(responses[5]["error"]["code"], -32600);
        assert_eq!(responses[6]["result"], Value::Null);
    }

    #[test]
    fn requires_shutdown_and_exit() {
        assert!(serve(io::Cursor::new(format!("{}\n", exit())), &mut Vec::new()).is_err());
        assert!(serve(io::Cursor::new(format!("{}\n", initialize())), &mut Vec::new()).is_err());
    }
}
