// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::server::mcp_server::McpServer;
use rmcp::{
    ErrorData as McpError,
    ServiceExt,
    transport::stdio,
};
use rust_i18n::t;

pub mod invalidate_dsc_discovery_cache;
pub mod invoke_dsc_action;
pub mod invoke_dsc_config;
pub mod invoke_dsc_expression;
pub mod invoke_dsc_function;
pub mod invoke_dsc_resource;
pub mod list_dsc_actions;
pub mod list_dsc_functions;
pub mod list_dsc_resources;
pub mod mcp_server;
pub mod parse_dsc_expression;
pub mod show_dsc_action;
pub mod show_dsc_resource;
pub mod show_dsc_schema;
pub mod query_config;

/// This function initializes and starts the MCP server, handling any errors that may occur.
///
/// # Errors
///
/// This function will return an error if the MCP server fails to start.
pub async fn start_server_async() -> Result<(), McpError> {
    // Initialize the MCP server
    let server = McpServer::new();

    // Try to create the service with proper error handling
    let service = server.serve(stdio()).await
        .map_err(|err|  McpError::internal_error(t!("server.mod.failedToInitialize", error = err.to_string()), None))?;

    // Wait for the service to complete with proper error handling
    service.waiting().await
        .map_err(|err| McpError::internal_error(t!("server.mod.serverWaitFailed", error = err.to_string()), None))?;

    tracing::info!("{}", t!("server.mod.serverStopped"));
    Ok(())
}

/// Synchronous wrapper to start the MCP server
///
/// # Errors
///
/// This function will return an error if the MCP server fails to start or if the tokio runtime cannot be created.
pub fn start_server() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let rt = tokio::runtime::Runtime::new()
        .map_err(|e| McpError::internal_error(t!("server.mod.failedToCreateRuntime", error = e.to_string()), None))?;

    rt.block_on(start_server_async())
        .map_err(|e| McpError::internal_error(t!("server.mod.failedToStart", error = e.to_string()), None))?;
    Ok(())
}
