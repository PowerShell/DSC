// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::collections::HashSet;

use dsc_lib_jsonschema::transforms::{idiomaticize_option_field, idiomaticize_string_enum};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser, TreeCursor};

use crate::dscerror::DscError;
use crate::schemas::dsc_repo::DscRepoSchema;

const MAX_PARSE_DEPTH: usize = 128;
const MAX_EXPRESSION_BYTES: usize = 64 * 1024;
const MAX_FUNCTION_NAME_BYTES: usize = 1024;
const MAX_TOKENS: usize = 16_384;
const MAX_CALL_NAME_TOTAL_BYTES: usize = 1024 * 1024;
const MAX_BATCH_SIZE: usize = 512;
const MAX_BATCH_EXPRESSION_BYTES: usize = 1024 * 1024;
const MAX_BATCH_TOKENS: usize = 65_536;
const MAX_BATCH_CALL_NAME_TOTAL_BYTES: usize = 4 * 1024 * 1024;

fn default_true() -> bool {
    true
}

fn deserialize_present_nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

fn nullable_expression_node_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    generator.subschema_for::<Option<ExpressionNode>>()
}

/// Unit used for `start`/`end` offsets in parsed expression tokens, AST nodes, and errors.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = OffsetEncoding::transform_export_schema_uris,
    transform = OffsetEncoding::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "offsetEncoding", folder_path = "server/expression")]
pub enum OffsetEncoding {
    /// UTF-16 code units (for VS Code / LSP).
    #[default]
    Utf16,
    /// UTF-8 byte offsets (native Rust / tree-sitter).
    Utf8,
}

/// Request parameters for parsing a single DSC expression string without evaluating it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = ExpressionParseParams::transform_export_schema_uris,
    transform = ExpressionParseParams::transform_schema_docs
)]
#[dsc_repo_schema(
    base_name = "parse.params",
    folder_path = "server/expression",
    should_bundle = true
)]
pub struct ExpressionParseParams {
    /// The scalar string to parse as a DSC expression.
    pub expression: String,
    /// Include a flat, sorted token stream for syntax highlighting.
    #[serde(default = "default_true")]
    pub include_tokens: bool,
    /// Include the structured AST for hover, signature help, and completions.
    #[serde(default)]
    pub include_ast: bool,
    /// Unit used for start/end offsets.
    #[serde(default)]
    pub offset_encoding: OffsetEncoding,
}

/// Request parameters for parsing a batch of DSC expression strings without evaluating them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = ExpressionParseBatchParams::transform_export_schema_uris,
    transform = ExpressionParseBatchParams::transform_schema_docs
)]
#[dsc_repo_schema(
    base_name = "parseBatch.params",
    folder_path = "server/expression",
    should_bundle = true
)]
pub struct ExpressionParseBatchParams {
    /// The scalar strings to parse as DSC expressions.
    pub expression: Vec<String>,
    /// Include a flat, sorted token stream for syntax highlighting.
    #[serde(default = "default_true")]
    pub include_tokens: bool,
    /// Include the structured AST for hover, signature help, and completions.
    #[serde(default)]
    pub include_ast: bool,
    /// Unit used for start/end offsets.
    #[serde(default)]
    pub offset_encoding: OffsetEncoding,
}

/// A half-open `[start, end)` character/byte span within an expression string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = Span::transform_export_schema_uris,
    transform = Span::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "span", folder_path = "server/expression")]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Token classification for semantic syntax highlighting of DSC expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline, transform = idiomaticize_string_enum)]
pub enum TokenKind {
    Bracket,
    Paren,
    Comma,
    Dot,
    Namespace,
    Function,
    Property,
    String,
    Number,
    Boolean,
    Unknown,
}

/// A single lexical token emitted from parsing a DSC expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(inline)]
pub struct ExpressionToken {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
    /// True for outer expression `[` / `]` delimiters (when `kind` is `bracket`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(transform = idiomaticize_option_field)]
    pub outer: Option<bool>,
    /// Full function name for `function` tokens or direct enclosing call for literal arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(transform = idiomaticize_option_field)]
    pub call_name: Option<String>,
    /// 0-based argument index when the token is a direct call argument.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(transform = idiomaticize_option_field)]
    pub arg_index: Option<usize>,
}

/// A syntax or parse error encountered while parsing a DSC expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(inline)]
pub struct ParseError {
    pub message: String,
    #[serde(default)]
    pub code: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// Structured AST node representing a parsed DSC expression or partial error recovery node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = ExpressionNode::transform_export_schema_uris,
    transform = ExpressionNode::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "node", folder_path = "server/expression")]
pub enum ExpressionNode {
    Call {
        #[serde(default)]
        namespace: Option<String>,
        name: String,
        #[serde(rename = "nameSpan")]
        name_span: Span,
        args: Vec<ExpressionNode>,
        start: usize,
        end: usize,
    },
    #[serde(rename = "memberAccess")]
    MemberAccess {
        target: Box<ExpressionNode>,
        member: String,
        #[serde(rename = "memberSpan")]
        member_span: Span,
        start: usize,
        end: usize,
    },
    #[serde(rename = "indexAccess")]
    IndexAccess {
        target: Box<ExpressionNode>,
        index: Box<ExpressionNode>,
        start: usize,
        end: usize,
    },
    String {
        value: String,
        start: usize,
        end: usize,
    },
    Number {
        value: i64,
        start: usize,
        end: usize,
    },
    Boolean {
        value: bool,
        start: usize,
        end: usize,
    },
    Error {
        #[serde(default)]
        message: Option<String>,
        start: usize,
        end: usize,
    },
}

/// Result of parsing a single DSC expression string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = ExpressionParseResult::transform_export_schema_uris,
    transform = ExpressionParseResult::transform_schema_docs
)]
#[dsc_repo_schema(
    base_name = "parse.result",
    folder_path = "server/expression",
    should_bundle = true
)]
pub struct ExpressionParseResult {
    /// False for plain strings and `[[`-escaped literals.
    pub is_expression: bool,
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(transform = idiomaticize_option_field)]
    pub tokens: Option<Vec<ExpressionToken>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present_nullable"
    )]
    #[schemars(schema_with = "nullable_expression_node_schema")]
    pub ast: Option<Option<ExpressionNode>>,
    pub errors: Vec<ParseError>,
}

/// Result of parsing a batch of DSC expression strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    transform = ExpressionParseBatchResult::transform_export_schema_uris,
    transform = ExpressionParseBatchResult::transform_schema_docs
)]
#[dsc_repo_schema(
    base_name = "parseBatch.result",
    folder_path = "server/expression",
    should_bundle = true
)]
pub struct ExpressionParseBatchResult {
    pub results: Vec<ExpressionParseResult>,
}

/// Maps UTF-8 byte offsets in a source string to the requested [`OffsetEncoding`].
struct OffsetMapper {
    utf16_by_byte: Option<Vec<usize>>,
}

impl OffsetMapper {
    fn new(input: &str, encoding: OffsetEncoding) -> Self {
        match encoding {
            OffsetEncoding::Utf8 => Self { utf16_by_byte: None },
            OffsetEncoding::Utf16 => {
                let mut map = vec![0usize; input.len() + 1];
                let map_len = map.len();
                let mut utf16_offset = 0usize;
                let mut last_byte = 0usize;
                for (byte_idx, ch) in input.char_indices() {
                    for slot in &mut map[last_byte..=byte_idx] {
                        *slot = utf16_offset;
                    }
                    utf16_offset += ch.len_utf16();
                    last_byte = byte_idx + ch.len_utf8();
                    for slot in &mut map[byte_idx + 1..last_byte.min(map_len)] {
                        *slot = utf16_offset;
                    }
                }
                for slot in &mut map[last_byte..] {
                    *slot = utf16_offset;
                }
                Self {
                    utf16_by_byte: Some(map),
                }
            },
        }
    }

    fn map(&self, byte_offset: usize) -> usize {
        match &self.utf16_by_byte {
            None => byte_offset,
            Some(map) => {
                if byte_offset < map.len() {
                    map[byte_offset]
                } else {
                    *map.last().unwrap_or(&0)
                }
            },
        }
    }

    fn span(&self, start_byte: usize, end_byte: usize) -> Span {
        Span {
            start: self.map(start_byte),
            end: self.map(end_byte),
        }
    }
}

/// Reusable parser instance for inspecting DSC expressions without evaluating them.
pub struct ExpressionParser {
    parser: Parser,
}

impl ExpressionParser {
    /// Create a new [`ExpressionParser`] configured for DSC expressions.
    ///
    /// # Errors
    ///
    /// Returns a [`DscError::Language`] if loading the `tree-sitter-dscexpression` grammar fails.
    pub fn new() -> Result<Self, DscError> {
        Ok(Self {
            parser: new_expression_parser()?,
        })
    }

    /// Parse a single DSC expression string without evaluating it.
    ///
    /// # Errors
    ///
    /// Returns a [`DscError::Parser`] if the underlying tree-sitter parser fails to produce a syntax tree.
    pub fn parse(&mut self, params: &ExpressionParseParams) -> Result<ExpressionParseResult, DscError> {
        parse_expression(&mut self.parser, params)
    }

    /// Parse a batch of DSC expression strings without evaluating them.
    ///
    /// # Errors
    ///
    /// Returns a [`DscError`] if parsing any expression fails internally.
    pub fn parse_batch(
        &mut self,
        params: &ExpressionParseBatchParams,
    ) -> Result<ExpressionParseBatchResult, DscError> {
        parse_expression_batch(&mut self.parser, params)
    }
}

/// Create a `tree-sitter` parser configured for DSC expressions.
///
/// # Errors
///
/// Returns a [`DscError::Language`] if loading the `tree-sitter-dscexpression` grammar fails.
pub(crate) fn new_expression_parser() -> Result<Parser, DscError> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_dscexpression::LANGUAGE.into())?;
    Ok(parser)
}

struct PreflightMetrics {
    total_nodes: usize,
    call_name_total_bytes: usize,
}

#[derive(Default)]
struct BatchBudget {
    total_nodes: usize,
    call_name_total_bytes: usize,
}

/// Iterative preflight that rejects inputs whose CST depth, logical AST depth (including
/// combined call nesting and `repeat1` accessor chains), function-name length, node count, or
/// estimated `callName` metadata allocation exceeds configured limits.
fn preflight_tree(root: &Node) -> Result<PreflightMetrics, DscError> {
    let mut stack: Vec<(Node<'_>, usize, usize, usize)> = vec![(*root, 1, 0, 0)];
    let mut total_nodes = 0usize;
    let mut call_name_total_bytes = 0usize;

    while let Some((node, cst_depth, ast_depth, active_call_name_len)) = stack.pop() {
        if cst_depth > MAX_PARSE_DEPTH || ast_depth > MAX_PARSE_DEPTH {
            return Err(DscError::Parser(
                t!("parser.inspect.maxDepthExceeded", max = MAX_PARSE_DEPTH).to_string(),
            ));
        }

        total_nodes += 1;
        if total_nodes > MAX_TOKENS {
            return Err(DscError::Parser(
                t!("parser.inspect.tokenBudgetExceeded", max = MAX_TOKENS).to_string(),
            ));
        }

        match node.kind() {
            "functionName" => {
                let name_len = node.end_byte().saturating_sub(node.start_byte());
                if name_len > MAX_FUNCTION_NAME_BYTES {
                    return Err(DscError::Parser(
                        t!("parser.inspect.functionNameTooLong", max = MAX_FUNCTION_NAME_BYTES).to_string(),
                    ));
                }
            },
            "expression" => {
                let accessor_count = node
                    .child_by_field_name("accessor")
                    .map_or(0, |acc| acc.named_child_count());
                let expr_ast_depth = ast_depth + 1 + accessor_count;
                if expr_ast_depth > MAX_PARSE_DEPTH {
                    return Err(DscError::Parser(
                        t!("parser.inspect.maxDepthExceeded", max = MAX_PARSE_DEPTH).to_string(),
                    ));
                }
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    let next_ast_depth = match child.kind() {
                        // `build_ast_function` sits beneath all `accessor_count` outer `Box<ExpressionNode>` wrappers.
                        "function" | "accessor" => expr_ast_depth,
                        _ => ast_depth,
                    };
                    stack.push((child, cst_depth + 1, next_ast_depth, 0));
                }
                continue;
            },
            "function" => {
                let fn_name_len = node
                    .child_by_field_name("name")
                    .map_or(0, |n| n.end_byte().saturating_sub(n.start_byte()));
                call_name_total_bytes = call_name_total_bytes.saturating_add(fn_name_len);
                if call_name_total_bytes > MAX_CALL_NAME_TOTAL_BYTES {
                    return Err(DscError::Parser(
                        t!("parser.inspect.callNameBudgetExceeded", max = MAX_CALL_NAME_TOTAL_BYTES).to_string(),
                    ));
                }
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    let next_call_len = if matches!(child.kind(), "arguments" | "ERROR") {
                        fn_name_len
                    } else {
                        0
                    };
                    stack.push((child, cst_depth + 1, ast_depth, next_call_len));
                }
                continue;
            },
            "arguments" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if matches!(child.kind(), "'" | "string" | "number" | "boolean") {
                        call_name_total_bytes = call_name_total_bytes.saturating_add(active_call_name_len);
                        if call_name_total_bytes > MAX_CALL_NAME_TOTAL_BYTES {
                            return Err(DscError::Parser(
                                t!("parser.inspect.callNameBudgetExceeded", max = MAX_CALL_NAME_TOTAL_BYTES).to_string(),
                            ));
                        }
                    }
                    stack.push((child, cst_depth + 1, ast_depth, active_call_name_len));
                }
                continue;
            },
            "ERROR" => {
                let mut cursor = node.walk();
                let mut tracked_call_len = active_call_name_len;
                for child in node.children(&mut cursor) {
                    if child.kind() == "functionName" {
                        tracked_call_len = child.end_byte().saturating_sub(child.start_byte());
                        call_name_total_bytes = call_name_total_bytes.saturating_add(tracked_call_len);
                    } else if matches!(child.kind(), "'" | "string" | "number" | "boolean") {
                        call_name_total_bytes = call_name_total_bytes.saturating_add(tracked_call_len);
                    }
                    if call_name_total_bytes > MAX_CALL_NAME_TOTAL_BYTES {
                        return Err(DscError::Parser(
                            t!("parser.inspect.callNameBudgetExceeded", max = MAX_CALL_NAME_TOTAL_BYTES).to_string(),
                        ));
                    }
                    stack.push((child, cst_depth + 1, ast_depth, tracked_call_len));
                }
                continue;
            },
            _ => {},
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            stack.push((child, cst_depth + 1, ast_depth, 0));
        }
    }
    Ok(PreflightMetrics {
        total_nodes,
        call_name_total_bytes,
    })
}

/// Parse a DSC expression string without evaluating it, returning tokens, AST, and syntax errors.
///
/// # Errors
///
/// Returns a [`DscError::Parser`] if the underlying tree-sitter parser fails to produce a syntax tree
/// or if the expression exceeds configured size, depth, or token-budget limits.
pub(crate) fn parse_expression(
    parser: &mut Parser,
    params: &ExpressionParseParams,
) -> Result<ExpressionParseResult, DscError> {
    parse_expression_inner(
        parser,
        params.expression.as_str(),
        params.include_tokens,
        params.include_ast,
        params.offset_encoding,
        None,
    )
}

fn parse_expression_inner(
    parser: &mut Parser,
    input: &str,
    include_tokens: bool,
    include_ast: bool,
    offset_encoding: OffsetEncoding,
    batch_budget: Option<&mut BatchBudget>,
) -> Result<ExpressionParseResult, DscError> {
    if input.len() > MAX_EXPRESSION_BYTES {
        return Err(DscError::Parser(
            t!("parser.inspect.expressionTooLarge", max = MAX_EXPRESSION_BYTES).to_string(),
        ));
    }

    // Empty or whitespace-only scalar strings are plain strings, not expressions.
    if input.trim().is_empty() {
        return Ok(ExpressionParseResult {
            is_expression: false,
            valid: true,
            tokens: include_tokens.then(Vec::new),
            ast: include_ast.then_some(None),
            errors: Vec::new(),
        });
    }

    let Some(tree) = parser.parse(input, None) else {
        return Err(DscError::Parser(
            t!("parser.failedToParse", statement = input).to_string(),
        ));
    };

    let root = tree.root_node();
    let metrics = preflight_tree(&root)?;

    if let Some(budget) = batch_budget {
        budget.total_nodes = budget.total_nodes.saturating_add(metrics.total_nodes);
        if budget.total_nodes > MAX_BATCH_TOKENS {
            return Err(DscError::Parser(
                t!("parser.inspect.batchTokenBudgetExceeded", max = MAX_BATCH_TOKENS).to_string(),
            ));
        }
        budget.call_name_total_bytes = budget
            .call_name_total_bytes
            .saturating_add(metrics.call_name_total_bytes);
        if budget.call_name_total_bytes > MAX_BATCH_CALL_NAME_TOTAL_BYTES {
            return Err(DscError::Parser(
                t!(
                    "parser.inspect.batchCallNameBudgetExceeded",
                    max = MAX_BATCH_CALL_NAME_TOTAL_BYTES
                )
                .to_string(),
            ));
        }
    }

    if is_non_expression_statement(&root) {
        return Ok(ExpressionParseResult {
            is_expression: false,
            valid: true,
            tokens: include_tokens.then(Vec::new),
            ast: include_ast.then_some(None),
            errors: Vec::new(),
        });
    }

    let mapper = OffsetMapper::new(input, offset_encoding);
    let bytes = input.as_bytes();

    let mut errors = Vec::new();
    collect_cst_errors(&root, bytes, &mapper, &mut errors);
    validate_numbers_in_cst(&root, bytes, &mapper, &mut errors);

    let tokens = if include_tokens {
        let mut collected = Vec::new();
        collect_tokens_statement(&root, bytes, &mapper, &mut collected);
        collected.sort_by_key(|tok| (tok.start, tok.end));
        dedup_overlapping_tokens(&mut collected);
        Some(collected)
    } else {
        None
    };

    let ast = if include_ast {
        Some(Some(build_ast_statement(&root, bytes, &mapper, &mut errors)))
    } else {
        None
    };

    dedup_errors(&mut errors);
    let valid = errors.is_empty();

    Ok(ExpressionParseResult {
        is_expression: true,
        valid,
        tokens,
        ast,
        errors,
    })
}

/// Parse a batch of DSC expression strings without evaluating them.
///
/// # Errors
///
/// Returns a [`DscError`] if parsing any expression fails internally or if the batch exceeds
/// configured item-count, input-size, token, or call-name metadata limits.
pub(crate) fn parse_expression_batch(
    parser: &mut Parser,
    params: &ExpressionParseBatchParams,
) -> Result<ExpressionParseBatchResult, DscError> {
    if params.expression.len() > MAX_BATCH_SIZE {
        return Err(DscError::Parser(
            t!("parser.inspect.batchTooLarge", max = MAX_BATCH_SIZE).to_string(),
        ));
    }

    let total_input_bytes: usize = params
        .expression
        .iter()
        .fold(0usize, |acc, expr| acc.saturating_add(expr.len()));
    if total_input_bytes > MAX_BATCH_EXPRESSION_BYTES {
        return Err(DscError::Parser(
            t!(
                "parser.inspect.batchExpressionBytesExceeded",
                max = MAX_BATCH_EXPRESSION_BYTES
            )
            .to_string(),
        ));
    }

    let mut budget = BatchBudget::default();
    let mut results = Vec::with_capacity(params.expression.len());
    for expression in &params.expression {
        results.push(parse_expression_inner(
            parser,
            expression,
            params.include_tokens,
            params.include_ast,
            params.offset_encoding,
            Some(&mut budget),
        )?);
    }
    Ok(ExpressionParseBatchResult { results })
}

fn is_non_expression_statement(root: &Node) -> bool {
    if root.has_error() || root.kind() != "statement" {
        return false;
    }
    let mut cursor = root.walk();
    let mut non_expression = false;
    for child in root.named_children(&mut cursor) {
        match child.kind() {
            "stringLiteral" | "escapedStringLiteral" => non_expression = true,
            _ => return false,
        }
    }
    non_expression
}

fn collect_cst_errors(node: &Node, bytes: &[u8], mapper: &OffsetMapper, errors: &mut Vec<ParseError>) {
    if node.is_missing() {
        let span = mapper.span(node.start_byte(), node.end_byte());
        errors.push(ParseError {
            message: t!("parser.inspect.missingToken", token = node.kind()).to_string(),
            code: Some("missing_token".to_string()),
            start: span.start,
            end: span.end,
        });
        return;
    }

    if node.is_error() {
        let span = mapper.span(node.start_byte(), node.end_byte());
        let snippet = node
            .utf8_text(bytes)
            .unwrap_or("")
            .trim();
        let message = if snippet.is_empty() {
            t!("parser.inspect.expectedExpressionOrArgument").to_string()
        } else {
            t!("parser.inspect.unexpectedSyntax", text = snippet).to_string()
        };
        errors.push(ParseError {
            message,
            code: Some("syntax_error".to_string()),
            start: span.start,
            end: span.end,
        });
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_cst_errors(&child, bytes, mapper, errors);
    }
}

fn validate_numbers_in_cst(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) {
    if node.kind() == "number" && !node.is_missing() {
        let text = node.utf8_text(bytes).unwrap_or("");
        let is_index = node.parent().is_some_and(|p| p.kind() == "index");
        let is_valid = if is_index {
            text.parse::<i64>().is_ok()
        } else {
            text.parse::<i32>().is_ok()
        };
        if !is_valid {
            let span = mapper.span(node.start_byte(), node.end_byte());
            let message = if is_index {
                t!("parser.inspect.invalidIndexInteger", value = text).to_string()
            } else {
                t!("parser.inspect.invalidArgumentInteger", value = text).to_string()
            };
            errors.push(ParseError {
                message,
                code: Some("invalid_number".to_string()),
                start: span.start,
                end: span.end,
            });
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        validate_numbers_in_cst(&child, bytes, mapper, errors);
    }
}

fn dedup_errors(errors: &mut Vec<ParseError>) {
    let mut seen: HashSet<(usize, usize, Option<String>, String)> = HashSet::new();
    errors.retain(|e| seen.insert((e.start, e.end, e.code.clone(), e.message.clone())));
}

fn dedup_overlapping_tokens(tokens: &mut Vec<ExpressionToken>) {
    let mut deduped: Vec<ExpressionToken> = Vec::with_capacity(tokens.len());
    for tok in tokens.drain(..) {
        if tok.start == tok.end {
            continue;
        }
        if let Some(prev) = deduped.last()
            && prev.start == tok.start
            && prev.end == tok.end
        {
            continue;
        }
        deduped.push(tok);
    }
    *tokens = deduped;
}

#[derive(Clone)]
struct CallArgContext {
    call_name: String,
    arg_index: usize,
}

fn collect_tokens_statement(
    root: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    if root.kind() == "ERROR" {
        let mut root_bracket_depth = 0usize;
        collect_tokens_error(
            root,
            bytes,
            mapper,
            Some(&mut root_bracket_depth),
            None,
            tokens,
        );
        return;
    }

    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "[" | "]" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Bracket,
                    start: span.start,
                    end: span.end,
                    outer: Some(true),
                    call_name: None,
                    arg_index: None,
                });
            },
            "expression" => collect_tokens_expression(&child, bytes, mapper, tokens),
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

fn collect_tokens_expression(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "function" => collect_tokens_function(&child, bytes, mapper, tokens),
            "accessor" => collect_tokens_accessor(&child, bytes, mapper, tokens),
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

fn collect_tokens_function(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let full_name = node
        .child_by_field_name("name")
        .and_then(|n| n.utf8_text(bytes).ok())
        .map(str::to_string);

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "functionName" => emit_function_name_tokens(&child, bytes, mapper, tokens),
            "(" | ")" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Paren,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
            "arguments" => {
                collect_tokens_arguments(&child, bytes, mapper, full_name.as_deref(), tokens);
            },
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

struct FunctionNameParts<'a> {
    full_name: &'a str,
    namespace_span: Option<Span>,
    dot_span: Option<Span>,
    name: &'a str,
    name_span: Span,
}

fn split_function_name<'a>(
    node: &Node,
    bytes: &'a [u8],
    mapper: &OffsetMapper,
) -> FunctionNameParts<'a> {
    let full_name = node.utf8_text(bytes).unwrap_or("");
    let start_byte = node.start_byte();
    let end_byte = node.end_byte();

    if let Some(dot_rel) = full_name.find('.') {
        let dot_byte = start_byte + dot_rel;
        FunctionNameParts {
            full_name,
            namespace_span: Some(mapper.span(start_byte, dot_byte)),
            dot_span: Some(mapper.span(dot_byte, dot_byte + 1)),
            name: &full_name[dot_rel + 1..],
            name_span: mapper.span(dot_byte + 1, end_byte),
        }
    } else {
        FunctionNameParts {
            full_name,
            namespace_span: None,
            dot_span: None,
            name: full_name,
            name_span: mapper.span(start_byte, end_byte),
        }
    }
}

fn consume_quoted_string_span<'a>(
    children: &[Node<'a>],
    index: &mut usize,
    bytes: &'a [u8],
) -> (usize, usize, &'a str) {
    let start_byte = children[*index].start_byte();
    let mut end_byte = children[*index].end_byte();
    let mut raw_text = "";
    if *index + 1 < children.len() && children[*index + 1].kind() == "string" {
        let str_node = children[*index + 1];
        raw_text = str_node.utf8_text(bytes).unwrap_or("");
        end_byte = str_node.end_byte();
        *index += 1;
        if *index + 1 < children.len()
            && children[*index + 1].kind() == "'"
            && !children[*index + 1].is_missing()
        {
            end_byte = children[*index + 1].end_byte();
            *index += 1;
        }
    }
    (start_byte, end_byte, raw_text)
}

fn push_literal_token(
    tokens: &mut Vec<ExpressionToken>,
    kind: TokenKind,
    span: Span,
    arg_ctx: Option<&CallArgContext>,
) {
    tokens.push(ExpressionToken {
        kind,
        start: span.start,
        end: span.end,
        outer: None,
        call_name: arg_ctx.map(|c| c.call_name.clone()),
        arg_index: arg_ctx.map(|c| c.arg_index),
    });
}

fn emit_function_name_tokens(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let parts = split_function_name(node, bytes, mapper);

    if let Some(ns_span) = parts.namespace_span
        && ns_span.end > ns_span.start
    {
        tokens.push(ExpressionToken {
            kind: TokenKind::Namespace,
            start: ns_span.start,
            end: ns_span.end,
            outer: None,
            call_name: None,
            arg_index: None,
        });
    }
    if let Some(dot_span) = parts.dot_span {
        tokens.push(ExpressionToken {
            kind: TokenKind::Dot,
            start: dot_span.start,
            end: dot_span.end,
            outer: None,
            call_name: None,
            arg_index: None,
        });
    }
    tokens.push(ExpressionToken {
        kind: TokenKind::Function,
        start: parts.name_span.start,
        end: parts.name_span.end,
        outer: None,
        call_name: Some(parts.full_name.to_string()),
        arg_index: None,
    });
}

fn collect_tokens_arguments(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    call_name: Option<&str>,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut arg_index = 0usize;
    let mut cursor = node.walk();
    let children: Vec<Node> = node.children(&mut cursor).collect();
    let mut i = 0usize;

    while i < children.len() {
        let child = children[i];
        if child.is_missing() {
            i += 1;
            continue;
        }
        let arg_ctx = call_name.map(|name| CallArgContext {
            call_name: name.to_string(),
            arg_index,
        });
        match child.kind() {
            "," => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Comma,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                arg_index += 1;
                i += 1;
            },
            "'" => {
                let (start_byte, end_byte, _) = consume_quoted_string_span(&children, &mut i, bytes);
                push_literal_token(
                    tokens,
                    TokenKind::String,
                    mapper.span(start_byte, end_byte),
                    arg_ctx.as_ref(),
                );
                i += 1;
            },
            "string" => {
                push_literal_token(
                    tokens,
                    TokenKind::String,
                    mapper.span(child.start_byte(), child.end_byte()),
                    arg_ctx.as_ref(),
                );
                i += 1;
            },
            "number" => {
                push_literal_token(
                    tokens,
                    TokenKind::Number,
                    mapper.span(child.start_byte(), child.end_byte()),
                    arg_ctx.as_ref(),
                );
                i += 1;
            },
            "boolean" => {
                push_literal_token(
                    tokens,
                    TokenKind::Boolean,
                    mapper.span(child.start_byte(), child.end_byte()),
                    arg_ctx.as_ref(),
                );
                i += 1;
            },
            "expression" => {
                collect_tokens_expression(&child, bytes, mapper, tokens);
                i += 1;
            },
            "ERROR" => {
                if let Some(mut ctx) = arg_ctx {
                    collect_tokens_error(&child, bytes, mapper, None, Some(&mut ctx), tokens);
                    arg_index = ctx.arg_index;
                } else {
                    collect_tokens_error(&child, bytes, mapper, None, None, tokens);
                }
                i += 1;
            },
            _ => {
                collect_tokens_fallback(&child, bytes, mapper, None, tokens);
                i += 1;
            },
        }
    }
}

fn collect_tokens_accessor(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "memberAccess" => collect_tokens_member_access(&child, bytes, mapper, tokens),
            "index" => collect_tokens_index(&child, bytes, mapper, tokens),
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

fn collect_tokens_member_access(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "." => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Dot,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
            "memberName" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Property,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

fn collect_tokens_index(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_missing() {
            continue;
        }
        match child.kind() {
            "[" | "]" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Bracket,
                    start: span.start,
                    end: span.end,
                    outer: Some(false),
                    call_name: None,
                    arg_index: None,
                });
            },
            "number" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Number,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
            "propertyName" => {
                // `propertyName` directly spans `'...'` including single quotes.
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::String,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
            "expression" => collect_tokens_expression(&child, bytes, mapper, tokens),
            "ERROR" => collect_tokens_error(&child, bytes, mapper, None, None, tokens),
            _ => collect_tokens_fallback(&child, bytes, mapper, None, tokens),
        }
    }
}

fn followed_by_open_paren(byte_pos: usize, bytes: &[u8]) -> bool {
    let mut idx = byte_pos;
    while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\n') {
        idx += 1;
    }
    idx < bytes.len() && bytes[idx] == b'('
}

fn classify_bracket_outer(is_open: bool, root_bracket_depth: Option<&mut usize>) -> bool {
    let Some(depth) = root_bracket_depth else {
        return false;
    };
    if is_open {
        let is_outer = *depth == 0;
        *depth += 1;
        is_outer
    } else {
        *depth = depth.saturating_sub(1);
        *depth == 0
    }
}

fn emit_tokens_from_raw_gap(
    start_byte: usize,
    end_byte: usize,
    bytes: &[u8],
    mapper: &OffsetMapper,
    mut root_bracket_depth: Option<&mut usize>,
    mut arg_ctx: Option<&mut CallArgContext>,
    tokens: &mut Vec<ExpressionToken>,
) {
    let mut pos = start_byte;
    let limit = end_byte.min(bytes.len());
    while pos < limit {
        let b = bytes[pos];
        if matches!(b, b' ' | b'\n') {
            pos += 1;
            continue;
        }
        match b {
            b'[' | b']' => {
                let is_outer = classify_bracket_outer(b == b'[', root_bracket_depth.as_deref_mut());
                let span = mapper.span(pos, pos + 1);
                tokens.push(ExpressionToken {
                    kind: TokenKind::Bracket,
                    start: span.start,
                    end: span.end,
                    outer: Some(is_outer),
                    call_name: None,
                    arg_index: None,
                });
                pos += 1;
            },
            b'(' | b')' => {
                let span = mapper.span(pos, pos + 1);
                tokens.push(ExpressionToken {
                    kind: TokenKind::Paren,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                pos += 1;
            },
            b',' => {
                let span = mapper.span(pos, pos + 1);
                tokens.push(ExpressionToken {
                    kind: TokenKind::Comma,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                if let Some(ctx) = arg_ctx.as_deref_mut() {
                    ctx.arg_index += 1;
                }
                pos += 1;
            },
            b'.' => {
                let span = mapper.span(pos, pos + 1);
                tokens.push(ExpressionToken {
                    kind: TokenKind::Dot,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                pos += 1;
            },
            _ => {
                let run_start = pos;
                pos += 1;
                while pos < limit
                    && !matches!(bytes[pos], b' ' | b'\n' | b'[' | b']' | b'(' | b')' | b',' | b'.')
                {
                    pos += 1;
                }
                // Advance to a valid UTF-8 char boundary if we stopped mid-codepoint.
                while pos < limit && (bytes[pos] & 0xC0) == 0x80 {
                    pos += 1;
                }
                let span = mapper.span(run_start, pos);
                tokens.push(ExpressionToken {
                    kind: TokenKind::Unknown,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
            },
        }
    }
}

fn collect_tokens_error(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    mut root_bracket_depth: Option<&mut usize>,
    mut arg_ctx: Option<&mut CallArgContext>,
    tokens: &mut Vec<ExpressionToken>,
) {
    if node.child_count() == 0 {
        emit_tokens_from_raw_gap(
            node.start_byte(),
            node.end_byte(),
            bytes,
            mapper,
            root_bracket_depth,
            arg_ctx,
            tokens,
        );
        return;
    }

    let mut cursor = node.walk();
    let children: Vec<Node> = node.children(&mut cursor).collect();
    let mut i = 0usize;
    let mut gap_pos = node.start_byte();
    let mut last_call_name: Option<String> = None;

    while i < children.len() {
        let child = children[i];
        if child.is_missing() {
            i += 1;
            continue;
        }
        if child.start_byte() > gap_pos {
            emit_tokens_from_raw_gap(
                gap_pos,
                child.start_byte(),
                bytes,
                mapper,
                root_bracket_depth.as_deref_mut(),
                arg_ctx.as_deref_mut(),
                tokens,
            );
        }
        gap_pos = child.end_byte();

        match child.kind() {
            "expression" => {
                collect_tokens_expression(&child, bytes, mapper, tokens);
                i += 1;
            },
            "function" => {
                collect_tokens_function(&child, bytes, mapper, tokens);
                i += 1;
            },
            "accessor" => {
                collect_tokens_accessor(&child, bytes, mapper, tokens);
                i += 1;
            },
            "memberAccess" => {
                collect_tokens_member_access(&child, bytes, mapper, tokens);
                i += 1;
            },
            "index" => {
                collect_tokens_index(&child, bytes, mapper, tokens);
                i += 1;
            },
            "arguments" => {
                collect_tokens_arguments(&child, bytes, mapper, last_call_name.as_deref(), tokens);
                i += 1;
            },
            "(" | ")" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Paren,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                i += 1;
            },
            "," => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Comma,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                if let Some(ctx) = arg_ctx.as_deref_mut() {
                    ctx.arg_index += 1;
                }
                i += 1;
            },
            "." => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Dot,
                    start: span.start,
                    end: span.end,
                    outer: None,
                    call_name: None,
                    arg_index: None,
                });
                i += 1;
            },
            "[" | "]" => {
                let is_outer = classify_bracket_outer(
                    child.kind() == "[",
                    root_bracket_depth.as_deref_mut(),
                );
                let span = mapper.span(child.start_byte(), child.end_byte());
                tokens.push(ExpressionToken {
                    kind: TokenKind::Bracket,
                    start: span.start,
                    end: span.end,
                    outer: Some(is_outer),
                    call_name: None,
                    arg_index: None,
                });
                i += 1;
            },
            "'" => {
                let (start_byte, end_byte, _) = consume_quoted_string_span(&children, &mut i, bytes);
                gap_pos = end_byte;
                push_literal_token(
                    tokens,
                    TokenKind::String,
                    mapper.span(start_byte, end_byte),
                    arg_ctx.as_deref(),
                );
                i += 1;
            },
            "propertyName" => {
                push_literal_token(
                    tokens,
                    TokenKind::String,
                    mapper.span(child.start_byte(), child.end_byte()),
                    None,
                );
                i += 1;
            },
            "number" => {
                push_literal_token(
                    tokens,
                    TokenKind::Number,
                    mapper.span(child.start_byte(), child.end_byte()),
                    arg_ctx.as_deref(),
                );
                i += 1;
            },
            "boolean" => {
                push_literal_token(
                    tokens,
                    TokenKind::Boolean,
                    mapper.span(child.start_byte(), child.end_byte()),
                    arg_ctx.as_deref(),
                );
                i += 1;
            },
            "functionName" => {
                if followed_by_open_paren(child.end_byte(), bytes) {
                    last_call_name = child.utf8_text(bytes).ok().map(str::to_string);
                    emit_function_name_tokens(&child, bytes, mapper, tokens);
                } else {
                    let span = mapper.span(child.start_byte(), child.end_byte());
                    tokens.push(ExpressionToken {
                        kind: TokenKind::Unknown,
                        start: span.start,
                        end: span.end,
                        outer: None,
                        call_name: None,
                        arg_index: None,
                    });
                }
                i += 1;
            },
            "ERROR" => {
                collect_tokens_error(&child, bytes, mapper, None, arg_ctx.as_deref_mut(), tokens);
                i += 1;
            },
            _ => {
                collect_tokens_fallback(&child, bytes, mapper, arg_ctx.as_deref(), tokens);
                i += 1;
            },
        }
    }

    if node.end_byte() > gap_pos {
        emit_tokens_from_raw_gap(
            gap_pos,
            node.end_byte(),
            bytes,
            mapper,
            root_bracket_depth,
            arg_ctx,
            tokens,
        );
    }
}

fn collect_tokens_fallback(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    arg_ctx: Option<&CallArgContext>,
    tokens: &mut Vec<ExpressionToken>,
) {
    if node.is_missing() {
        return;
    }
    if node.child_count() == 0 {
        if node.end_byte() > node.start_byte() {
            let span = mapper.span(node.start_byte(), node.end_byte());
            let kind = match node.kind() {
                "[" | "]" => TokenKind::Bracket,
                "(" | ")" => TokenKind::Paren,
                "," => TokenKind::Comma,
                "." => TokenKind::Dot,
                "memberName" => TokenKind::Property,
                "number" => TokenKind::Number,
                "boolean" => TokenKind::Boolean,
                "string" => TokenKind::String,
                _ => TokenKind::Unknown,
            };
            let outer = matches!(kind, TokenKind::Bracket).then_some(false);
            tokens.push(ExpressionToken {
                kind,
                start: span.start,
                end: span.end,
                outer,
                call_name: if matches!(kind, TokenKind::Number | TokenKind::Boolean | TokenKind::String) {
                    arg_ctx.map(|c| c.call_name.clone())
                } else {
                    None
                },
                arg_index: if matches!(kind, TokenKind::Number | TokenKind::Boolean | TokenKind::String) {
                    arg_ctx.map(|c| c.arg_index)
                } else {
                    None
                },
            });
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "ERROR" {
            collect_tokens_error(&child, bytes, mapper, None, None, tokens);
        } else {
            collect_tokens_fallback(&child, bytes, mapper, None, tokens);
        }
    }
}

fn build_ast_statement(
    root: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) -> ExpressionNode {
    if root.kind() == "ERROR" {
        return build_ast_from_error(root, bytes, mapper, errors);
    }

    let mut cursor = root.walk();
    let children: Vec<Node> = root.named_children(&mut cursor).collect();

    if let Some(expr_node) = children.iter().find(|n| n.kind() == "expression" && !n.is_error())
        && children.len() == 1
    {
        return build_ast_expression(expr_node, bytes, mapper, errors);
    }

    if children.len() == 2
        && children[0].kind() == "expression"
        && children[1].kind() == "ERROR"
        && children[1].utf8_text(bytes).unwrap_or("").trim() == "."
    {
        let target = build_ast_expression(&children[0], bytes, mapper, errors);
        let err_span = mapper.span(children[1].start_byte(), children[1].end_byte());
        let start = node_start(&target);
        return ExpressionNode::MemberAccess {
            target: Box::new(target),
            member: String::new(),
            member_span: Span {
                start: err_span.end,
                end: err_span.end,
            },
            start,
            end: err_span.end,
        };
    }

    if children.is_empty() {
        let span = mapper.span(root.start_byte(), root.end_byte());
        return ExpressionNode::Error {
            message: errors.first().map(|e| e.message.clone()),
            start: span.start,
            end: span.end,
        };
    }

    if children.len() == 1 && children[0].kind() == "ERROR" {
        return build_ast_from_error(&children[0], bytes, mapper, errors);
    }

    let span = mapper.span(root.start_byte(), root.end_byte());
    ExpressionNode::Error {
        message: errors.first().map(|e| e.message.clone()),
        start: span.start,
        end: span.end,
    }
}

fn build_ast_from_error(
    error_node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) -> ExpressionNode {
    let mut cursor = error_node.walk();
    let children: Vec<Node> = error_node.children(&mut cursor).collect();
    for child in &children {
        match child.kind() {
            "expression" => return build_ast_expression(child, bytes, mapper, errors),
            "function" => return build_ast_function(child, bytes, mapper, errors),
            _ => {},
        }
    }

    // Reconstruct a partial Call node when `functionName` is followed by `(` without closing `)`.
    for (idx, child) in children.iter().enumerate() {
        if child.kind() == "functionName" && followed_by_open_paren(child.end_byte(), bytes) {
            let parts = split_function_name(child, bytes, mapper);
            let namespace = parts
                .namespace_span
                .and_then(|_| parts.full_name.split('.').next())
                .map(str::to_string);
            let mut args = Vec::new();
            if let Some(args_node) = children[idx + 1..].iter().find(|n| n.kind() == "arguments") {
                collect_ast_arguments(args_node, bytes, mapper, errors, &mut args);
            }
            let span = mapper.span(child.start_byte(), error_node.end_byte());
            return ExpressionNode::Call {
                namespace,
                name: parts.name.to_string(),
                name_span: parts.name_span,
                args,
                start: span.start,
                end: span.end,
            };
        }
    }

    let span = mapper.span(error_node.start_byte(), error_node.end_byte());
    let text = error_node.utf8_text(bytes).unwrap_or("").trim();
    ExpressionNode::Error {
        message: if text.is_empty() {
            None
        } else {
            Some(t!("parser.inspect.unexpectedSyntax", text = text).to_string())
        },
        start: span.start,
        end: span.end,
    }
}

fn build_ast_expression(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) -> ExpressionNode {
    let Some(func_node) = node.child_by_field_name("function") else {
        let span = mapper.span(node.start_byte(), node.end_byte());
        return ExpressionNode::Error {
            message: Some(t!("parser.expression.functionNodeNotFound").to_string()),
            start: span.start,
            end: span.end,
        };
    };

    let mut current = build_ast_function(&func_node, bytes, mapper, errors);

    if let Some(accessor_node) = node.child_by_field_name("accessor") {
        let mut cursor = accessor_node.walk();
        for child in accessor_node.named_children(&mut cursor) {
            if child.is_error() {
                let err_span = mapper.span(child.start_byte(), child.end_byte());
                current = ExpressionNode::Error {
                    message: Some(t!("parser.expression.accessorParsingError").to_string()),
                    start: node_start(&current),
                    end: err_span.end,
                };
                continue;
            }
            match child.kind() {
                "memberAccess" => {
                    let acc_span = mapper.span(child.start_byte(), child.end_byte());
                    let (member, member_span) = if let Some(member_node) = child.child_by_field_name("name")
                        && !member_node.is_missing()
                    {
                        let text = member_node.utf8_text(bytes).unwrap_or("").to_string();
                        let ms = mapper.span(member_node.start_byte(), member_node.end_byte());
                        (text, ms)
                    } else {
                        (String::new(), Span { start: acc_span.end, end: acc_span.end })
                    };
                    let start = node_start(&current);
                    current = ExpressionNode::MemberAccess {
                        target: Box::new(current),
                        member,
                        member_span,
                        start,
                        end: acc_span.end,
                    };
                },
                "index" => {
                    let acc_span = mapper.span(child.start_byte(), child.end_byte());
                    let index_ast = if let Some(index_val) = child.child_by_field_name("indexValue") {
                        build_ast_index_value(&index_val, bytes, mapper, errors)
                    } else {
                        ExpressionNode::Error {
                            message: Some(t!("parser.expression.indexNotFound").to_string()),
                            start: acc_span.start,
                            end: acc_span.end,
                        }
                    };
                    let start = node_start(&current);
                    current = ExpressionNode::IndexAccess {
                        target: Box::new(current),
                        index: Box::new(index_ast),
                        start,
                        end: acc_span.end,
                    };
                },
                _ => {},
            }
        }
    }

    current
}

fn build_ast_function(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) -> ExpressionNode {
    let fn_span = mapper.span(node.start_byte(), node.end_byte());
    let Some(name_node) = node.child_by_field_name("name") else {
        return ExpressionNode::Error {
            message: Some(t!("parser.functions.nameNodeNotFound").to_string()),
            start: fn_span.start,
            end: fn_span.end,
        };
    };

    let parts = split_function_name(&name_node, bytes, mapper);
    let namespace = parts
        .namespace_span
        .and_then(|_| parts.full_name.split('.').next())
        .map(str::to_string);

    let mut args = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "arguments" {
            collect_ast_arguments(&child, bytes, mapper, errors, &mut args);
        } else if child.is_error() {
            let err_span = mapper.span(child.start_byte(), child.end_byte());
            let text = child.utf8_text(bytes).unwrap_or("").trim();
            args.push(ExpressionNode::Error {
                message: if text.is_empty() {
                    None
                } else {
                    Some(t!("parser.inspect.unexpectedSyntax", text = text).to_string())
                },
                start: err_span.start,
                end: err_span.end,
            });
        }
    }

    ExpressionNode::Call {
        namespace,
        name: parts.name.to_string(),
        name_span: parts.name_span,
        args,
        start: fn_span.start,
        end: fn_span.end,
    }
}

fn collect_ast_arguments(
    args_node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
    out: &mut Vec<ExpressionNode>,
) {
    let mut cursor: TreeCursor = args_node.walk();
    let children: Vec<Node> = args_node.children(&mut cursor).collect();
    let mut i = 0usize;
    while i < children.len() {
        let child = children[i];
        if child.is_missing() {
            i += 1;
            continue;
        }
        match child.kind() {
            "'" => {
                let (start_byte, end_byte, raw_value) =
                    consume_quoted_string_span(&children, &mut i, bytes);
                let span = mapper.span(start_byte, end_byte);
                out.push(ExpressionNode::String {
                    value: raw_value.replace("''", "'"),
                    start: span.start,
                    end: span.end,
                });
                i += 1;
            },
            "string" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                let raw = child.utf8_text(bytes).unwrap_or("");
                out.push(ExpressionNode::String {
                    value: raw.replace("''", "'"),
                    start: span.start,
                    end: span.end,
                });
                i += 1;
            },
            "number" => {
                out.push(build_ast_number(&child, bytes, mapper, errors, false));
                i += 1;
            },
            "boolean" => {
                out.push(build_ast_boolean(&child, bytes, mapper));
                i += 1;
            },
            "expression" => {
                out.push(build_ast_expression(&child, bytes, mapper, errors));
                i += 1;
            },
            "ERROR" => {
                let span = mapper.span(child.start_byte(), child.end_byte());
                let text = child.utf8_text(bytes).unwrap_or("").trim();
                out.push(ExpressionNode::Error {
                    message: if text.is_empty() {
                        Some(t!("parser.inspect.expectedExpressionOrArgument").to_string())
                    } else {
                        Some(t!("parser.inspect.unexpectedSyntax", text = text).to_string())
                    },
                    start: span.start,
                    end: span.end,
                });
                i += 1;
            },
            _ => {
                i += 1;
            },
        }
    }
}

fn build_ast_index_value(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
) -> ExpressionNode {
    match node.kind() {
        "number" => build_ast_number(node, bytes, mapper, errors, true),
        "propertyName" => {
            let span = mapper.span(node.start_byte(), node.end_byte());
            let raw = node
                .child_by_field_name("string")
                .and_then(|s| s.utf8_text(bytes).ok())
                .unwrap_or("");
            // Keep raw text verbatim to match runtime lookup in `parser::expressions`.
            ExpressionNode::String {
                value: raw.to_string(),
                start: span.start,
                end: span.end,
            }
        },
        "expression" => build_ast_expression(node, bytes, mapper, errors),
        _ => {
            let span = mapper.span(node.start_byte(), node.end_byte());
            ExpressionNode::Error {
                message: Some(
                    t!("parser.expression.invalidIndexValueKind", kind = node.kind()).to_string(),
                ),
                start: span.start,
                end: span.end,
            }
        },
    }
}

fn build_ast_number(
    node: &Node,
    bytes: &[u8],
    mapper: &OffsetMapper,
    errors: &mut Vec<ParseError>,
    is_index: bool,
) -> ExpressionNode {
    let span = mapper.span(node.start_byte(), node.end_byte());
    if node.is_missing() {
        return ExpressionNode::Error {
            message: Some(t!("parser.inspect.missingToken", token = node.kind()).to_string()),
            start: span.start,
            end: span.end,
        };
    }
    let text = node.utf8_text(bytes).unwrap_or("");
    let parsed_value = if is_index {
        text.parse::<i64>().ok()
    } else {
        text.parse::<i32>().ok().map(i64::from)
    };
    if let Some(value) = parsed_value {
        ExpressionNode::Number {
            value,
            start: span.start,
            end: span.end,
        }
    } else {
        let message = if is_index {
            t!("parser.inspect.invalidIndexInteger", value = text).to_string()
        } else {
            t!("parser.inspect.invalidArgumentInteger", value = text).to_string()
        };
        errors.push(ParseError {
            message: message.clone(),
            code: Some("invalid_number".to_string()),
            start: span.start,
            end: span.end,
        });
        ExpressionNode::Error {
            message: Some(message),
            start: span.start,
            end: span.end,
        }
    }
}

fn build_ast_boolean(node: &Node, bytes: &[u8], mapper: &OffsetMapper) -> ExpressionNode {
    let span = mapper.span(node.start_byte(), node.end_byte());
    let value = node.utf8_text(bytes).unwrap_or("") == "true";
    ExpressionNode::Boolean {
        value,
        start: span.start,
        end: span.end,
    }
}

const fn node_start(node: &ExpressionNode) -> usize {
    match node {
        ExpressionNode::Call { start, .. }
        | ExpressionNode::MemberAccess { start, .. }
        | ExpressionNode::IndexAccess { start, .. }
        | ExpressionNode::String { start, .. }
        | ExpressionNode::Number { start, .. }
        | ExpressionNode::Boolean { start, .. }
        | ExpressionNode::Error { start, .. } => *start,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemas::dsc_repo::{RecognizedSchemaVersion, SchemaForm};

    fn parse(input: &str, include_tokens: bool, include_ast: bool, offset_encoding: OffsetEncoding) -> ExpressionParseResult {
        let mut parser = new_expression_parser().unwrap();
        parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: input.to_string(),
                include_tokens,
                include_ast,
                offset_encoding,
            },
        )
        .unwrap()
    }

    #[test]
    fn non_expressions_and_escaped_literals() {
        for input in ["", "   ", "hello world", "Hello [world]", "[[notFunction()]", "[[hello"] {
            let res = parse(input, true, true, OffsetEncoding::Utf16);
            assert!(!res.is_expression, "expected non-expression for {input:?}");
            assert!(res.valid, "expected valid for {input:?}");
            assert_eq!(res.tokens, Some(vec![]));
            assert_eq!(res.ast, Some(None));
            assert!(res.errors.is_empty());
        }
    }

    #[test]
    fn proposal_wire_example_tokens_match_exactly() {
        let expr = "[reference(resourceId('Microsoft.Windows/Registry', 'reg')).actualState[0]]";
        let res = parse(expr, true, false, OffsetEncoding::Utf16);
        assert!(res.is_expression);
        assert!(res.valid);
        assert!(res.ast.is_none());
        assert!(res.errors.is_empty());
        assert_eq!(
            res.tokens.unwrap(),
            vec![
                ExpressionToken { kind: TokenKind::Bracket, start: 0, end: 1, outer: Some(true), call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Function, start: 1, end: 10, outer: None, call_name: Some("reference".to_string()), arg_index: None },
                ExpressionToken { kind: TokenKind::Paren, start: 10, end: 11, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Function, start: 11, end: 21, outer: None, call_name: Some("resourceId".to_string()), arg_index: None },
                ExpressionToken { kind: TokenKind::Paren, start: 21, end: 22, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::String, start: 22, end: 50, outer: None, call_name: Some("resourceId".to_string()), arg_index: Some(0) },
                ExpressionToken { kind: TokenKind::Comma, start: 50, end: 51, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::String, start: 52, end: 57, outer: None, call_name: Some("resourceId".to_string()), arg_index: Some(1) },
                ExpressionToken { kind: TokenKind::Paren, start: 57, end: 58, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Paren, start: 58, end: 59, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Dot, start: 59, end: 60, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Property, start: 60, end: 71, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Bracket, start: 71, end: 72, outer: Some(false), call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Number, start: 72, end: 73, outer: None, call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Bracket, start: 73, end: 74, outer: Some(false), call_name: None, arg_index: None },
                ExpressionToken { kind: TokenKind::Bracket, start: 74, end: 75, outer: Some(true), call_name: None, arg_index: None },
            ]
        );
    }

    #[test]
    fn all_literal_args_receive_call_name_and_arg_index() {
        let expr = "[myFunc('a', 42, true)]";
        let res = parse(expr, true, false, OffsetEncoding::Utf16);
        let tokens = res.tokens.unwrap();
        assert_eq!(tokens[3], ExpressionToken {
            kind: TokenKind::String,
            start: 8,
            end: 11,
            outer: None,
            call_name: Some("myFunc".to_string()),
            arg_index: Some(0),
        });
        assert_eq!(tokens[5], ExpressionToken {
            kind: TokenKind::Number,
            start: 13,
            end: 15,
            outer: None,
            call_name: Some("myFunc".to_string()),
            arg_index: Some(1),
        });
        assert_eq!(tokens[7], ExpressionToken {
            kind: TokenKind::Boolean,
            start: 17,
            end: 21,
            outer: None,
            call_name: Some("myFunc".to_string()),
            arg_index: Some(2),
        });
    }

    #[test]
    fn namespaced_function_splits_tokens_and_ast_span() {
        let expr = "[user.myFunc('x''y')]";
        let res = parse(expr, true, true, OffsetEncoding::Utf16);
        assert!(res.valid);
        let tokens = res.tokens.unwrap();
        assert_eq!(tokens[1].kind, TokenKind::Namespace);
        assert_eq!(tokens[1].start, 1);
        assert_eq!(tokens[1].end, 5);
        assert_eq!(tokens[2].kind, TokenKind::Dot);
        assert_eq!(tokens[2].start, 5);
        assert_eq!(tokens[2].end, 6);
        assert_eq!(tokens[3].kind, TokenKind::Function);
        assert_eq!(tokens[3].start, 6);
        assert_eq!(tokens[3].end, 12);
        assert_eq!(tokens[3].call_name.as_deref(), Some("user.myFunc"));

        let ast = res.ast.unwrap().unwrap();
        assert_eq!(
            ast,
            ExpressionNode::Call {
                namespace: Some("user".to_string()),
                name: "myFunc".to_string(),
                name_span: Span { start: 6, end: 12 },
                args: vec![ExpressionNode::String {
                    value: "x'y".to_string(),
                    start: 13,
                    end: 19,
                }],
                start: 1,
                end: 20,
            }
        );
    }

    #[test]
    fn utf16_vs_utf8_offsets_handle_emoji_and_multibyte_chars() {
        // '😀' is 4 UTF-8 bytes and 2 UTF-16 code units; 'é' is 2 UTF-8 bytes and 1 UTF-16 code unit.
        let expr = "[concat('é😀', 'z')]";
        let utf16 = parse(expr, true, true, OffsetEncoding::Utf16);
        let utf8 = parse(expr, true, true, OffsetEncoding::Utf8);

        let t16 = utf16.tokens.unwrap();
        let t8 = utf8.tokens.unwrap();
        // 'é😀' = 1 (quote) + 1 ('é') + 2 ('😀') + 1 (quote) = 5 UTF-16 units; 8..13
        assert_eq!((t16[3].start, t16[3].end), (8, 13));
        assert_eq!((t16[5].start, t16[5].end), (15, 18));
        // 'é😀' = 1 (quote) + 2 ('é') + 4 ('😀') + 1 (quote) = 8 UTF-8 bytes; 8..16
        assert_eq!((t8[3].start, t8[3].end), (8, 16));
        assert_eq!((t8[5].start, t8[5].end), (18, 21));
    }

    #[test]
    fn ast_accessors_build_left_associative_tree() {
        let expr = "[createObject('a', 1)['a'].prop[0]]";
        let res = parse(expr, false, true, OffsetEncoding::Utf16);
        assert!(res.tokens.is_none());
        assert!(res.valid);
        let ast = res.ast.unwrap().unwrap();
        assert!(matches!(ast, ExpressionNode::IndexAccess { .. }));
        if let ExpressionNode::IndexAccess { target, index, .. } = ast {
            assert_eq!(*index, ExpressionNode::Number { value: 0, start: 32, end: 33 });
            assert!(matches!(*target, ExpressionNode::MemberAccess { .. }));
            if let ExpressionNode::MemberAccess { member, target: inner, .. } = *target {
                assert_eq!(member, "prop");
                assert!(matches!(*inner, ExpressionNode::IndexAccess { .. }));
                if let ExpressionNode::IndexAccess { index: key, .. } = *inner {
                    assert_eq!(*key, ExpressionNode::String { value: "a".to_string(), start: 22, end: 25 });
                }
            }
        }
    }

    #[test]
    fn error_recovery_preserves_partial_tokens_and_ast() {
        let res = parse("[concat('a', , 'b')]", true, true, OffsetEncoding::Utf16);
        assert!(res.is_expression);
        assert!(!res.valid);
        assert!(!res.errors.is_empty());

        let tokens = res.tokens.unwrap();
        let strings: Vec<&ExpressionToken> = tokens.iter().filter(|t| t.kind == TokenKind::String).collect();
        assert_eq!(strings.len(), 2);
        assert_eq!(strings[0].arg_index, Some(0));
        assert_eq!(strings[1].arg_index, Some(2));

        let unclosed = parse("[functionOne(", true, true, OffsetEncoding::Utf16);
        assert!(unclosed.is_expression);
        assert!(!unclosed.valid);
        assert!(!unclosed.errors.is_empty());
        assert!(unclosed.tokens.unwrap().iter().any(|t| t.kind == TokenKind::Function));

        let trailing_dot = parse("[reference('x').]", true, true, OffsetEncoding::Utf16);
        assert!(trailing_dot.is_expression);
        assert!(!trailing_dot.valid);
        assert!(!trailing_dot.errors.is_empty());
        assert!(matches!(trailing_dot.ast.unwrap().unwrap(), ExpressionNode::MemberAccess { .. }));
    }

    #[test]
    fn integer_overflow_emits_error_node() {
        let res = parse("[add(99999999999999999999999999, 1)]", true, true, OffsetEncoding::Utf16);
        assert!(res.is_expression);
        assert!(!res.valid);
        assert!(res.errors.iter().any(|e| e.code.as_deref() == Some("invalid_number")));
        if let ExpressionNode::Call { args, .. } = res.ast.unwrap().unwrap() {
            assert!(matches!(args[0], ExpressionNode::Error { .. }));
            assert!(matches!(args[1], ExpressionNode::Number { value: 1, .. }));
        } else {
            panic!("expected Call AST node");
        }

        // Overflow inside an ERROR subtree must produce identical diagnostics regardless of includeAst.
        let malformed = "[myFunction(99999999999999999999999999.1)]";
        let without_ast = parse(malformed, false, false, OffsetEncoding::Utf16);
        let with_ast = parse(malformed, false, true, OffsetEncoding::Utf16);
        assert!(!without_ast.valid);
        assert!(without_ast.errors.iter().any(|e| e.code.as_deref() == Some("invalid_number")));
        assert_eq!(without_ast.errors, with_ast.errors);

        // Function argument numbers are i32 while index numbers are i64.
        let arg_i32_overflow = parse("[add(2147483648, 1)]", false, true, OffsetEncoding::Utf16);
        assert!(!arg_i32_overflow.valid);
        assert!(arg_i32_overflow.errors.iter().any(|e| e.code.as_deref() == Some("invalid_number")));
        let arg_i32_without_ast = parse("[add(2147483648, 1)]", false, false, OffsetEncoding::Utf16);
        assert_eq!(arg_i32_overflow.errors, arg_i32_without_ast.errors);

        let idx_i64_valid = parse("[arr()[2147483648]]", false, true, OffsetEncoding::Utf16);
        assert!(idx_i64_valid.valid);
        assert!(idx_i64_valid.errors.is_empty());

        // MISSING number index should not add an extra invalid_number diagnostic under includeAst.
        let missing_index_no_ast = parse("[arr()[]", false, false, OffsetEncoding::Utf16);
        let missing_index_with_ast = parse("[arr()[]", false, true, OffsetEncoding::Utf16);
        assert_eq!(missing_index_no_ast.errors, missing_index_with_ast.errors);
    }

    #[test]
    fn root_error_brackets_track_outer_nesting() {
        let res = parse("[myObject[foo]]", true, false, OffsetEncoding::Utf16);
        assert!(res.is_expression);
        assert!(!res.valid);
        let brackets: Vec<&ExpressionToken> = res
            .tokens
            .as_ref()
            .unwrap()
            .iter()
            .filter(|t| t.kind == TokenKind::Bracket)
            .collect();
        assert_eq!(brackets.len(), 4);
        assert_eq!(brackets[0].outer, Some(true));
        assert_eq!(brackets[1].outer, Some(false));
        assert_eq!(brackets[2].outer, Some(false));
        assert_eq!(brackets[3].outer, Some(true));
    }

    #[test]
    fn quoted_index_key_matches_evaluator_without_unescaping() {
        let res = parse("[variables('obj')['a''b']]", false, true, OffsetEncoding::Utf16);
        assert!(res.valid);
        if let ExpressionNode::IndexAccess { index, .. } = res.ast.unwrap().unwrap() {
            assert_eq!(
                *index,
                ExpressionNode::String {
                    value: "a''b".to_string(),
                    start: 18,
                    end: 24,
                }
            );
        } else {
            panic!("expected IndexAccess AST node");
        }
    }

    #[test]
    fn ast_null_survives_json_round_trip() {
        let res = parse("plain text", true, true, OffsetEncoding::Utf16);
        assert_eq!(res.ast, Some(None));
        let json = serde_json::to_value(&res).unwrap();
        assert!(json.get("ast").is_some_and(serde_json::Value::is_null));

        let round_tripped: ExpressionParseResult = serde_json::from_value(json).unwrap();
        assert_eq!(round_tripped.ast, Some(None));
        let re_serialized = serde_json::to_value(&round_tripped).unwrap();
        assert!(re_serialized.get("ast").is_some_and(serde_json::Value::is_null));

        let omitted_json = serde_json::json!({
            "isExpression": false,
            "valid": true,
            "errors": []
        });
        let omitted: ExpressionParseResult = serde_json::from_value(omitted_json).unwrap();
        assert_eq!(omitted.ast, None);
    }

    #[test]
    fn deep_nesting_and_long_accessor_chains_are_rejected_without_overflow() {
        let mut parser = new_expression_parser().unwrap();

        let nested = format!("[{}1{}]", "f(".repeat(150), ")".repeat(150));
        let nested_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: nested,
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(nested_err.to_string().contains("maximum parse depth"));

        let chain = format!("[x(){}]", ".a".repeat(150));
        let chain_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: chain,
                include_tokens: false,
                include_ast: true,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(chain_err.to_string().contains("maximum parse depth"));

        // Combined call nesting + accessor chains (e.g. 20 nested calls with 10 `.a` accessors each)
        // must also be rejected rather than bypassing the depth check.
        let suffix = format!("){}", ".a".repeat(10));
        let combined = format!("[{}1{}]", "f(".repeat(20), suffix.repeat(20));
        let combined_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: combined,
                include_tokens: false,
                include_ast: true,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(combined_err.to_string().contains("maximum parse depth"));
    }

    #[test]
    fn oversized_inputs_and_call_name_budgets_are_rejected() {
        let mut parser = new_expression_parser().unwrap();

        let long_name = "a".repeat(MAX_FUNCTION_NAME_BYTES + 1);
        let long_name_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: format!("[{long_name}()]"),
                include_tokens: true,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(long_name_err.to_string().contains("Function name exceeds maximum length"));

        let budget_name = "f".repeat(512);
        let many_args = vec!["1"; 2500].join(",");
        let budget_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: format!("[{budget_name}({many_args})]"),
                include_tokens: true,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(budget_err.to_string().contains("call-name metadata budget"));

        let huge_expr = format!("[concat('{}')]", "x".repeat(MAX_EXPRESSION_BYTES + 1));
        let huge_err = parse_expression(
            &mut parser,
            &ExpressionParseParams {
                expression: huge_expr,
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(huge_err.to_string().contains("maximum length"));
    }

    #[test]
    fn batch_size_and_cumulative_budgets_are_enforced() {
        let mut parser = new_expression_parser().unwrap();

        let too_many_err = parse_expression_batch(
            &mut parser,
            &ExpressionParseBatchParams {
                expression: vec!["plain".to_string(); MAX_BATCH_SIZE + 1],
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(too_many_err.to_string().contains("Batch exceeds maximum length"));

        let huge_batch_expr = format!("[concat('{}')]", "x".repeat(4096));
        let too_many_bytes_err = parse_expression_batch(
            &mut parser,
            &ExpressionParseBatchParams {
                expression: vec![huge_batch_expr; 300],
                include_tokens: false,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(too_many_bytes_err.to_string().contains("total input length"));

        // Reproduces the batch amplification vector: each expression fits within per-expression
        // limits (1,024-byte function name + 1,023 numeric args), while 5 expressions exceed
        // MAX_BATCH_CALL_NAME_TOTAL_BYTES (4 MiB).
        let max_name = "f".repeat(MAX_FUNCTION_NAME_BYTES);
        let max_args = vec!["1"; 1023].join(",");
        let amp_expr = format!("[{max_name}({max_args})]");
        let call_name_err = parse_expression_batch(
            &mut parser,
            &ExpressionParseBatchParams {
                expression: vec![amp_expr; 5],
                include_tokens: true,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(call_name_err
            .to_string()
            .contains("cumulative call-name metadata budget"));

        // Many tiny expressions within MAX_BATCH_SIZE and MAX_BATCH_EXPRESSION_BYTES whose cumulative
        // CST node count exceeds MAX_BATCH_TOKENS.
        let dense_args = vec!["1"; 500].join(",");
        let dense_expr = format!("[f({dense_args})]");
        let token_budget_err = parse_expression_batch(
            &mut parser,
            &ExpressionParseBatchParams {
                expression: vec![dense_expr; 100],
                include_tokens: true,
                include_ast: false,
                offset_encoding: OffsetEncoding::Utf16,
            },
        )
        .unwrap_err();
        assert!(token_budget_err
            .to_string()
            .contains("cumulative token budget"));
    }

    #[test]
    fn schema_generation_matches_expected_uris() {
        let params_schema = ExpressionParseParams::generate_exportable_schema(
            RecognizedSchemaVersion::VNext,
            SchemaForm::Bundled,
        );
        assert_eq!(
            params_schema.as_object().and_then(|o| o.get("$id")).and_then(|v| v.as_str()),
            Some("https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/vNext/bundled/server/expression/parse.params.json")
        );

        let batch_params_schema = ExpressionParseBatchParams::generate_exportable_schema(
            RecognizedSchemaVersion::VNext,
            SchemaForm::Bundled,
        );
        assert_eq!(
            batch_params_schema.as_object().and_then(|o| o.get("$id")).and_then(|v| v.as_str()),
            Some("https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/vNext/bundled/server/expression/parseBatch.params.json")
        );

        let result_schema = ExpressionParseResult::generate_exportable_schema(
            RecognizedSchemaVersion::VNext,
            SchemaForm::Bundled,
        );
        assert_eq!(
            result_schema.as_object().and_then(|o| o.get("$id")).and_then(|v| v.as_str()),
            Some("https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/vNext/bundled/server/expression/parse.result.json")
        );

        let batch_result_schema = ExpressionParseBatchResult::generate_exportable_schema(
            RecognizedSchemaVersion::VNext,
            SchemaForm::Bundled,
        );
        assert_eq!(
            batch_result_schema.as_object().and_then(|o| o.get("$id")).and_then(|v| v.as_str()),
            Some("https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/vNext/bundled/server/expression/parseBatch.result.json")
        );

        let params_validator = jsonschema::validator_for(params_schema.as_value()).unwrap();
        let valid_params = serde_json::json!({
            "expression": "[reference(resourceId('Microsoft.Windows/Registry', 'reg')).actualState[0]]",
            "includeTokens": true,
            "includeAst": false,
            "offsetEncoding": "utf16"
        });
        assert!(params_validator.is_valid(&valid_params));

        let batch_params_validator = jsonschema::validator_for(batch_params_schema.as_value()).unwrap();
        assert!(batch_params_validator.is_valid(&serde_json::json!({
            "expression": ["plain", "[add(1, 2)]"]
        })));

        let result_validator = jsonschema::validator_for(result_schema.as_value()).unwrap();
        let parsed = parse(
            "[reference(resourceId('Microsoft.Windows/Registry', 'reg')).actualState[0]]",
            true,
            true,
            OffsetEncoding::Utf16,
        );
        let parsed_json = serde_json::to_value(&parsed).unwrap();
        assert!(result_validator.is_valid(&parsed_json));

        let batch_result_validator = jsonschema::validator_for(batch_result_schema.as_value()).unwrap();
        let batch_parsed = serde_json::to_value(&ExpressionParseBatchResult {
            results: vec![parsed],
        })
        .unwrap();
        assert!(batch_result_validator.is_valid(&batch_parsed));
    }
}
