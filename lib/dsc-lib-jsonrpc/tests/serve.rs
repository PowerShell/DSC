// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::io::{self, Cursor, Write};

use dsc_lib_jsonrpc::{
    ExecutionType, InvokeParams, MAX_REQUEST_BYTES, Notifications, Operation, RpcError, SchemaKind,
    TraceLevel, serve,
};
use serde_json::{Value, json};

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn initialize() -> Value {
    request(
        1,
        "initialize",
        json!({"protocolVersions": [2, 1], "hostServices": ["secret.get"]}),
    )
}

fn get(id: u64) -> Value {
    request(
        id,
        "dsc_invoke",
        json!({
            "operation": "get", "executionType": "actual", "resourceType": "Test/Resource",
            "properties": {"value": "input"}
        }),
    )
}

fn finish() -> [Value; 2] {
    [
        json!({"jsonrpc": "2.0", "id": 100, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ]
}

fn frames(requests: impl IntoIterator<Item = Value>) -> String {
    requests
        .into_iter()
        .map(|request| format!("{request}\n"))
        .collect()
}

fn decode_responses(output: Vec<u8>) -> Vec<Value> {
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn run(
    input: impl AsRef<[u8]>,
    handler: impl FnMut(InvokeParams, &mut Notifications<'_>) -> Result<Value, RpcError>,
) -> Vec<Value> {
    let mut output = Vec::new();
    serve(Cursor::new(input), &mut output, handler).unwrap();
    decode_responses(output)
}

#[test]
fn dispatches_sequential_invocations_and_correlates_trace_and_errors() {
    let input = frames(
        [initialize(), get(2), get(3), get(u64::MAX)]
            .into_iter()
            .chain(finish()),
    );
    let mut count = 0;
    let responses = run(input, |params, notifications| {
        assert_eq!(params.operation, Operation::Get);
        assert_eq!(params.execution_type, ExecutionType::Actual);
        assert_eq!(params.resource_type, "Test/Resource");
        assert_eq!(params.properties.unwrap()["value"], "input");
        count += 1;
        if count == 2 {
            return Err(RpcError::resource("operation failed"));
        }
        notifications.trace(TraceLevel::Info, "getting state");
        Ok(json!({"count": count}))
    });

    assert_eq!(
        responses,
        [
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}),
            json!({"jsonrpc": "2.0", "method": "dsc_trace",
            "params": {"requestId": 2, "level": "info", "message": "getting state"}}),
            json!({"jsonrpc": "2.0", "id": 2, "result": {"count": 1}}),
            json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32000, "message": "operation failed"}}),
            json!({"jsonrpc": "2.0", "method": "dsc_trace",
            "params": {"requestId": u64::MAX, "level": "info", "message": "getting state"}}),
            json!({"jsonrpc": "2.0", "id": u64::MAX, "result": {"count": 3}}),
            json!({"jsonrpc": "2.0", "id": 100, "result": null}),
        ]
    );
}

#[test]
fn passes_preview_and_adapter_schema_context_without_requiring_properties() {
    let preview = request(
        2,
        "dsc_invoke",
        json!({
            "operation": "set", "executionType": "whatIf", "resourceType": "Test/Resource",
            "properties": {}
        }),
    );
    let schema = request(
        3,
        "dsc_invoke",
        json!({
            "operation": "schema", "executionType": "actual", "resourceType": "Test/Adapted",
            "context": {"schemaKind": "exportInput", "targetResource": {"type": "Test/Adapted", "path": "target.json"}}
        }),
    );
    let responses = run(
        frames([initialize(), preview, schema].into_iter().chain(finish())),
        |params, _| match params.operation {
            Operation::Set => {
                assert_eq!(params.execution_type, ExecutionType::WhatIf);
                assert!(params.properties.unwrap().is_empty());
                Ok(json!({"actualState": {"value": "preview"}, "diff": ["value"]}))
            }
            Operation::Schema => {
                assert!(params.properties.is_none());
                assert_eq!(params.context.schema_kind, Some(SchemaKind::ExportInput));
                assert_eq!(
                    params.context.target_resource.unwrap()["path"],
                    "target.json"
                );
                Ok(json!({"type": "object"}))
            }
            operation => panic!("unexpected operation: {operation:?}"),
        },
    );
    assert_eq!(
        responses[1]["result"],
        json!({"actualState": {"value": "preview"}, "diff": ["value"]})
    );
    assert_eq!(responses[2]["result"], json!({"type": "object"}));
}

#[test]
fn enforces_lifecycle_and_does_not_dispatch_invalid_invocations() {
    let [shutdown, exit] = finish();
    let mut invalid_properties = get(4);
    invalid_properties["params"]["properties"] = Value::Null;
    let mut unknown_operation = get(5);
    unknown_operation["params"]["operation"] = json!("unknown");
    let input = frames([
        get(0),
        request(1, "initialize", json!({"protocolVersions": [2]})),
        initialize(),
        initialize(),
        invalid_properties,
        unknown_operation,
        shutdown,
        get(6),
        exit,
    ]);
    let responses = run(input, |_, _| panic!("the handler should not be called"));
    let codes: Vec<_> = responses
        .iter()
        .map(|response| response["error"]["code"].as_i64())
        .collect();
    assert_eq!(
        codes,
        [
            Some(-32600),
            Some(-32602),
            None,
            Some(-32600),
            Some(-32602),
            Some(-32602),
            None,
            Some(-32600)
        ]
    );
}

#[test]
fn rejects_malformed_messages_and_noninteger_ids_and_recovers() {
    let mut input = b"not-json\n\xff\n".to_vec();
    input.extend(
        frames(
            [
                json!([initialize()]),
                json!({"jsonrpc": "1.0", "id": 1, "method": "initialize"}),
                json!({"jsonrpc": "2.0", "id": "1", "method": "initialize"}),
                json!({"jsonrpc": "2.0", "id": null, "method": "initialize"}),
                json!({"jsonrpc": "2.0", "id": 1.5, "method": "initialize"}),
                initialize(),
                json!({"jsonrpc": "2.0", "id": -1, "method": "unknown"}),
                json!({"jsonrpc": "2.0", "method": "unknown"}),
            ]
            .into_iter()
            .chain(finish()),
        )
        .bytes(),
    );
    let responses = run(input, |_, _| panic!("the handler should not be called"));
    assert_eq!(responses.len(), 10);
    for (index, response) in responses[..7].iter().enumerate() {
        assert_eq!(
            response["error"]["code"],
            if index < 2 { -32700 } else { -32600 }
        );
        assert_eq!(response["id"], Value::Null);
        assert!(response.get("result").is_none());
    }
    assert_eq!(responses[7]["result"]["protocolVersion"], 1);
    assert_eq!(responses[8]["id"], -1);
    assert_eq!(responses[8]["error"]["code"], -32601);
    assert_eq!(responses[9]["id"], 100);
}

#[test]
fn bounds_frames_and_accepts_crlf_at_the_payload_limit() {
    let mut input = initialize().to_string().into_bytes();
    input.resize(MAX_REQUEST_BYTES, b' ');
    input.extend(b"\r\n");
    input.extend(frames(finish()).bytes());
    let responses = run(&input, |_, _| panic!("the handler should not be called"));
    assert_eq!(responses[0]["result"]["protocolVersion"], 1);
    assert_eq!(responses[1]["result"], Value::Null);

    input[MAX_REQUEST_BYTES] = b' ';
    let mut output = Vec::new();
    let mut cursor = Cursor::new(input);
    let error = serve(&mut cursor, &mut output, |_, _| {
        panic!("the handler should not be called")
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(cursor.position(), (MAX_REQUEST_BYTES + 2) as u64);
    assert!(output.is_empty());
}

#[test]
fn requires_shutdown_before_exit_and_rejects_premature_eof() {
    let [shutdown, exit] = finish();
    for (input, expected) in [
        (frames([initialize(), exit]), io::ErrorKind::Other),
        (
            frames([initialize(), shutdown]),
            io::ErrorKind::UnexpectedEof,
        ),
    ] {
        let error = serve(Cursor::new(input), &mut Vec::new(), |_, _| {
            panic!("the handler should not be called")
        })
        .unwrap_err();
        assert_eq!(error.kind(), expected);
    }
}

#[test]
fn returns_trace_transport_failures_without_writing_a_response() {
    struct FailOnSecondFlush {
        flushes: u8,
        output: Vec<u8>,
    }
    impl Write for FailOnSecondFlush {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.output.write(data)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            if self.flushes == 2 {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            Ok(())
        }
    }

    let input = frames([initialize(), get(2)].into_iter().chain(finish()));
    let mut writer = FailOnSecondFlush {
        flushes: 0,
        output: Vec::new(),
    };
    let error = serve(Cursor::new(input), &mut writer, |_, notifications| {
        notifications.trace(TraceLevel::Info, "getting state");
        Ok(Value::Null)
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    let responses = decode_responses(writer.output);
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[1]["method"], "dsc_trace");
}
