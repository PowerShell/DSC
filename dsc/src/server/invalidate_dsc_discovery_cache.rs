// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::server::mcp_server::McpServer;
use dsc_lib::discovery::cache::{Invalidation, invalidate};
use rmcp::{ErrorData as McpError, Json, handler::server::wrapper::Parameters, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::task;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvalidateDiscoveryCacheRequest {
    #[schemars(
        description = "Manifest or directory to invalidate. Omit to invalidate all discovery metadata."
    )]
    pub path: Option<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct InvalidateDiscoveryCacheResponse {
    pub invalidated: bool,
}

#[tool_router(router = invalidate_dsc_discovery_cache_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Invalidate DSC discovery metadata without removing installed resources or clearing extension-owned caches",
        annotations(
            title = "Invalidate the DSC discovery cache",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false,
        )
    )]
    pub async fn invalidate_dsc_discovery_cache(
        &self,
        Parameters(InvalidateDiscoveryCacheRequest { path }): Parameters<
            InvalidateDiscoveryCacheRequest,
        >,
    ) -> Result<Json<InvalidateDiscoveryCacheResponse>, McpError> {
        task::spawn_blocking(move || {
            invalidate(
                path.as_deref()
                    .map_or(Invalidation::All, Invalidation::Path),
            )
        })
        .await
        .map_err(|error| McpError::internal_error(error.to_string(), None))?
        .map_err(|error| McpError::internal_error(error.to_string(), None))?;
        Ok(Json(InvalidateDiscoveryCacheResponse { invalidated: true }))
    }
}
