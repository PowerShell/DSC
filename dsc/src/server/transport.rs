// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use dsc_lib::parser::inspect::ExpressionParser;
use rmcp::{
    ErrorData as McpError,
    model::{ClientJsonRpcMessage, ErrorCode, ServerJsonRpcMessage},
    service::RoleServer,
    transport::Transport,
};
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, BufWriter},
    sync::Mutex,
};

use crate::server::parse_dsc_expression::{
    METHOD_EXPRESSION_PARSE,
    METHOD_EXPRESSION_PARSE_BATCH,
    handle_expression_parse,
    handle_expression_parse_batch,
};

/// Matches `rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH` (16 MiB).
const DEFAULT_MAX_LINE_LENGTH: usize = 16 * 1024 * 1024;
const UTF8_BOM: &[u8; 3] = b"\xEF\xBB\xBF";

enum LineRead {
    Line,
    Oversized,
    Eof,
    Io(std::io::Error),
}

enum Step {
    Line,
    More,
    EndDiscard,
    Oversized,
    OversizedNeedsDiscard,
}

/// Custom stdio JSON-RPC 2.0 transport that handles `expression/parse`, `expression/parseBatch`,
/// and JSON-RPC 2.0 array batches directly (both before and after MCP `initialize`), while
/// forwarding standard MCP traffic to `rmcp`.
pub struct StdioJsonRpcTransport<R, W>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    read: BufReader<R>,
    line_buf: Vec<u8>,
    max_line_length: usize,
    discarding: bool,
    write: Arc<Mutex<Option<BufWriter<W>>>>,
    parser: ExpressionParser,
    saw_custom_request: Arc<AtomicBool>,
}

impl<R, W> StdioJsonRpcTransport<R, W>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    /// Create a new transport wrapping the given async reader and writer.
    ///
    /// # Errors
    ///
    /// Returns a [`dsc_lib::dscerror::DscError`] if initializing the expression parser fails.
    pub fn new(
        read: R,
        write: W,
    ) -> Result<(Self, Arc<AtomicBool>), dsc_lib::dscerror::DscError> {
        let saw_custom_request = Arc::new(AtomicBool::new(false));
        let transport = Self {
            read: BufReader::new(read),
            line_buf: Vec::new(),
            max_line_length: DEFAULT_MAX_LINE_LENGTH,
            discarding: false,
            write: Arc::new(Mutex::new(Some(BufWriter::new(write)))),
            parser: ExpressionParser::new()?,
            saw_custom_request: saw_custom_request.clone(),
        };
        Ok((transport, saw_custom_request))
    }

    async fn read_line(&mut self) -> LineRead {
        loop {
            let (consumed, step) = {
                let available = match self.read.fill_buf().await {
                    Ok(available) => available,
                    Err(e) => return LineRead::Io(e),
                };
                if available.is_empty() {
                    return LineRead::Eof;
                }

                let newline = available.iter().position(|b| *b == b'\n');
                let take = newline.map_or(available.len(), |idx| idx + 1);

                if self.discarding {
                    (
                        take,
                        newline.map_or(Step::More, |_| Step::EndDiscard),
                    )
                } else if self.line_buf.len().saturating_add(take) > self.max_line_length {
                    self.line_buf.clear();
                    (
                        take,
                        if newline.is_some() {
                            Step::Oversized
                        } else {
                            Step::OversizedNeedsDiscard
                        },
                    )
                } else {
                    self.line_buf.extend_from_slice(&available[..take]);
                    (
                        take,
                        if newline.is_some() {
                            Step::Line
                        } else {
                            Step::More
                        },
                    )
                }
            };
            self.read.consume(consumed);

            match step {
                Step::Line => return LineRead::Line,
                Step::More => {},
                Step::EndDiscard => self.discarding = false,
                Step::Oversized => return LineRead::Oversized,
                Step::OversizedNeedsDiscard => {
                    self.discarding = true;
                    return LineRead::Oversized;
                },
            }
        }
    }

    async fn write_json_line(
        write: &Arc<Mutex<Option<BufWriter<W>>>>,
        value: &impl serde::Serialize,
    ) -> Result<(), std::io::Error> {
        let mut encoded = serde_json::to_vec(value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        encoded.push(b'\n');

        let mut guard = write.lock().await;
        let Some(writer) = guard.as_mut() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotConnected,
                "Transport is closed",
            ));
        };
        writer.write_all(&encoded).await?;
        writer.flush().await
    }

    fn process_custom_request_object(&mut self, obj: &Map<String, Value>) -> Option<Value> {
        let id = match obj.get("id") {
            None => None,
            Some(v @ (Value::Null | Value::Number(_) | Value::String(_))) => Some(v.clone()),
            Some(_) => {
                return Some(jsonrpc_error_response(
                    Value::Null,
                    ErrorCode::INVALID_REQUEST.0,
                    "Invalid Request",
                    None,
                ));
            },
        };

        let is_v2 = obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
        let method = obj.get("method").and_then(Value::as_str);
        if !is_v2 || method.is_none() {
            return id.or(Some(Value::Null)).map(|resp_id| {
                jsonrpc_error_response(resp_id, ErrorCode::INVALID_REQUEST.0, "Invalid Request", None)
            });
        }

        let method = method.unwrap_or_default();
        let params = obj.get("params").cloned();
        let result = match method {
            METHOD_EXPRESSION_PARSE => handle_expression_parse(&mut self.parser, params),
            METHOD_EXPRESSION_PARSE_BATCH => {
                handle_expression_parse_batch(&mut self.parser, params)
            },
            _ => Err(McpError::new(ErrorCode::METHOD_NOT_FOUND, method.to_string(), None)),
        };

        id.map(|resp_id| match result {
            Ok(val) => json!({
                "jsonrpc": "2.0",
                "id": resp_id,
                "result": val,
            }),
            Err(err) => jsonrpc_error_response(resp_id, err.code.0, &err.message, err.data),
        })
    }

    fn process_batch(&mut self, items: &[Value]) -> Value {
        if items.is_empty() {
            return jsonrpc_error_response(
                Value::Null,
                ErrorCode::INVALID_REQUEST.0,
                "Invalid Request",
                None,
            );
        }

        let mut responses = Vec::with_capacity(items.len());
        for item in items {
            match item {
                Value::Object(obj) => {
                    if let Some(response) = self.process_custom_request_object(obj) {
                        responses.push(response);
                    }
                },
                _ => {
                    responses.push(jsonrpc_error_response(
                        Value::Null,
                        ErrorCode::INVALID_REQUEST.0,
                        "Invalid Request",
                        None,
                    ));
                },
            }
        }

        Value::Array(responses)
    }
}

impl<R, W> Transport<RoleServer> for StdioJsonRpcTransport<R, W>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    type Error = std::io::Error;

    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        let write = self.write.clone();
        async move {
            let mut encoded = serde_json::to_vec(&item)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            encoded.push(b'\n');

            let mut guard = write.lock().await;
            let Some(writer) = guard.as_mut() else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotConnected,
                    "Transport is closed",
                ));
            };
            writer.write_all(&encoded).await?;
            writer.flush().await
        }
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        loop {
            match self.read_line().await {
                LineRead::Line => {},
                LineRead::Oversized => {
                    tracing::error!(
                        max_line_length = self.max_line_length,
                        "Incoming message exceeded the maximum line length, discarding it"
                    );
                    continue;
                },
                LineRead::Eof => return None,
                LineRead::Io(e) => {
                    tracing::error!("Error reading from stream: {}", e);
                    return None;
                },
            }

            let raw_line = std::mem::take(&mut self.line_buf);
            let trimmed = raw_line
                .strip_suffix(b"\n")
                .unwrap_or(&raw_line);
            let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
            let trimmed = trimmed.strip_prefix(UTF8_BOM.as_slice()).unwrap_or(trimmed);
            if trimmed.is_empty() {
                self.line_buf = raw_line;
                self.line_buf.clear();
                continue;
            }

            let json_value = match serde_json::from_slice::<Value>(trimmed) {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!("Ignoring unparsable incoming message: {e}");
                    self.line_buf = raw_line;
                    self.line_buf.clear();
                    continue;
                },
            };

            let handled_response = match &json_value {
                Value::Array(items) => {
                    self.saw_custom_request.store(true, Ordering::Release);
                    let batch_resp = self.process_batch(items);
                    match batch_resp {
                        Value::Array(ref arr) if arr.is_empty() => None,
                        other => Some(other),
                    }
                },
                Value::Object(obj)
                    if matches!(
                        obj.get("method").and_then(Value::as_str),
                        Some(METHOD_EXPRESSION_PARSE | METHOD_EXPRESSION_PARSE_BATCH)
                    ) =>
                {
                    self.saw_custom_request.store(true, Ordering::Release);
                    self.process_custom_request_object(obj)
                },
                _ => {
                    let parsed = serde_json::from_slice::<ClientJsonRpcMessage>(trimmed);
                    self.line_buf = raw_line;
                    self.line_buf.clear();
                    match parsed {
                        Ok(msg) => return Some(msg),
                        Err(e) => {
                            if should_ignore_notification(&json_value) {
                                continue;
                            }
                            tracing::debug!("Protocol error on incoming message: {e}");
                            let id = json_value
                                .get("id")
                                .filter(|v| matches!(v, Value::Null | Value::Number(_) | Value::String(_)))
                                .cloned()
                                .unwrap_or(Value::Null);
                            let err = jsonrpc_error_response(
                                id,
                                ErrorCode::INVALID_REQUEST.0,
                                "Invalid request",
                                None,
                            );
                            if Self::write_json_line(&self.write, &err).await.is_err() {
                                return None;
                            }
                            continue;
                        },
                    }
                },
            };

            self.line_buf = raw_line;
            self.line_buf.clear();

            if let Some(response) = handled_response
                && Self::write_json_line(&self.write, &response).await.is_err()
            {
                return None;
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        let mut guard = self.write.lock().await;
        if let Some(mut writer) = guard.take() {
            writer.flush().await?;
        }
        Ok(())
    }
}

fn jsonrpc_error_response(id: Value, code: i32, message: &str, data: Option<Value>) -> Value {
    let mut err_obj = Map::new();
    err_obj.insert("code".to_string(), json!(code));
    err_obj.insert("message".to_string(), json!(message));
    if let Some(data) = data {
        err_obj.insert("data".to_string(), data);
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": Value::Object(err_obj),
    })
}

fn should_ignore_notification(json_value: &Value) -> bool {
    let is_notification = json_value.get("id").is_none();
    if !is_notification {
        return false;
    }
    let Some(method) = json_value.get("method").and_then(Value::as_str) else {
        return false;
    };
    let is_standard = matches!(
        method,
        "initialize"
            | "ping"
            | "server/discover"
            | "prompts/get"
            | "prompts/list"
            | "resources/list"
            | "resources/read"
            | "resources/subscribe"
            | "resources/unsubscribe"
            | "resources/templates/list"
            | "subscriptions/listen"
            | "tools/call"
            | "tools/list"
            | "completion/complete"
            | "elicitation/create"
            | "logging/setLevel"
            | "roots/list"
            | "sampling/createMessage"
            | "notifications/cancelled"
            | "notifications/initialized"
            | "notifications/message"
            | "notifications/progress"
            | "notifications/prompts/list_changed"
            | "notifications/resources/list_changed"
            | "notifications/resources/updated"
            | "notifications/roots/list_changed"
            | "notifications/subscriptions/acknowledged"
            | "notifications/tools/list_changed"
    );
    !is_standard || method.starts_with("notifications/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::mcp_server::McpServer;
    use rmcp::ServiceExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn direct_expression_parse_without_initialize_and_clean_eof() {
        let (client_write, server_read) = tokio::io::duplex(64 * 1024);
        let (server_write, client_read) = tokio::io::duplex(64 * 1024);

        let (transport, saw_custom) = StdioJsonRpcTransport::new(server_read, server_write).unwrap();
        let server_task = tokio::spawn(async move {
            let server = McpServer::new();
            match server.serve(transport).await {
                Ok(svc) => {
                    let _ = svc.waiting().await;
                    Ok(())
                },
                Err(rmcp::service::ServerInitializeError::ConnectionClosed(_))
                    if saw_custom.load(Ordering::Acquire) =>
                {
                    Ok(())
                },
                Err(e) => Err(e),
            }
        });

        let mut writer = client_write;
        let mut reader = BufReader::new(client_read).lines();

        let req = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "expression/parse",
            "params": {
                "expression": "[add(1, 2)]"
            }
        }))
        .unwrap();
        writer.write_all(req.as_bytes()).await.unwrap();
        writer.write_all(b"\n").await.unwrap();
        writer.flush().await.unwrap();

        let line = reader.next_line().await.unwrap().unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["id"], json!(1));
        assert_eq!(resp["result"]["isExpression"], json!(true));
        assert_eq!(resp["result"]["valid"], json!(true));

        drop(writer);
        let exit = server_task.await.unwrap();
        assert!(exit.is_ok());
    }

    #[tokio::test]
    async fn jsonrpc_array_batch_and_parse_batch_work() {
        let (client_write, server_read) = tokio::io::duplex(64 * 1024);
        let (server_write, client_read) = tokio::io::duplex(64 * 1024);

        let (transport, saw_custom) = StdioJsonRpcTransport::new(server_read, server_write).unwrap();
        let server_task = tokio::spawn(async move {
            let server = McpServer::new();
            match server.serve(transport).await {
                Ok(svc) => {
                    let _ = svc.waiting().await;
                    Ok(())
                },
                Err(rmcp::service::ServerInitializeError::ConnectionClosed(_))
                    if saw_custom.load(Ordering::Acquire) =>
                {
                    Ok(())
                },
                Err(e) => Err(e),
            }
        });

        let mut writer = client_write;
        let mut reader = BufReader::new(client_read).lines();

        let batch = serde_json::to_string(&json!([
            {
                "jsonrpc": "2.0",
                "id": 10,
                "method": "expression/parse",
                "params": { "expression": "[concat('a', 'b')]" }
            },
            {
                "jsonrpc": "2.0",
                "method": "expression/parse",
                "params": { "expression": "notification" }
            },
            {
                "jsonrpc": "2.0",
                "id": 11,
                "method": "expression/parseBatch",
                "params": { "expressions": ["plain", "[invalid("] }
            },
            {
                "jsonrpc": "2.0",
                "id": 12,
                "method": "unknown/method",
                "params": {}
            }
        ]))
        .unwrap();
        writer.write_all(batch.as_bytes()).await.unwrap();
        writer.write_all(b"\n").await.unwrap();
        writer.flush().await.unwrap();

        let line = reader.next_line().await.unwrap().unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        let arr = resp.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["id"], json!(10));
        assert_eq!(arr[0]["result"]["valid"], json!(true));
        assert_eq!(arr[1]["id"], json!(11));
        assert_eq!(arr[1]["result"]["results"].as_array().unwrap().len(), 2);
        assert_eq!(arr[2]["id"], json!(12));
        assert_eq!(arr[2]["error"]["code"], json!(-32601));

        drop(writer);
        assert!(server_task.await.unwrap().is_ok());
    }
}
