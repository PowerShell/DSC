// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use serde_json::{Value, json};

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
        Self {
            code,
            message: message.to_string(),
        }
    }

    fn invalid_params(message: impl ToString) -> Self {
        Self::new(-32602, message)
    }
}

fn dispatch(
    method: &str,
    params: Value,
    state: &mut State,
    invoke: &mut impl FnMut(Value) -> Result<Value, RpcError>,
) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params
                .get("protocolVersions")
                .and_then(Value::as_array)
                .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.invalidParams")))?;
            if !versions.contains(&json!(1)) {
                return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedVersion")));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1}))
        }
        "dsc_invoke" if *state == State::Running => invoke(params),
        "shutdown" if *state == State::Running => {
            *state = State::Shutdown;
            Ok(Value::Null)
        }
        "initialize" | "dsc_invoke" | "shutdown" => {
            Err(RpcError::new(-32600, t!("jsonrpc.invalidLifecycle")))
        }
        _ => Err(RpcError::new(
            -32601,
            t!("jsonrpc.methodNotFound", method = method),
        )),
    }
}

fn write_response(
    output: &mut impl Write,
    id: &Value,
    result: Result<Value, RpcError>,
) -> io::Result<()> {
    let response = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(err) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": err.code, "message": err.message}})
        }
    };
    serde_json::to_writer(&mut *output, &response)?;
    writeln!(output)?;
    output.flush()
}

/// Serves JSON-RPC requests until the `exit` notification, dispatching `dsc_invoke` to `invoke`.
pub fn serve(
    input: impl BufRead,
    output: &mut impl Write,
    mut invoke: impl FnMut(Value) -> Result<Value, RpcError>,
) -> io::Result<()> {
    let mut state = State::default();
    for line in input.lines() {
        let request: Value = match serde_json::from_str(&line?) {
            Ok(request) => request,
            Err(err) => {
                write_response(output, &Value::Null, Err(RpcError::new(-32700, err)))?;
                continue;
            }
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str);
        let Some(method) = method.filter(|_| {
            request.is_object()
                && request["jsonrpc"] == "2.0"
                && (request.get("id").is_none() || id.is_i64() || id.is_u64() || id.is_string())
        }) else {
            write_response(
                output,
                &Value::Null,
                Err(RpcError::new(-32600, t!("jsonrpc.invalidRequest"))),
            )?;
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
        let result = dispatch(
            method,
            request.get("params").cloned().unwrap_or(Value::Null),
            &mut state,
            &mut invoke,
        );
        write_response(output, &id, result)?;
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        t!("jsonrpc.unexpectedEnd").to_string(),
    ))
}

#[cfg(windows)]
pub use resource::Invoker;

#[cfg(windows)]
mod resource {
    use rust_i18n::t;
    use serde::Deserialize;
    use serde::de::DeserializeOwned;
    use serde_json::Value;

    use super::RpcError;
    use crate::dism::DismSession;
    use crate::feature_on_demand::{self, types::FeatureOnDemandList};
    use crate::optional_feature::{self, types::OptionalFeatureList};
    use crate::windows_feature::{self, types::WindowsFeatureList};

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

    #[derive(Clone, Copy, PartialEq)]
    enum ResourceKind {
        OptionalFeature,
        FeatureOnDemand,
        WindowsFeature,
    }

    impl ResourceKind {
        fn from_type_name(type_name: &str) -> Option<Self> {
            match type_name {
                "Microsoft.Windows/OptionalFeatureList" => Some(Self::OptionalFeature),
                "Microsoft.Windows/FeatureOnDemandList" => Some(Self::FeatureOnDemand),
                "Microsoft.Windows/WindowsFeatureList" => Some(Self::WindowsFeature),
                _ => None,
            }
        }

        fn list_property(self) -> &'static str {
            match self {
                Self::FeatureOnDemand => "capabilities",
                Self::OptionalFeature | Self::WindowsFeature => "features",
            }
        }

        fn name_property(self) -> &'static str {
            match self {
                Self::FeatureOnDemand => "identity",
                Self::OptionalFeature | Self::WindowsFeature => "featureName",
            }
        }

        fn set_states(self) -> &'static [&'static str] {
            match self {
                Self::FeatureOnDemand => &["Installed", "NotPresent"],
                Self::OptionalFeature | Self::WindowsFeature => {
                    &["Installed", "NotPresent", "Removed"]
                }
            }
        }

        /// Rejects incomplete get/set entries before any entry is applied.
        fn validate_entries(self, entries: &[Value], operation: &str) -> Result<(), RpcError> {
            let fod = self == Self::FeatureOnDemand;
            let set = operation == "set";
            for entry in entries {
                if !entry[self.name_property()].is_string() {
                    let message = match (fod, set) {
                        (true, true) => t!("fod_set.identityRequired"),
                        (true, false) => t!("fod_get.identityRequired"),
                        (false, true) => t!("set.featureNameRequired"),
                        (false, false) => t!("get.featureNameRequired"),
                    };
                    return Err(RpcError::invalid_params(message));
                }
                if !set {
                    continue;
                }
                let Some(state) = entry["state"].as_str() else {
                    let key = if fod {
                        "fod_set.stateRequired"
                    } else {
                        "set.stateRequired"
                    };
                    return Err(RpcError::invalid_params(t!(key)));
                };
                if !self.set_states().contains(&state) {
                    let message = if fod {
                        t!("fod_set.unsupportedDesiredState", state = state)
                    } else {
                        t!("set.unsupportedDesiredState", state = state)
                    };
                    return Err(RpcError::invalid_params(message));
                }
            }
            Ok(())
        }

        fn validate(self, properties: &Value) -> Result<(), RpcError> {
            fn parse<T: DeserializeOwned>(properties: &Value) -> Result<(), RpcError> {
                T::deserialize(properties)
                    .map(|_| ())
                    .map_err(RpcError::invalid_params)
            }
            match self {
                Self::OptionalFeature => parse::<OptionalFeatureList>(properties),
                Self::FeatureOnDemand => parse::<FeatureOnDemandList>(properties),
                Self::WindowsFeature => parse::<WindowsFeatureList>(properties),
            }
        }
    }

    /// Runs DISM resource operations for JSON-RPC requests, reusing one DISM session.
    #[derive(Default)]
    pub struct Invoker {
        session: DismSession,
    }

    impl Invoker {
        pub fn invoke(&mut self, params: Value) -> Result<Value, RpcError> {
            let params: InvokeParams =
                serde_json::from_value(params).map_err(RpcError::invalid_params)?;
            let kind = ResourceKind::from_type_name(&params.resource_type).ok_or_else(|| {
                RpcError::invalid_params(t!(
                    "jsonrpc.unsupportedResource",
                    resource = params.resource_type
                ))
            })?;
            let operation = params.operation.as_str();
            if !matches!(operation, "get" | "set" | "export") {
                return Err(RpcError::invalid_params(t!(
                    "jsonrpc.unsupportedOperation",
                    operation = operation
                )));
            }
            let what_if = params.execution_type == ExecutionType::WhatIf;
            if what_if && !(operation == "set" && kind == ResourceKind::WindowsFeature) {
                return Err(RpcError::invalid_params(t!(
                    "jsonrpc.unsupportedWhatIf",
                    resource = params.resource_type,
                    operation = operation
                )));
            }

            let input = match params.properties {
                Some(properties) if properties.is_object() => {
                    kind.validate(&properties)?;
                    if operation != "export" {
                        let entries = properties[kind.list_property()]
                            .as_array()
                            .filter(|entries| !entries.is_empty())
                            .ok_or_else(|| {
                                RpcError::invalid_params(t!(
                                    "jsonrpc.emptyList",
                                    property = kind.list_property(),
                                    operation = operation
                                ))
                            })?;
                        kind.validate_entries(entries, operation)?;
                    }
                    properties.to_string()
                }
                None if operation == "export" => String::new(),
                _ => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
            };

            let session = &mut self.session;
            let output = match (kind, operation) {
                (ResourceKind::OptionalFeature, "get") => {
                    optional_feature::handle_get(session, &input)
                }
                (ResourceKind::OptionalFeature, "set") => {
                    optional_feature::handle_set(session, &input)
                }
                (ResourceKind::OptionalFeature, _) => {
                    optional_feature::handle_export(session, &input)
                }
                (ResourceKind::FeatureOnDemand, "get") => {
                    feature_on_demand::handle_get(session, &input)
                }
                (ResourceKind::FeatureOnDemand, "set") => {
                    feature_on_demand::handle_set(session, &input)
                }
                (ResourceKind::FeatureOnDemand, _) => {
                    feature_on_demand::handle_export(session, &input)
                }
                (ResourceKind::WindowsFeature, "get") => {
                    windows_feature::handle_get(session, &input)
                }
                (ResourceKind::WindowsFeature, "set") => {
                    windows_feature::handle_set(session, &input, what_if)
                }
                (ResourceKind::WindowsFeature, _) => {
                    windows_feature::handle_export(session, &input)
                }
            }
            .map_err(|err| RpcError::new(-32000, err))?;

            let result: Value =
                serde_json::from_str(&output).map_err(|err| RpcError::new(-32603, err))?;
            // Export returns the list resource as a single exported instance.
            Ok(if operation == "export" {
                Value::Array(vec![result])
            } else {
                result
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        fn invoke(params: Value) -> Option<i32> {
            Invoker::default().invoke(params).err().map(|err| err.code)
        }

        #[test]
        fn rejects_invalid_invocations_before_opening_dism() {
            let valid = json!({"operation": "get", "executionType": "actual",
                "resourceType": "Microsoft.Windows/OptionalFeatureList",
                "properties": {"features": [{"featureName": "TelnetClient"}]}});
            for (field, value) in [
                ("operation", json!("test")),
                ("operation", json!("delete")),
                ("executionType", json!("whatIf")),
                ("executionType", json!("invalid")),
                ("resourceType", json!("Microsoft.Windows/Registry")),
                ("properties", Value::Null),
                ("properties", json!([])),
                ("properties", json!({})),
                ("properties", json!({"features": []})),
                ("properties", json!({"features": {}})),
                ("properties", json!({"features": [{}]})),
            ] {
                let mut params = valid.clone();
                params[field] = value;
                assert_eq!(invoke(params), Some(-32602), "{field}");
            }
        }

        #[test]
        fn rejects_invalid_properties_for_each_resource_type() {
            for (resource_type, properties) in [
                (
                    "Microsoft.Windows/FeatureOnDemandList",
                    json!({"capabilities": []}),
                ),
                (
                    "Microsoft.Windows/FeatureOnDemandList",
                    json!({"features": [{"identity": "x"}]}),
                ),
                (
                    "Microsoft.Windows/WindowsFeatureList",
                    json!({"features": [{"unknown": true}]}),
                ),
                (
                    "Microsoft.Windows/WindowsFeatureList",
                    json!({"features": [
                    {"featureName": "A", "state": "Installed"}, {"featureName": "B"}]}),
                ),
                (
                    "Microsoft.Windows/OptionalFeatureList",
                    json!({"features": [
                    {"featureName": "A", "state": "Installed"}, {"featureName": "B", "state": "Staged"}]}),
                ),
                (
                    "Microsoft.Windows/FeatureOnDemandList",
                    json!({"capabilities": [
                    {"identity": "A", "state": "Removed"}]}),
                ),
                (
                    "Microsoft.Windows/FeatureOnDemandList",
                    json!({"capabilities": [{"state": "Installed"}]}),
                ),
            ] {
                let params = json!({"operation": "set", "executionType": "actual",
                    "resourceType": resource_type, "properties": properties});
                assert_eq!(invoke(params), Some(-32602), "{resource_type}");
            }
        }

        #[test]
        fn what_if_is_limited_to_windows_feature_set() {
            for (operation, resource_type) in [
                ("get", "Microsoft.Windows/WindowsFeatureList"),
                ("export", "Microsoft.Windows/WindowsFeatureList"),
                ("set", "Microsoft.Windows/FeatureOnDemandList"),
            ] {
                let params = json!({"operation": operation, "executionType": "whatIf",
                    "resourceType": resource_type});
                assert_eq!(invoke(params), Some(-32602), "{operation} {resource_type}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(requests: &[Value]) -> Vec<Value> {
        let input = requests
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output, echo).unwrap();
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn echo(params: Value) -> Result<Value, RpcError> {
        Ok(params)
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
    fn lifecycle_and_repeated_invocations() {
        let responses = run(&[
            initialize(),
            request(2, json!({"a": 1})),
            request(3, json!({"b": 2})),
            shutdown(),
            exit(),
        ]);
        assert_eq!(responses.len(), 4);
        assert_eq!(responses[0]["result"]["protocolVersion"], 1);
        assert_eq!(responses[1]["id"], 2);
        assert_eq!(responses[1]["result"], json!({"a": 1}));
        assert_eq!(responses[2]["id"], 3);
        assert_eq!(responses[2]["result"], json!({"b": 2}));
        assert_eq!(responses[3]["result"], Value::Null);
    }

    #[test]
    fn invoke_errors_are_returned_and_server_continues() {
        let input = [
            initialize(),
            request(2, json!({})),
            request(3, json!({})),
            shutdown(),
            exit(),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let mut calls = 0;
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output, |_| {
            calls += 1;
            if calls == 1 {
                Err(RpcError::new(-32000, "failed"))
            } else {
                Ok(json!(calls))
            }
        })
        .unwrap();
        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses[1]["error"]["code"], -32000);
        assert_eq!(responses[1]["error"]["message"], "failed");
        assert!(responses[1].get("result").is_none());
        assert_eq!(responses[2]["result"], 2);
    }

    #[test]
    fn enforces_lifecycle_order() {
        let responses = run(&[
            request(0, json!({})),
            initialize(),
            initialize(),
            shutdown(),
            request(2, json!({})),
            exit(),
        ]);
        for index in [0, 2, 4] {
            assert_eq!(responses[index]["error"]["code"], -32600);
        }
    }

    #[test]
    fn rejects_unsupported_version_without_initializing() {
        let responses = run(&[
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersions": [2]}}),
            initialize(),
            shutdown(),
            exit(),
        ]);
        assert_eq!(responses[0]["error"]["code"], -32602);
        assert_eq!(responses[1]["result"]["protocolVersion"], 1);
    }

    #[test]
    fn handles_malformed_messages_and_unknown_methods() {
        let mut input = String::from("not json\n");
        for request in [
            json!([]),
            json!({"jsonrpc": "1.0", "id": 2, "method": "initialize"}),
            initialize(),
            json!({"jsonrpc": "2.0", "id": "unknown", "method": "unknown"}),
            json!({"jsonrpc": "2.0", "method": "unknown"}),
            shutdown(),
            exit(),
        ] {
            input.push_str(&format!("{request}\n"));
        }
        let mut output = Vec::new();
        serve(io::Cursor::new(input), &mut output, echo).unwrap();
        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses.len(), 6);
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[0]["id"], Value::Null);
        assert_eq!(responses[1]["error"]["code"], -32600);
        assert_eq!(responses[2]["error"]["code"], -32600);
        assert_eq!(responses[4]["error"]["code"], -32601);
        assert_eq!(responses[4]["id"], "unknown");
    }

    #[test]
    fn requires_shutdown_and_exit() {
        assert!(
            serve(
                io::Cursor::new(format!("{}\n", exit())),
                &mut Vec::new(),
                echo
            )
            .is_err()
        );
        assert!(
            serve(
                io::Cursor::new(format!("{}\n", initialize())),
                &mut Vec::new(),
                echo
            )
            .is_err()
        );
    }
}
