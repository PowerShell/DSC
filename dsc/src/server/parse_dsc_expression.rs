// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::server::mcp_server::McpServer;
use dsc_lib::parser::inspect::{
    ExpressionParseBatchParams,
    ExpressionParseBatchResult,
    ExpressionParseParams,
    ExpressionParseResult,
    ExpressionParser,
    OffsetEncoding,
};
use rmcp::{
    ErrorData as McpError,
    Json,
    handler::server::wrapper::Parameters,
    tool,
    tool_router,
};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::task;

fn default_true() -> bool {
    true
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ExpressionInput {
    Single(String),
    Batch(Vec<String>),
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParseExpressionRequest {
    #[schemars(
        description = "A DSC expression string or an array of DSC expression strings to parse without evaluating"
    )]
    pub expression: ExpressionInput,
    #[serde(default = "default_true")]
    #[schemars(
        description = "Include a flat, sorted token stream for syntax highlighting (default: true)"
    )]
    pub include_tokens: bool,
    #[serde(default)]
    #[schemars(
        description = "Include the structured AST for hover, signature help, and completions (default: false)"
    )]
    pub include_ast: bool,
    #[serde(default)]
    #[schemars(description = "Unit used for start/end offsets: 'utf16' (default) or 'utf8'")]
    pub offset_encoding: OffsetEncoding,
}

#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ParseExpressionResultValue {
    Single(ExpressionParseResult),
    Batch(ExpressionParseBatchResult),
}

#[derive(Serialize, JsonSchema)]
pub struct ParseExpressionResponse {
    pub result: ParseExpressionResultValue,
}

#[tool_router(router = parse_expression_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Parse a DSC expression or batch of expressions without evaluating them, returning tokens, syntax tree, and parse diagnostics.",
        annotations(
            title = "Parse a DSC expression or batch of expressions",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false,
        )
    )]
    pub async fn parse_expression(
        &self,
        Parameters(ParseExpressionRequest {
            expression,
            include_tokens,
            include_ast,
            offset_encoding,
        }): Parameters<ParseExpressionRequest>,
    ) -> Result<Json<ParseExpressionResponse>, McpError> {
        let result = task::spawn_blocking(move || {
            let mut parser = ExpressionParser::new().map_err(|e| {
                McpError::internal_error(
                    t!(
                        "server.parse_dsc_expression.parserInitializationFailed",
                        error = e.to_string()
                    ),
                    None,
                )
            })?;

            let value = match expression {
                ExpressionInput::Single(expr) => {
                    let parsed = parser
                        .parse(&ExpressionParseParams {
                            expression: expr,
                            include_tokens,
                            include_ast,
                            offset_encoding,
                        })
                        .map_err(|e| {
                            McpError::internal_error(
                                t!(
                                    "server.parse_dsc_expression.parseFailed",
                                    error = e.to_string()
                                ),
                                None,
                            )
                        })?;
                    ParseExpressionResultValue::Single(parsed)
                },
                ExpressionInput::Batch(expressions) => {
                    let parsed = parser
                        .parse_batch(&ExpressionParseBatchParams {
                            expression: expressions,
                            include_tokens,
                            include_ast,
                            offset_encoding,
                        })
                        .map_err(|e| {
                            McpError::internal_error(
                                t!(
                                    "server.parse_dsc_expression.parseFailed",
                                    error = e.to_string()
                                ),
                                None,
                            )
                        })?;
                    ParseExpressionResultValue::Batch(parsed)
                },
            };

            Ok(ParseExpressionResponse { result: value })
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))??;

        Ok(Json(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn parse_single_expression_tool_returns_tokens_and_ast() {
        let server = McpServer::new();
        let Json(resp) = server
            .parse_expression(Parameters(ParseExpressionRequest {
                expression: ExpressionInput::Single("[add(1, 2)]".to_string()),
                include_tokens: true,
                include_ast: true,
                offset_encoding: OffsetEncoding::Utf16,
            }))
            .await
            .unwrap();

        let serialized = serde_json::to_value(&resp).unwrap();
        assert_eq!(serialized["result"]["isExpression"], json!(true));
        assert_eq!(serialized["result"]["valid"], json!(true));
        assert!(serialized["result"]["tokens"].is_array());
        assert_eq!(serialized["result"]["ast"]["kind"], json!("call"));
    }

    #[tokio::test]
    async fn parse_batch_expression_tool_preserves_order() {
        let server = McpServer::new();
        let Json(resp) = server
            .parse_expression(Parameters(ParseExpressionRequest {
                expression: ExpressionInput::Batch(vec![
                    "plain".to_string(),
                    "[concat('a', 'b')]".to_string(),
                    "[broken(".to_string(),
                ]),
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            }))
            .await
            .unwrap();

        let serialized = serde_json::to_value(&resp).unwrap();
        let results = serialized["result"]["results"].as_array().unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0]["isExpression"], json!(false));
        assert_eq!(results[1]["isExpression"], json!(true));
        assert_eq!(results[1]["valid"], json!(true));
        assert_eq!(results[2]["isExpression"], json!(true));
        assert_eq!(results[2]["valid"], json!(false));
    }
}
