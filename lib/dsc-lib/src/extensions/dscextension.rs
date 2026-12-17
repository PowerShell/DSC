// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::extensions::import::ImportMethod;
use crate::schemas::{dsc_repo::DscRepoSchema, transforms::idiomaticize_string_enum};
use crate::types::{FullyQualifiedTypeName, SemanticVersion};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use schemars::JsonSchema;
use std::fmt::Display;
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "list", folder_path = "outputs/extension")]
#[schemars(
    transform = DscExtension::transform_export_schema_uris,
    transform = DscExtension::transform_schema_docs
)]
pub struct DscExtension {
    /// The namespaced name of the extension.
    #[serde(rename="type")]
    pub type_name: FullyQualifiedTypeName,
    /// The version of the extension.
    pub version: SemanticVersion,
    /// The capabilities of the extension.
    pub capabilities: Vec<Capability>,
    /// The import specifics.
    pub import: Option<ImportMethod>,
    /// The file path to the extension.
    pub path: Option<PathBuf>,
    /// An optional message indicating the extension is deprecated.  If provided, the message will be shown when the extension is used.
    pub deprecation_message: Option<String>,
    /// The description of the extension.
    pub description: Option<String>,
    /// The directory path to the extension.
    pub directory: PathBuf,
    /// The author of the extension.
    pub author: Option<String>,
    /// The manifest of the extension.
    pub manifest: Value,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = Capability::transform_export_schema_uris,
    transform = Capability::transform_schema_docs,
)]
#[dsc_repo_schema(base_name = "extensionCapabilities", folder_path = "definitions")]
pub enum Capability {
    /// The extension aids in discovering resources.
    Discover,
    /// The extension installs artifacts into the user cache.
    Install,
    /// The extension aids in retrieving secrets.
    Secret,
    /// The extension imports configuration from a different format.
    Import,
}

impl Display for Capability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Capability::Discover => write!(f, "Discover"),
            Capability::Install => write!(f, "Install"),
            Capability::Secret => write!(f, "Secret"),
            Capability::Import => write!(f, "Import"),
        }
    }
}

impl DscExtension {
    #[must_use]
    pub fn new() -> Self {
        Self {
            type_name: FullyQualifiedTypeName::default(),
            version: SemanticVersion::default(),
            capabilities: Vec::new(),
            import: None,
            deprecation_message: None,
            description: None,
            path: None,
            directory: PathBuf::new(),
            author: None,
            manifest: Value::Null,
        }
    }
}

impl Default for DscExtension {
    fn default() -> Self {
        DscExtension::new()
    }
}
