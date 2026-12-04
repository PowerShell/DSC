// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::parser::inspect::ExpressionParser;
use rmcp::{
    ErrorData as McpError,
    handler::server::tool::ToolRouter,
    model::{
        CustomRequest,
        CustomResult,
        ErrorCode,
        InitializeRequestParams,
        InitializeResult,
        ServerCapabilities,
        ServerConfig,
    },
    service::{RequestContext, RoleServer},
    ServerHandler,
    tool_handler,
};
use rust_i18n::t;

use crate::server::parse_dsc_expression::{
    METHOD_EXPRESSION_PARSE,
    METHOD_EXPRESSION_PARSE_BATCH,
    handle_expression_parse,
    handle_expression_parse_batch,
};

#[derive(Debug, Clone)]
pub struct McpServer {
    tool_router: ToolRouter<Self>
}

impl McpServer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            tool_router:
                Self::invoke_dsc_config_router()
                + Self::invoke_dsc_action_router()
                + Self::invoke_dsc_expression_router()
                + Self::invoke_dsc_function_router()
                + Self::invoke_dsc_resource_router()
                + Self::list_dsc_actions_router()
                + Self::list_dsc_functions_router()
                + Self::list_dsc_resources_router()
                + Self::query_dsc_config_router()
                + Self::show_dsc_action_router()
                + Self::show_dsc_resource_router()
                + Self::show_dsc_schema_router()
        }
    }
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .build()
        );
        info.instructions = Some(t!("server.mod.instructions").to_string());
        info
    }

    async fn initialize(&self, _request: InitializeRequestParams, _context: RequestContext<RoleServer>) -> Result<InitializeResult, McpError> {
        Ok(self.get_info())
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, McpError> {
        let CustomRequest { method, params, .. } = request;
        match method.as_str() {
            METHOD_EXPRESSION_PARSE => {
                let mut parser = ExpressionParser::new().map_err(|e| {
                    McpError::internal_error(
                        t!("server.parse_dsc_expression.parserInitializationFailed", error = e.to_string()).to_string(),
                        None,
                    )
                })?;
                handle_expression_parse(&mut parser, params).map(CustomResult::new)
            },
            METHOD_EXPRESSION_PARSE_BATCH => {
                let mut parser = ExpressionParser::new().map_err(|e| {
                    McpError::internal_error(
                        t!("server.parse_dsc_expression.parserInitializationFailed", error = e.to_string()).to_string(),
                        None,
                    )
                })?;
                handle_expression_parse_batch(&mut parser, params).map(CustomResult::new)
            },
            _ => Err(McpError::new(ErrorCode::METHOD_NOT_FOUND, method, None)),
        }
    }
}
