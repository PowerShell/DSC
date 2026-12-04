// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::parser::inspect::{
    ExpressionParseBatchParams,
    ExpressionParseParams,
    ExpressionParser,
};
use rmcp::ErrorData as McpError;
use rust_i18n::t;
use serde_json::Value;

pub const METHOD_EXPRESSION_PARSE: &str = "expression/parse";
pub const METHOD_EXPRESSION_PARSE_BATCH: &str = "expression/parseBatch";

/// Handle a JSON-RPC `expression/parse` request.
///
/// # Errors
///
/// Returns [`McpError`] (`-32602` invalid params or `-32603` internal error) if deserialization or parsing fails.
pub fn handle_expression_parse(
    parser: &mut ExpressionParser,
    params: Option<Value>,
) -> Result<Value, McpError> {
    let params_value = params.ok_or_else(|| {
        McpError::invalid_params(t!("server.parse_dsc_expression.missingParams").to_string(), None)
    })?;
    let parsed_params: ExpressionParseParams = serde_json::from_value(params_value).map_err(|e| {
        McpError::invalid_params(
            t!("server.parse_dsc_expression.invalidParams", error = e.to_string()).to_string(),
            None,
        )
    })?;

    let result = parser.parse(&parsed_params).map_err(|e| {
        McpError::internal_error(
            t!("server.parse_dsc_expression.parseFailed", error = e.to_string()).to_string(),
            None,
        )
    })?;

    serde_json::to_value(result).map_err(|e| McpError::internal_error(e.to_string(), None))
}

/// Handle a JSON-RPC `expression/parseBatch` request.
///
/// # Errors
///
/// Returns [`McpError`] (`-32602` invalid params or `-32603` internal error) if deserialization or parsing fails.
pub fn handle_expression_parse_batch(
    parser: &mut ExpressionParser,
    params: Option<Value>,
) -> Result<Value, McpError> {
    let params_value = params.ok_or_else(|| {
        McpError::invalid_params(t!("server.parse_dsc_expression.missingParams").to_string(), None)
    })?;
    let parsed_params: ExpressionParseBatchParams = serde_json::from_value(params_value).map_err(|e| {
        McpError::invalid_params(
            t!("server.parse_dsc_expression.invalidParams", error = e.to_string()).to_string(),
            None,
        )
    })?;

    let result = parser.parse_batch(&parsed_params).map_err(|e| {
        McpError::internal_error(
            t!("server.parse_dsc_expression.parseFailed", error = e.to_string()).to_string(),
            None,
        )
    })?;

    serde_json::to_value(result).map_err(|e| McpError::internal_error(e.to_string(), None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn handle_single_parse_valid_and_invalid_params() {
        let mut parser = ExpressionParser::new().unwrap();
        let res = handle_expression_parse(
            &mut parser,
            Some(json!({
                "expression": "[add(1, 2)]",
                "includeTokens": true,
                "includeAst": true,
                "offsetEncoding": "utf16"
            })),
        )
        .unwrap();

        assert_eq!(res["isExpression"], json!(true));
        assert_eq!(res["valid"], json!(true));
        assert!(res["tokens"].is_array());
        assert_eq!(res["ast"]["kind"], json!("call"));

        let missing = handle_expression_parse(&mut parser, None).unwrap_err();
        assert_eq!(missing.code.0, -32602);

        let unknown_field = handle_expression_parse(
            &mut parser,
            Some(json!({ "expression": "[add(1, 2)]", "extra": true })),
        )
        .unwrap_err();
        assert_eq!(unknown_field.code.0, -32602);
    }

    #[test]
    fn handle_batch_parse_preserves_order() {
        let mut parser = ExpressionParser::new().unwrap();
        let res = handle_expression_parse_batch(
            &mut parser,
            Some(json!({
                "expressions": [
                    "plain",
                    "[concat('a', 'b')]",
                    "[broken("
                ],
                "includeTokens": false,
                "includeAst": false
            })),
        )
        .unwrap();

        let results = res["results"].as_array().unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0]["isExpression"], json!(false));
        assert_eq!(results[1]["isExpression"], json!(true));
        assert_eq!(results[1]["valid"], json!(true));
        assert_eq!(results[2]["isExpression"], json!(true));
        assert_eq!(results[2]["valid"], json!(false));
    }
}
