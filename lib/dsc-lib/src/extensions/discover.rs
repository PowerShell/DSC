// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    discovery::command_discovery::{
        DSC_ACTION_EXTENSIONS,
        DSC_ADAPTED_RESOURCE_EXTENSIONS,
        DSC_EXTENSION_EXTENSIONS,
        DSC_MANIFEST_LIST_EXTENSIONS,
        DSC_RESOURCE_EXTENSIONS,
        DSC_CONFIG_RESOURCE_EXTENSIONS,
        ImportedManifest,
        load_discovery_manifest,
        load_manifest_content_with_cache,
        load_registry_resource_manifest
    },
    discovery::cache::ManifestCache,
    dscerror::DscError,
    configure::context::Context,
    dscresources::{
        command_resource::invoke_command,
        dscresource::{DscResource, ResourceCapability},
        resource_manifest::Kind,
    },
    extensions::{
        dscextension::{
            Capability,
            DscExtension,
        },
        extension_manifest::ExtensionManifest,
        jsonrpc::ExtensionMethod,
    },
    schemas::dsc_repo::DscRepoSchema,
    types::{FullyQualifiedTypeName, ResourceVersion},
};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tracing::{info, trace, warn};

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "manifest.discover", folder_path = "extension")]
#[schemars(
    transform = DiscoverMethod::transform_export_schema_uris,
    transform = DiscoverMethod::transform_schema_docs
)]
pub struct DiscoverMethod {
    /// Whether discovery uses the network. Network discovery runs after local discovery.
    #[serde(default)]
    pub network: bool,
    #[serde(flatten)]
    pub method: ExtensionMethod<DiscoverCommand>,
}

impl<'de> Deserialize<'de> for DiscoverMethod {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(deserializer)?;
        let network = value.as_object_mut().and_then(|object| object.remove("network"))
            .map(serde_json::from_value).transpose().map_err(serde::de::Error::custom)?
            .unwrap_or(false);
        let method = serde_json::from_value(value).map_err(serde::de::Error::custom)?;
        Ok(Self { network, method })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct DiscoverCommand {
    /// The command to run to get the state of the resource.
    pub executable: String,
    /// The arguments to pass to the command to perform a Get.
    pub args: Option<Vec<DiscoverArgKind>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline)]
pub enum ManifestKind {
    /// The path to the resource manifest, must be absolute.
    ManifestPath(PathBuf),
    /// The content of the resource manifest.
    ManifestContent(Value),
    /// Listing metadata for an uninstalled resource in a remote registry.
    ResourceMetadata(ResourceMetadata),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(inline)]
pub struct ResourceMetadata {
    #[serde(rename = "type")]
    pub type_name: FullyQualifiedTypeName,
    pub version: ResourceVersion,
    pub kind: Kind,
    pub capabilities: Vec<ResourceCapability>,
    pub require_adapter: Option<FullyQualifiedTypeName>,
    pub description: Option<String>,
    pub author: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[dsc_repo_schema(base_name = "discover", folder_path = "extension/stdout")]
#[schemars(
    transform = DiscoverResult::transform_export_schema_uris,
    transform = DiscoverResult::transform_schema_docs
)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverResult {
    #[serde(flatten)]
    pub path_or_content: ManifestKind,
    /// The registry friendly name for remotely discovered resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    /// The extension that installs this remote resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer: Option<FullyQualifiedTypeName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
pub enum DiscoverArgKind {
    String(String),
    FileExtensions {
        /// The argument that accepts the extensions list.  The extensions list will be passed as a comma separated list of extensions.
        #[serde(rename = "extensionsArg")]
        extensions_arg: String,
        /// Whether to include quotes around the extensions list.  If true, the extensions list will be passed as a quoted string.
        #[serde(rename = "includeQuotes", default)]
        include_quotes: bool,
    },
}

impl DscExtension {
    pub(crate) fn is_installed_cache_provider(&self) -> bool {
        self.type_name.to_string().eq_ignore_ascii_case("Microsoft.DSC.Cache/Discover")
    }

    /// Perform discovery of resources and actions using the extension.
    ///
    /// # Returns
    ///
    /// A result containing a vector of discovered resource and action manifests or an error.
    ///
    /// # Errors
    ///
    /// This function will return an error if the discovery fails.
    pub fn discover(&self) -> Result<Vec<ImportedManifest>, DscError> {
        let mut manifest_cache = None;
        let resources = self.discover_with_context(&Context::new(), &mut manifest_cache)?;
        if let Some(Some(cache)) = manifest_cache {
            cache.finish();
        }
        Ok(resources)
    }

    pub(crate) fn discover_with_context(
        &self, context: &Context, manifest_cache: &mut Option<Option<ManifestCache>>,
    ) -> Result<Vec<ImportedManifest>, DscError> {
        let mut resources: Vec<ImportedManifest> = Vec::new();

        if self.capabilities.contains(&Capability::Discover) {
            let extension = match serde_json::from_value::<ExtensionManifest>(self.manifest.clone()) {
                Ok(manifest) => manifest,
                Err(err) => {
                    return Err(DscError::Manifest(self.type_name.to_string(), err));
                }
            };
            let Some(discover) = extension.discover else {
                return Err(DscError::UnsupportedCapability(self.type_name.to_string(), Capability::Discover.to_string()));
            };
            if let Some(deprecation_message) = extension.deprecation_message.as_ref() {
                warn!("{}", t!("extensions.dscextension.deprecationMessage", extension = self.type_name, message = deprecation_message));
            }
            let stdout = match discover.method {
                ExtensionMethod::Command(discover) => {
                    let args = process_discover_args(discover.args.as_ref())?;
                    let (_, stdout, _) = invoke_command(
                        &discover.executable, args, None, Some(&self.directory),
                        Some(crate::settings::global::inherited_resource_environment()?), extension.exit_codes.as_ref()
                    )?;
                    stdout
                },
                ExtensionMethod::JsonRpc { jsonrpc } => {
                    let params = serde_json::json!({
                        "operation": "discover",
                        "extensions": recognized_extensions(),
                    });
                    let value = crate::dscresources::jsonrpc::invoke_extension(
                        self, &jsonrpc, "discover", params, context, None
                    )?;
                    let results: Vec<Value> = serde_json::from_value(value)?;
                    let lines: Result<Vec<_>, _> = results.iter().map(serde_json::to_string).collect();
                    lines?.join("\n")
                },
            };
            if stdout.is_empty() {
                info!("{}", t!("extensions.dscextension.discoverNoResults", extension = self.type_name));
            } else {
                let lookup_cache = Arc::default();
                for line in stdout.lines() {
                    trace!("{}", t!("extensions.dscextension.extensionReturned", extension = self.type_name));
                    let discover_result: DiscoverResult = match serde_json::from_str(line) {
                        Ok(result) => result,
                        Err(_) => {
                            warn!("{}", t!("extensions.dscextension.failedLoadManifest", extension = self.type_name, err = t!("discovery.commandDiscovery.invalidManifestContent")));
                            continue;
                        }
                    };
                    match discover_result.path_or_content {
                        ManifestKind::ResourceMetadata(metadata) => {
                            let Some(registry) = discover_result.registry.filter(|registry|
                                !registry.trim().is_empty() && !registry.eq_ignore_ascii_case("local")) else {
                                warn!("{}", t!("extensions.dscextension.metadataRequiresRegistry"));
                                continue;
                            };
                            let mut resource = DscResource::new();
                            resource.type_name = metadata.type_name;
                            resource.version = metadata.version;
                            resource.kind = metadata.kind;
                            resource.capabilities = metadata.capabilities;
                            resource.require_adapter = metadata.require_adapter;
                            resource.description = metadata.description;
                            resource.author = metadata.author;
                            resource.registry = Some(registry);
                            resource.installer = discover_result.installer.clone();
                            resource.install_context = discover_result.install_context;
                            resource.implemented_as = None;
                            resources.push(ImportedManifest::Resource(resource));
                        }
                        ManifestKind::ManifestContent(manifest_value) => {
                            let imported_manifests = if let Some(registry) = discover_result.registry.as_deref()
                                && registry != "local" {
                                match load_registry_resource_manifest(&manifest_value) {
                                    Ok(resource) => vec![ImportedManifest::Resource(resource)],
                                    Err(_) => {
                                        warn!("{}", t!("extensions.dscextension.invalidRegistryManifest", registry = registry, err = t!("discovery.commandDiscovery.invalidManifestContent")));
                                        continue;
                                    }
                                }
                            } else {
                                match load_manifest_content_with_cache(&manifest_value, Some(&lookup_cache)) {
                                    Ok(manifests) => manifests,
                                    Err(err) => {
                                        warn!("{}", t!("extensions.dscextension.failedLoadManifest", extension = self.type_name, err = err));
                                        continue;
                                    }
                                }
                            };
                            info!("{}", t!("extensions.dscextension.manifestImported", extension = self.type_name));
                            for mut imported_manifest in imported_manifests {
                                if let ImportedManifest::Resource(resource) = &mut imported_manifest
                                    && let Some(registry) = &discover_result.registry {
                                    resource.registry = Some(registry.clone());
                                    resource.installer = discover_result.installer.clone();
                                    if registry != "local" {
                                        resource.install_context.clone_from(&discover_result.install_context);
                                    }
                                }
                                if matches!(imported_manifest, ImportedManifest::Resource(_) | ImportedManifest::Action(_)) {
                                    resources.push(imported_manifest);
                                }
                            }
                        }
                        ManifestKind::ManifestPath(manifest_path) => {
                            if let Some(registry) = discover_result.registry.as_deref()
                                && registry != "local" {
                                warn!("{}", t!("extensions.dscextension.registryManifestPath", registry = registry));
                                continue;
                            }
                            if !manifest_path.is_absolute() {
                                return Err(DscError::Extension(t!("extensions.dscextension.discoverNotAbsolutePath", extension = self.type_name.clone(), path = manifest_path.display()).to_string()));
                            }
                            // Currently we don't support extensions discovering other extensions
                            let cache = if discover.network || self.is_installed_cache_provider() {
                                None
                            } else {
                                manifest_cache.get_or_insert_with(ManifestCache::for_discovery).as_mut()
                            };
                            let manifests = match load_discovery_manifest(&manifest_path, Some(&lookup_cache), cache) {
                                Ok(manifests) => manifests,
                                Err(err) => {
                                    info!("{}", t!("extensions.dscextension.failedLoadManifest", extension = self.type_name, err = err));
                                    continue;
                                }
                            };
                            for mut imported_manifest in manifests {
                                if let ImportedManifest::Resource(resource) = &mut imported_manifest
                                    && let Some(registry) = &discover_result.registry {
                                    resource.registry = Some(registry.clone());
                                }
                                if matches!(imported_manifest, ImportedManifest::Resource(_) | ImportedManifest::Action(_)) {
                                    resources.push(imported_manifest);
                                }
                            }
                        }
                    }
                }
            }

            Ok(resources)
        } else {
            Err(DscError::UnsupportedCapability(
                self.type_name.to_string(),
                Capability::Discover.to_string()
            ))
        }
    }
}

fn process_discover_args(args: Option<&Vec<DiscoverArgKind>>) -> Result<Option<Vec<String>>, DscError> {
    let Some(arg_values) = args else {
        return Ok(None);
    };

    let mut processed_args = Vec::<String>::new();
    for arg in arg_values {
        match arg {
            DiscoverArgKind::String(s) => {
                processed_args.push(s.clone());
            }
            DiscoverArgKind::FileExtensions { extensions_arg, include_quotes } => {
                processed_args.push(extensions_arg.clone());
                let extensions_arg_value = recognized_extensions().join(",");
                if *include_quotes {
                    processed_args.push(format!("\"{}\"", extensions_arg_value));
                } else {
                    processed_args.push(extensions_arg_value);
                }

            }
        }
    }

    Ok(Some(processed_args))
}

fn recognized_extensions() -> Vec<String> {
    DSC_ACTION_EXTENSIONS.iter()
        .chain(DSC_ADAPTED_RESOURCE_EXTENSIONS.iter())
        .chain(DSC_EXTENSION_EXTENSIONS.iter())
        .chain(DSC_MANIFEST_LIST_EXTENSIONS.iter())
        .chain(DSC_RESOURCE_EXTENSIONS.iter())
        .chain(DSC_CONFIG_RESOURCE_EXTENSIONS.iter())
        .map(|extension| (*extension).to_string()).collect()
}
