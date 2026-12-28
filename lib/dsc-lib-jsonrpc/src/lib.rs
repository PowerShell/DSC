// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The resource-side server for version 1 of the DSC JSON-RPC protocol.

use std::io::{self, BufRead, Read, Write};

use rust_i18n::t;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

rust_i18n::i18n!("locales", fallback = "en-us");

/// Maximum request size, in bytes, excluding the line ending.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;
const PROTOCOL_VERSION: u64 = 1;

/// A DSC operation sent through `dsc_invoke`. The resource decides which operations it supports.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Get,
    Set,
    Test,
    Export,
    Delete,
    WhatIf,
    Schema,
    Resolve,
    Validate,
}

impl Operation {
    /// Returns the operation's name on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Set => "set",
            Self::Test => "test",
            Self::Export => "export",
            Self::Delete => "delete",
            Self::WhatIf => "whatIf",
            Self::Schema => "schema",
            Self::Resolve => "resolve",
            Self::Validate => "validate",
        }
    }
}

/// Whether the resource should execute an operation or preview its effects.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionType {
    Actual,
    WhatIf,
}

/// Identifies the schema requested by DSC.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SchemaKind {
    Resource,
    ExportInput,
}

/// Additional information supplied by DSC for adapter and schema operations.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvokeContext {
    /// The adapted resource's descriptor, if this invocation targets an adapted resource.
    pub target_resource: Option<Map<String, Value>>,
    pub schema_kind: Option<SchemaKind>,
}

/// Parameters of a validated `dsc_invoke` request.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvokeParams {
    pub operation: Operation,
    pub execution_type: ExecutionType,
    pub resource_type: String,
    /// Properties may be omitted, but an explicitly supplied value must be an object.
    #[serde(default, deserialize_with = "deserialize_properties")]
    pub properties: Option<Map<String, Value>>,
    #[serde(default)]
    pub context: InvokeContext,
}

fn deserialize_properties<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Map<String, Value>>, D::Error> {
    Map::deserialize(deserializer).map(Some)
}

/// An error response returned to DSC without terminating the server.
#[derive(Debug, Serialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

impl RpcError {
    /// Creates an error with a custom JSON-RPC or resource-specific code.
    pub fn new(code: i32, message: impl ToString) -> Self {
        Self {
            code,
            message: message.to_string(),
        }
    }

    pub fn invalid_params(message: impl ToString) -> Self {
        Self::new(-32602, message)
    }

    pub fn internal(message: impl ToString) -> Self {
        Self::new(-32603, message)
    }

    pub fn resource(message: impl ToString) -> Self {
        Self::new(-32000, message)
    }
}

/// Levels accepted by DSC's `dsc_trace` notification.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TraceLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// Sends notifications correlated with the current invocation.
pub struct Notifications<'a> {
    id: &'a Value,
    output: &'a mut dyn Write,
    error: Option<io::Error>,
}

impl Notifications<'_> {
    /// Writes and flushes a `dsc_trace` notification before the invocation response.
    /// Transport failures are returned by [`serve`].
    pub fn trace(&mut self, level: TraceLevel, message: &str) {
        if self.error.is_none() {
            self.error = write_message(
                self.output,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "dsc_trace",
                    "params": {"requestId": self.id, "level": level, "message": message},
                }),
            )
            .err();
        }
    }
}

#[derive(Default, Eq, PartialEq)]
enum State {
    #[default]
    Uninitialized,
    Running,
    Shutdown,
}

fn write_message(output: &mut (impl Write + ?Sized), message: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, message)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn write_response(
    output: &mut impl Write,
    id: &Value,
    result: Result<Value, RpcError>,
) -> io::Result<()> {
    let response = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    };
    write_message(output, &response)
}

fn invalid_request() -> RpcError {
    RpcError::new(-32600, t!("server.invalidRequest"))
}

fn invalid_params() -> RpcError {
    RpcError::invalid_params(t!("server.invalidParams"))
}

fn initialize(params: &Value, state: &mut State) -> Result<Value, RpcError> {
    let versions = params["protocolVersions"]
        .as_array()
        .ok_or_else(invalid_params)?;
    if !versions.iter().all(Value::is_u64) {
        return Err(invalid_params());
    }
    if !versions.contains(&json!(PROTOCOL_VERSION)) {
        return Err(RpcError::invalid_params(t!("server.unsupportedVersion")));
    }
    *state = State::Running;
    Ok(json!({"protocolVersion": PROTOCOL_VERSION}))
}

/// Serves sequential requests, from initialization through shutdown and exit.
///
/// Pass the process's locked stdin and stdout to serve over stdio. Keep other output off stdout,
/// and use `Stdio::null()` for the stdin of any child process so it cannot consume requests.
/// The handler owns resource-specific dispatch, property validation, and the result shape.
/// It can capture mutable state for reuse across invocations. This server does not issue reverse
/// requests to the host.
///
/// # Errors
///
/// Returns an error on I/O failures, an oversized request, an early exit, or EOF before exit.
/// Parse errors and invalid request envelopes receive error responses with a null ID. Valid
/// notifications never get responses. An invocation's [`RpcError`] does not prevent subsequent requests.
pub fn serve(
    mut input: impl BufRead,
    output: &mut impl Write,
    mut invoke: impl FnMut(InvokeParams, &mut Notifications<'_>) -> Result<Value, RpcError>,
) -> io::Result<()> {
    let mut state = State::default();
    let mut frame = Vec::new();
    loop {
        frame.clear();
        // Allow both bytes of CRLF without ever buffering an unbounded line.
        if input
            .by_ref()
            .take((MAX_REQUEST_BYTES + 2) as u64)
            .read_until(b'\n', &mut frame)?
            == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                t!("server.unexpectedEnd").to_string(),
            ));
        }
        let payload = frame.strip_suffix(b"\n").map_or(frame.as_slice(), |line| {
            line.strip_suffix(b"\r").unwrap_or(line)
        });
        if payload.len() > MAX_REQUEST_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                t!("server.requestTooLarge", limit = MAX_REQUEST_BYTES).to_string(),
            ));
        }

        let mut request: Map<String, Value> = match serde_json::from_slice::<Value>(payload) {
            Ok(Value::Object(request)) => request,
            Ok(_) => {
                write_response(output, &Value::Null, Err(invalid_request()))?;
                continue;
            }
            Err(error) => {
                write_response(output, &Value::Null, Err(RpcError::new(-32700, error)))?;
                continue;
            }
        };
        let method = request.remove("method");
        let id = request.remove("id");
        let Some(method) = method.as_ref().and_then(Value::as_str).filter(|_| {
            request.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
                && id.as_ref().is_none_or(|id| id.is_i64() || id.is_u64())
                && !request.contains_key("result")
                && !request.contains_key("error")
        }) else {
            write_response(output, &Value::Null, Err(invalid_request()))?;
            continue;
        };
        let Some(id) = id else {
            if method == "exit" {
                return if state == State::Shutdown {
                    Ok(())
                } else {
                    Err(io::Error::other(t!("server.unexpectedExit").to_string()))
                };
            }
            continue;
        };

        let params = request.remove("params").unwrap_or(Value::Null);
        let result = match method {
            "initialize" if state == State::Uninitialized => initialize(&params, &mut state),
            "dsc_invoke" if state == State::Running => match serde_json::from_value(params) {
                Ok(params) => {
                    let mut notifications = Notifications {
                        id: &id,
                        output,
                        error: None,
                    };
                    let result = invoke(params, &mut notifications);
                    if let Some(error) = notifications.error {
                        return Err(error);
                    }
                    result
                }
                Err(_) => Err(invalid_params()),
            },
            "shutdown" if state == State::Running => {
                state = State::Shutdown;
                Ok(Value::Null)
            }
            "initialize" | "dsc_invoke" | "shutdown" | "exit" => {
                Err(RpcError::new(-32600, t!("server.invalidLifecycle")))
            }
            _ => Err(RpcError::new(
                -32601,
                t!("server.methodNotFound", method = method),
            )),
        };
        write_response(output, &id, result)?;
    }
}
