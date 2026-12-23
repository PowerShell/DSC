// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, BufRead, Write};

use rust_i18n::t;
use schemars::schema_for;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{echo::Echo, echo_state};

#[derive(PartialEq)]
enum State {
    Uninitialized,
    Running,
    Shutdown,
}

type RpcError = (i32, String);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvokeParams {
    operation: String,
    resource_type: String,
    properties: Option<Echo>,
}

fn dispatch(method: &str, params: Value, state: &mut State) -> Result<Value, RpcError> {
    match method {
        "initialize" if *state == State::Uninitialized => {
            let versions = params.get("protocolVersions").and_then(Value::as_array)
                .ok_or_else(|| (-32602, t!("jsonrpc.invalidParams").to_string()))?;
            if !versions.contains(&json!(1)) {
                return Err((-32602, t!("jsonrpc.unsupportedVersion").to_string()));
            }
            *state = State::Running;
            Ok(json!({"protocolVersion": 1}))
        },
        "dsc_invoke" if *state == State::Running => {
            let params: InvokeParams = serde_json::from_value(params)
                .map_err(|_| (-32602, t!("jsonrpc.invalidParams").to_string()))?;
            if !params.resource_type.eq_ignore_ascii_case("Microsoft.DSC.Debug/Echo") {
                return Err((-32602, t!("jsonrpc.unsupportedResource").to_string()));
            }
            if params.operation == "schema" {
                return Ok(json!(schema_for!(Echo)));
            }
            if !matches!(params.operation.as_str(), "get" | "set" | "test" | "export") {
                return Err((-32602, t!("jsonrpc.unsupportedOperation", operation = params.operation).to_string()));
            }
            let echo = params.properties
                .ok_or_else(|| (-32602, t!("jsonrpc.invalidParams").to_string()))?;
            let state = echo_state(echo);
            Ok(if params.operation == "export" { json!([state]) } else { json!(state) })
        },
        "shutdown" if *state == State::Running => {
            *state = State::Shutdown;
            Ok(Value::Null)
        },
        "initialize" | "dsc_invoke" | "shutdown" => {
            Err((-32600, t!("jsonrpc.invalidLifecycle").to_string()))
        },
        _ => Err((-32601, t!("jsonrpc.methodNotFound", method = method).to_string())),
    }
}

pub fn serve(input: impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut state = State::Uninitialized;
    for line in input.lines() {
        let response = match serde_json::from_str::<Value>(&line?) {
            Err(_) => (Value::Null, Err((-32700, t!("jsonrpc.invalidRequest").to_string()))),
            Ok(mut request) => match request.get("method").and_then(Value::as_str) {
                Some(method) if request["jsonrpc"] == "2.0" => {
                    if let Some(id) = request.get("id").filter(|id| id.is_string() || id.is_i64() || id.is_u64()) {
                        let method = method.to_owned();
                        (id.clone(), dispatch(&method, request["params"].take(), &mut state))
                    } else if request.get("id").is_none() {
                        if method == "exit" {
                            return if state == State::Shutdown { Ok(()) } else {
                                Err(io::Error::other(t!("jsonrpc.invalidLifecycle").to_string()))
                            };
                        }

                        continue;
                    } else {
                        (Value::Null, Err((-32600, t!("jsonrpc.invalidRequest").to_string())))
                    }
                },
                _ => (Value::Null, Err((-32600, t!("jsonrpc.invalidRequest").to_string()))),
            },
        };
        let (id, result) = response;
        let message = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        };
        serde_json::to_writer(&mut *output, &message)?;
        writeln!(output)?;
        output.flush()?;
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, t!("jsonrpc.unexpectedEnd").to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve_requests(input: &str) -> (std::io::Result<()>, Vec<Value>) {
        let mut output = Vec::new();
        let result = serve(input.as_bytes(), &mut output);
        let messages = std::str::from_utf8(&output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (result, messages)
    }

    #[test]
    fn serves_multiple_requests_with_matching_ids_and_redacts_export_state() {
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersions":[1]}}),
            json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{
                "operation":"export","resourceType":"Microsoft.DSC.Debug/Echo",
                "properties":{"output":{"secureString":"test-secret"}}
            }}),
            json!({"jsonrpc":"2.0","id":3,"method":"dsc_invoke","params":{
                "operation":"get","resourceType":"Microsoft.DSC.Debug/Echo",
                "properties":{"output":"next"}
            }}),
            json!({"jsonrpc":"2.0","id":4,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ].map(|request| request.to_string()).join("\n");
        let (result, messages) = serve_requests(&input);
        result.unwrap();
        assert_eq!(messages, [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
            json!({"jsonrpc":"2.0","id":2,"result":[{"output":"<secureValue>"}]}),
            json!({"jsonrpc":"2.0","id":3,"result":{"output":"next"}}),
            json!({"jsonrpc":"2.0","id":4,"result":null}),
        ]);
    }

    #[test]
    fn returns_errors_for_invalid_requests_and_lifecycle_transitions() {
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersions":[2]}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersions":[1]}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"initialize","params":{"protocolVersions":[1]}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"dsc_invoke","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"dsc_invoke","params":{"operation":"get","resourceType":"Test/Unsupported","properties":{"output":"x"}}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"dsc_invoke","params":{"operation":"invalid","resourceType":"Microsoft.DSC.Debug/Echo","properties":{"output":"x"}}}"#,
            r#"{"jsonrpc":"2.0","id":8,"method":"unknown"}"#,
            "not-json",
            r#"{"jsonrpc":"2.0","id":true,"method":"unknown"}"#,
            r#"{"jsonrpc":"2.0","id":11,"method":"shutdown"}"#,
            r#"{"jsonrpc":"2.0","id":12,"method":"dsc_invoke","params":{"operation":"get","resourceType":"Microsoft.DSC.Debug/Echo","properties":{"output":"x"}}}"#,
            r#"{"jsonrpc":"2.0","method":"exit"}"#,
        ].join("\n");
        let (result, messages) = serve_requests(&input);

        result.unwrap();
        assert_eq!(messages.len(), 12);
        assert_eq!(messages[0]["error"]["code"], -32602);
        assert_eq!(messages[1]["error"]["code"], -32602);
        assert_eq!(messages[2]["result"]["protocolVersion"], 1);
        assert_eq!(messages[3]["error"]["code"], -32600);
        assert_eq!(messages[4]["error"]["code"], -32602);
        assert_eq!(messages[5]["error"]["code"], -32602);
        assert_eq!(messages[6]["error"]["code"], -32602);
        assert_eq!(messages[7]["error"]["code"], -32601);
        assert_eq!(messages[8]["id"], Value::Null);
        assert_eq!(messages[8]["error"]["code"], -32700);
        assert_eq!(messages[9]["id"], Value::Null);
        assert_eq!(messages[9]["error"]["code"], -32600);
        assert_eq!(messages[10]["result"], Value::Null);
        assert_eq!(messages[11]["error"]["code"], -32600);
    }

    #[test]
    fn serves_echo_schema_requests() {
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersions":[1]}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"schema","resourceType":"Microsoft.DSC.Debug/Echo"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"shutdown"}"#,
            r#"{"jsonrpc":"2.0","method":"exit"}"#,
        ].join("\n");
        let (result, messages) = serve_requests(&input);

        result.unwrap();
        assert!(messages[1]["result"]["properties"]["output"].is_object());
        assert!(messages[1]["result"]["required"].as_array().unwrap().contains(&json!("output")));
    }
}
