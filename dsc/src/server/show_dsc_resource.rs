// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::server::mcp_server::McpServer;
use dsc_lib::{DscManager, discovery::discovery_trait::DiscoveryFilter, dscresources::{dscresource::ResourceCapability, resource_manifest::Kind}, types::{FullyQualifiedTypeName, ResourceVersion}, configure::context::Context, progress::ProgressFormat};
use rmcp::{ErrorData as McpError, Json, tool, tool_router, handler::server::wrapper::Parameters};
use rust_i18n::t;
use schemars::{JsonSchema, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task;

fn nullable_json_object_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    json_schema!({"oneOf": [{"type": "null"}, {"type": "object"}]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn jsonrpc_resource_without_schema_can_be_shown() {
        let Json(resource) = McpServer::new().show_dsc_resource(Parameters(ShowResourceRequest {
            r#type: "Test/JsonRpcValidate".parse().unwrap(),
        })).await.unwrap();
        assert!(resource.schema.is_none());
        assert!(resource.capabilities.contains(&ResourceCapability::Get));
    }
}

#[derive(Serialize, JsonSchema)]
pub struct DscResource {
    /// The namespaced name of the resource.
    pub r#type: FullyQualifiedTypeName,
    /// The kind of resource.
    pub kind: Kind,
    /// The version of the resource.
    pub version: ResourceVersion,
    /// The capabilities of the resource.
    pub capabilities: Vec<ResourceCapability>,
    /// The description of the resource.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The author of the resource.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "nullable_json_object_schema")]
    pub schema: Option<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ShowResourceRequest {
    #[schemars(description = "The type name of the resource to get detailed information.")]
    pub r#type: FullyQualifiedTypeName,
}

#[tool_router(router = show_dsc_resource_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Get detailed information including the schema for a specific DSC resource",
        annotations(
            title = "Get detailed information including the schema for a specific DSC resource",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true,
        )
    )]
    pub async fn show_dsc_resource(&self, Parameters(ShowResourceRequest { r#type }): Parameters<ShowResourceRequest>) -> Result<Json<DscResource>, McpError> {
        let result = task::spawn_blocking(move || {
            let mut dsc = DscManager::new();
            let filter = DiscoveryFilter::new(&r#type, None, None);
            let resource = match dsc.find_resource_for_schema(&filter, ProgressFormat::None)
                .map_err(|error| McpError::internal_error(error.to_string(), None))? {
                Some(resource) => Some(resource),
                None => dsc.find_resource_metadata(&filter)
                    .map_err(|error| McpError::internal_error(error.to_string(), None))?,
            };
            let Some(resource) = resource else {
                return Err(McpError::invalid_params(t!("server.show_dsc_resource.resourceNotFound", type_name = r#type), None))
            };

            let context = Context::new();
            let schema = match context.complete_resource_operation(resource.schema(&context)) {
                Ok(schema_str) => serde_json::from_str(&schema_str).ok(),
                Err(dsc_lib::dscerror::DscError::SchemaNotAvailable(_)) => None,
                Err(err) if resource.as_dsc_resource().and_then(|resource| resource.manifest.as_ref()).is_some_and(|manifest| manifest.jsonrpc.is_some()) =>
                    return Err(McpError::internal_error(err.to_string(), None)),
                Err(_) => None,
            };

            let Some(resource) = resource.as_dsc_resource() else {
                return Err(McpError::invalid_params(t!("server.show_dsc_resource.resourceNotSupported", type_name = r#type), None));
            };

            Ok(DscResource {
                r#type: resource.type_name.clone(),
                kind: resource.kind.clone(),
                version: resource.version.clone(),
                capabilities: resource.capabilities.clone(),
                description: resource.description.clone(),
                author: resource.author.clone(),
                schema,
            })
        }).await.map_err(|e| McpError::internal_error(e.to_string(), None))??;

        Ok(Json(result))
    }
}
