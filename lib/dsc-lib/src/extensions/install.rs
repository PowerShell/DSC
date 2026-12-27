// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::path::{Path, PathBuf};

use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::{
    configure::context::Context,
    discovery::command_discovery::{ImportedManifest, load_manifest},
    dscerror::DscError,
    dscresources::{command_resource::invoke_command, dscresource::DscResource},
    extensions::{
        dscextension::{Capability, DscExtension},
        extension_manifest::ExtensionManifest,
        jsonrpc::ExtensionMethod,
    },
    schemas::dsc_repo::DscRepoSchema,
    types::{FullyQualifiedTypeName, ResourceVersion},
};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "manifest.install", folder_path = "extension")]
#[schemars(
    transform = Self::transform_export_schema_uris,
    transform = Self::transform_schema_docs
)]
pub struct InstallMethod {
    #[schemars(length(min = 1))]
    pub executable: String,
    /// Define exactly one inputArg and one cacheArg.
    #[schemars(extend("allOf" = [
        {
            "contains": { "type": "object", "required": ["inputArg"] },
            "minContains": 1,
            "maxContains": 1
        },
        {
            "contains": { "type": "object", "required": ["cacheArg"] },
            "minContains": 1,
            "maxContains": 1
        }
    ]))]
    pub args: Vec<InstallArgKind>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
#[schemars(inline)]
pub enum InstallArgKind {
    String(String),
    Input {
        #[serde(rename = "inputArg")]
        input_arg: String,
    },
    Cache {
        #[serde(rename = "cacheArg")]
        cache_arg: String,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "install", folder_path = "extension/input")]
#[schemars(
    transform = Self::transform_export_schema_uris,
    transform = Self::transform_schema_docs
)]
pub struct InstallRequest {
    #[serde(rename = "type")]
    pub type_name: FullyQualifiedTypeName,
    pub version: ResourceVersion,
    /// The registered registry's friendly name, not a credential or arbitrary URL.
    pub registry: String,
    #[serde(rename = "installContext", default, skip_serializing_if = "Option::is_none")]
    pub install_context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "install", folder_path = "extension/stdout")]
#[schemars(
    transform = Self::transform_export_schema_uris,
    transform = Self::transform_schema_docs
)]
pub struct InstallResult {
    pub manifest_path: PathBuf,
}

impl InstallMethod {
    pub(crate) fn validate(&self) -> Result<(), DscError> {
        if self.executable.is_empty()
            || self.args.iter().filter(|arg| matches!(arg, InstallArgKind::Input { .. })).count() != 1
            || self.args.iter().filter(|arg| matches!(arg, InstallArgKind::Cache { .. })).count() != 1
        {
            return Err(DscError::Extension(t!("extensions.install.invalidArgs").to_string()));
        }
        Ok(())
    }

    fn command_args(&self, request: &InstallRequest, cache: &Path) -> Result<Vec<String>, DscError> {
        self.validate()?;
        let input = serde_json::to_string(request)?;
        let mut args = Vec::new();
        for arg in &self.args {
            let (flag, value) = match arg {
                InstallArgKind::String(value) => {
                    args.push(value.clone());
                    continue;
                },
                InstallArgKind::Input { input_arg } => (input_arg, input.clone()),
                InstallArgKind::Cache { cache_arg } => (cache_arg, cache.to_string_lossy().into_owned()),
            };
            if !flag.is_empty() {
                args.push(flag.clone());
            }
            args.push(value);
        }
        Ok(args)
    }
}

/// Return the per-user artifact cache defined by the registry RFC.
///
/// # Errors
///
/// Returns an error when the user's application data or home path is missing or relative.
pub fn cache_root() -> Result<PathBuf, DscError> {
    crate::cache::root()
}

impl DscExtension {
    /// Install a resource and load its manifest from the user cache.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported operation, failed installation, or a result outside
    /// the cache or with a different resource identity.
    pub fn install(&self, request: &InstallRequest, context: &Context) -> Result<DscResource, DscError> {
        if !self.capabilities.contains(&Capability::Install) {
            return Err(DscError::UnsupportedCapability(self.type_name.to_string(), Capability::Install.to_string()));
        }
        let manifest: ExtensionManifest = serde_json::from_value(self.manifest.clone())?;
        let method = manifest.install.ok_or_else(|| DscError::UnsupportedCapability(
            self.type_name.to_string(), Capability::Install.to_string()
        ))?;
        if let Some(message) = manifest.deprecation_message {
            warn!("{}", t!("extensions.dscextension.deprecationMessage", extension = self.type_name, message = message));
        }
        let cache = cache_root()?;
        let _cache_lease = crate::cache::begin_install()?;
        let result: InstallResult = match method {
            ExtensionMethod::Command(command) => {
                let args = command.command_args(request, &cache)?;
                let (_, stdout, _) = invoke_command(&command.executable, Some(args), None,
                    Some(&self.directory), None, manifest.exit_codes.as_ref())?;
                serde_json::from_str(&stdout)?
            },
            ExtensionMethod::JsonRpc { jsonrpc } => {
                let value = crate::dscresources::jsonrpc::invoke_extension(self, &jsonrpc, "install",
                    serde_json::json!({"operation": "install", "input": request, "cache": cache}),
                    context, None)?;
                serde_json::from_value(value)?
            },
        };
        let mut resource = load_installed_resource(&result, request, &cache)?;
        resource.cache_lease = crate::cache::use_resource(resource.cache_path())?.map(std::sync::Arc::new);
        Ok(resource)
    }
}

fn load_installed_resource(result: &InstallResult, request: &InstallRequest, cache: &Path) -> Result<DscResource, DscError> {
    let invalid = || DscError::Extension(t!("extensions.install.invalidResult", resource = request.type_name).to_string());
    if !result.manifest_path.is_absolute() || !result.manifest_path.starts_with(cache.join("resource")) {
        return Err(invalid());
    }
    let _lease = crate::cache::lease_resource_at(cache, &result.manifest_path, false)?.ok_or_else(invalid)?;
    let root = cache.join("resource").canonicalize()?;
    let path = result.manifest_path.canonicalize()?;
    let relative = path.strip_prefix(&root).map_err(|_| invalid())?;
    let parts: Vec<_> = relative.components().collect();
    let (namespace, name) = request.type_name.split_once('/').ok_or_else(invalid)?;
    if parts.len() != 5
        || !parts[1].as_os_str().to_string_lossy().eq_ignore_ascii_case(namespace)
        || !parts[2].as_os_str().to_string_lossy().eq_ignore_ascii_case(name)
        || parts[3].as_os_str() != request.version.to_string().as_str() {
        return Err(invalid());
    }
    for manifest in load_manifest(&result.manifest_path)? {
        if let ImportedManifest::Resource(mut resource) = manifest
            && resource.type_name == request.type_name && resource.version == request.version {
            resource.registry = Some(request.registry.clone());
            resource.cache_manifest = Some(result.manifest_path.clone());
            return Ok(resource);
        }
    }
    Err(invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn install_arguments_require_both_dynamic_inputs_once() {
        for args in [
            json!([]), json!([{"inputArg":"-i"}]), json!([{"cacheArg":"-c"}]),
            json!([{"inputArg":"-i"}, {"cacheArg":"-c"}, {"cacheArg":"-c"}]),
        ] {
            let method: InstallMethod = serde_json::from_value(json!({"executable":"test", "args":args})).unwrap();
            assert!(method.validate().is_err());
        }
        let method: InstallMethod = serde_json::from_value(json!({
            "executable":"test", "args":["install", {"inputArg":""}, {"cacheArg":"--cache"}]
        })).unwrap();
        let request = InstallRequest {
            type_name: "Test/Resource".parse().unwrap(),
            version: "1.0.0".parse().unwrap(), registry: "test".into(),
            install_context: Some("repository@sha256:example".into()),
        };
        let args = method.command_args(&request, Path::new("cache with spaces")).unwrap();
        assert_eq!(args, vec!["install", &serde_json::to_string(&request).unwrap(), "--cache", "cache with spaces"]);
        let input: Value = serde_json::from_str(&args[1]).unwrap();
        assert_eq!(input["installContext"], "repository@sha256:example");
        let unpinned = InstallRequest { install_context: None, ..request };
        assert_eq!(serde_json::to_value(unpinned).unwrap(), json!({
            "type": "Test/Resource", "version": "1.0.0", "registry": "test"
        }));
        assert!(serde_json::from_value::<InstallArgKind>(json!({"cacheArg":"-c","unknown":true})).is_err());
    }

    #[test]
    fn rejects_installer_paths_outside_cache_and_wrong_identities() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path();
        let directory = cache.join("resource").join("package").join("Test").join("Resource").join("1.0.0");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("resource.dsc.resource.json");
        std::fs::write(&path, json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type":"Test/Resource", "version":"1.0.0",
            "get":{"executable":"test"}
        }).to_string()).unwrap();
        let request = InstallRequest {
            type_name: "Test/Resource".parse().unwrap(),
            version: "1.0.0".parse().unwrap(), registry: "test".into(),
            install_context: None,
        };
        assert!(load_installed_resource(&InstallResult { manifest_path: path.clone() }, &request, cache).is_ok());
        let wrong = InstallRequest { version: "2.0.0".parse().unwrap(), ..request.clone() };
        assert!(load_installed_resource(&InstallResult { manifest_path: path.clone() }, &wrong, cache).is_err());
        #[cfg(unix)]
        {
            let directory = cache.join("resource/linked/Test/Resource/1.0.0");
            std::fs::create_dir_all(&directory).unwrap();
            let link = directory.join("resource.dsc.resource.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(load_installed_resource(&InstallResult { manifest_path: link }, &request, cache).is_err());
        }
        let outside = cache.join("outside.dsc.resource.json");
        std::fs::copy(&path, &outside).unwrap();
        assert!(load_installed_resource(&InstallResult { manifest_path: outside }, &request, cache).is_err());
        assert!(load_installed_resource(&InstallResult { manifest_path: PathBuf::from("relative") }, &request, cache).is_err());
    }

    #[test]
    fn installed_adapted_resources_keep_the_owning_manifest() {
        let cache = tempfile::tempdir().unwrap();
        let directory = cache.path().join("resource/package/Test/Resource/1.0.0");
        std::fs::create_dir_all(directory.join("nested")).unwrap();
        std::fs::write(directory.join("nested/payload.json"), "{}").unwrap();
        let path = directory.join("resource.dsc.adaptedResource.json");
        let request = InstallRequest {
            type_name: "Test/Resource".parse().unwrap(),
            version: "1.0.0".parse().unwrap(), registry: "test".into(),
            install_context: None,
        };
        for content in [true, false] {
            let mut manifest = json!({
                "$schema":"https://aka.ms/dsc/schemas/v3/bundled/adaptedresource/manifest.json",
                "type":"Test/Resource", "version":"1.0.0", "kind":"resource",
                "capabilities":["get"], "requireAdapter":"Test/Adapter", "schema":{}
            });
            if content { manifest["content"] = json!({}); }
            else { manifest["path"] = json!("nested/payload.json"); }
            std::fs::write(&path, manifest.to_string()).unwrap();
            let installed = load_installed_resource(&InstallResult { manifest_path: path.clone() }, &request, cache.path()).unwrap();
            assert_eq!(installed.cache_path(), Some(path.as_path()));
            assert_eq!(installed.path.is_none(), content);
        }
    }
}
