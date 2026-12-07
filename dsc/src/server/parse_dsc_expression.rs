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
    handler::server::router::tool::ToolRouter,
    handler::server::wrapper::Parameters,
    model::JsonObject,
    tool,
    tool_router,
};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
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

fn strip_nested_ids_in_defs(schema: &JsonObject) -> Arc<JsonObject> {
    let mut normalized = schema.clone();
    if let Some(Value::Object(defs)) = normalized.get_mut("$defs") {
        for def_value in defs.values_mut() {
            if let Value::Object(def_obj) = def_value {
                def_obj.remove("$id");
                def_obj.remove("$schema");
            }
        }
    }
    Arc::new(normalized)
}

#[tool_router(router = raw_parse_expression_router)]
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

impl McpServer {
    #[must_use]
    pub fn parse_expression_router() -> ToolRouter<Self> {
        let mut router = Self::raw_parse_expression_router();
        if let Some(route) = router.map.get_mut("parse_expression") {
            route.attr.input_schema = strip_nested_ids_in_defs(&route.attr.input_schema);
            if let Some(output_schema) = route.attr.output_schema.as_ref() {
                route.attr.output_schema = Some(strip_nested_ids_in_defs(output_schema));
            }
        }
        router
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn advertised_mcp_schemas_have_no_nested_ids_and_validate_single_and_batch() {
        let router = McpServer::parse_expression_router();
        let route = router.map.get("parse_expression").unwrap();

        let input_schema = Value::Object((*route.attr.input_schema).clone());
        let output_schema = Value::Object((**route.attr.output_schema.as_ref().unwrap()).clone());

        for schema in [&input_schema, &output_schema] {
            if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
                for def in defs.values() {
                    assert!(def.get("$id").is_none(), "nested $id found in $defs: {def}");
                    assert!(def.get("$schema").is_none(), "nested $schema found in $defs: {def}");
                }
            }
        }

        let input_validator = jsonschema::validator_for(&input_schema).unwrap();
        assert!(input_validator.is_valid(&json!({
            "expression": "[add(1, 2)]",
            "includeTokens": true,
            "includeAst": true,
            "offsetEncoding": "utf16"
        })));
        assert!(input_validator.is_valid(&json!({
            "expression": ["plain", "[concat('a', 'b')]"],
            "offsetEncoding": "utf8"
        })));

        let output_validator = jsonschema::validator_for(&output_schema).unwrap();
        let mut parser = ExpressionParser::new().unwrap();

        let single_ast = parser
            .parse(&ExpressionParseParams {
                expression: "[reference(resourceId('Microsoft.Windows/Registry', 'reg')).actualState[0]]".to_string(),
                include_tokens: true,
                include_ast: true,
                offset_encoding: OffsetEncoding::Utf16,
            })
            .unwrap();
        let single_resp = serde_json::to_value(ParseExpressionResponse {
            result: ParseExpressionResultValue::Single(single_ast),
        })
        .unwrap();
        assert!(output_validator.is_valid(&single_resp));

        let batch = parser
            .parse_batch(&ExpressionParseBatchParams {
                expression: vec!["plain".to_string(), "[broken(".to_string()],
                include_tokens: true,
                include_ast: true,
                offset_encoding: OffsetEncoding::Utf16,
            })
            .unwrap();
        let batch_resp = serde_json::to_value(ParseExpressionResponse {
            result: ParseExpressionResultValue::Batch(batch),
        })
        .unwrap();
        assert!(output_validator.is_valid(&batch_resp));
    }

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

    #[tokio::test]
    async fn parse_batch_expression_tool_rejects_oversized_batch() {
        let server = McpServer::new();
        let Err(err) = server
            .parse_expression(Parameters(ParseExpressionRequest {
                expression: ExpressionInput::Batch(vec!["plain".to_string(); 513]),
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            }))
            .await
        else {
            panic!("expected oversized batch to return McpError");
        };

        assert!(err.message.contains("Batch exceeds maximum length"));
    }
}
