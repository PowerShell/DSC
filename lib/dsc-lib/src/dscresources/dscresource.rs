// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    actions::dscaction::DscAction,
    configure::{Configurator, config_doc::{Configuration, Resource},
        context::{Context, ProcessMode}, parameters::{SECURE_VALUE_REDACTED},
        schema_cache::get_resource_schema
    },
    discovery::{discovery_trait::DiscoveryFilter, ResourceKind},
    dscresources::{adapted_resource_manifest::AdaptedDscResourceManifest, resource_manifest::{AdapterInputKind, Kind, SchemaKind}},
    resources::{invoke_result::{GetResult, SetResult, TestResult, DeleteResultKind, ValidateResult, ExportResult, ResolveResult, ResourceGetResponse, ResourceSetResponse, ResourceTestResponse},
        ManifestKind, resource_invoke::{Capabilities, ResourceInvoke},
    },
    schemas::{dsc_repo::DscRepoSchema, schema_utility_extensions::SchemaUtilityExtensions},
    types::{FullyQualifiedTypeName, ResourceVersion},
    util::{contains_secure_value, is_secure_value},
};
use dscerror::DscError;
use jsonschema::{Draft, Validator, ValidationError, error::ValidationErrorKind};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use tracing::{debug, info, trace, warn};

use super::{
    command_resource,
    dscerror,
    resource_manifest::ResourceManifest,
};

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "list", folder_path = "outputs/resource")]
#[schemars(
    transform = DscResource::transform_export_schema_uris,
    transform = DscResource::transform_schema_docs
)]
pub struct DscResource {
    /// The namespaced name of the resource.
    #[serde(rename="type")]
    pub type_name: FullyQualifiedTypeName,
    /// The kind of resource.
    pub kind: Kind,
    /// The version of the resource.
    pub version: ResourceVersion,
    /// The capabilities of the resource.
    pub capabilities: Vec<ResourceCapability>,
    /// An optional message indicating the resource is deprecated.  If provided, the message will be shown when the resource is used.
    pub deprecation_message: Option<String>,
    /// The file path to the resource.
    pub path: Option<PathBuf>,
    /// The description of the resource.
    pub description: Option<String>,
    // The directory path to the resource.
    pub directory: Option<PathBuf>,
    /// The implementation of the resource.
    pub implemented_as: Option<ImplementedAs>,
    /// The author of the resource.
    pub author: Option<String>,
    /// The registry friendly name, or `local` for a resource on the filesystem.
    #[serde(default = "local_registry")]
    pub registry: Option<String>,
    /// The install extension for an uninstalled registry resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer: Option<FullyQualifiedTypeName>,
    #[serde(skip)]
    pub(crate) install_context: Option<String>,
    #[serde(skip)]
    pub(crate) cache_manifest: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) cache_lease: Option<std::sync::Arc<std::fs::File>>,
    #[serde(skip)]
    pub(crate) discovery_generation: Option<u64>,
    /// The properties of the resource.
    pub properties: Option<Vec<String>>,
    /// The required resource adapter for the resource.
    pub require_adapter: Option<FullyQualifiedTypeName>,
    /// The JSON Schema of the resource.
    pub schema: Option<Map<String, Value>>,
    /// The manifest of the resource.
    pub manifest: Option<ResourceManifest>,
    /// The adapted manifest of the resource, if available.
    pub adapted_manifest: Option<AdaptedDscResourceManifest>,
    /// The content of the adapted resource, if available.
    pub adapted_content: Option<Map<String, Value>>,
    /// The definition of a configuration-backed resource.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_resource: Option<Box<super::config_resource::ConfigResource>>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema, Ord, PartialOrd)]
#[serde(rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "resourceCapabilities", folder_path = "definitions")]
#[schemars(
    transform = crate::schemas::transforms::idiomaticize_string_enum,
    transform = Self::transform_export_schema_uris,
    transform = Self::transform_schema_docs
)]
pub enum ResourceCapability {
    /// The resource supports retrieving configuration.
    Get,
    /// The resource supports applying configuration.
    Set,
    /// The resource supports the `_exist` property directly.
    SetHandlesExist,
    /// The resource supports simulating configuration directly for `set`
    SetWhatIf,
    /// The resource supports validating configuration.
    Test,
    /// The resource supports deleting configuration.
    Delete,
    /// The resource supports simulating configuration directly for `delete`
    DeleteWhatIf,
    /// The resource supports exporting configuration.
    Export,
    /// The resource supports resolving imported configuration.
    Resolve,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(from = "Option<String>", into = "Option<String>")]
#[schemars(inline)]
pub enum ImplementedAs {
    /// A command line executable
    Command,
    /// A configuration-backed resource
    Configuration,
    /// A custom resource
    Custom(String),
}

fn local_registry() -> Option<String> {
    Some("local".to_string())
}

impl From<Option<String>> for ImplementedAs {
    fn from(value: Option<String>) -> Self {
        match value {
            None => Self::Command,
            Some(value) if value == "configResource" => Self::Configuration,
            Some(value) => Self::Custom(value),
        }
    }
}

impl From<ImplementedAs> for Option<String> {
    fn from(value: ImplementedAs) -> Self {
        match value {
            ImplementedAs::Command => None,
            ImplementedAs::Configuration => Some("configResource".to_string()),
            ImplementedAs::Custom(value) => Some(value),
        }
    }
}

impl DscResource {
    /// Return the configuration definition when `implemented_as` selects configuration execution.
    ///
    /// # Errors
    ///
    /// Returns `DscError::MissingManifest` if the selected implementation has no definition.
    pub fn as_config_resource(&self) -> Result<Option<&super::config_resource::ConfigResource>, DscError> {
        match &self.implemented_as {
            Some(ImplementedAs::Configuration) => {
                self.config_resource.as_deref().map(Some)
                    .ok_or_else(|| DscError::MissingManifest(self.type_name.to_string()))
            },
            _ => Ok(None),
        }
    }

    #[must_use]
    pub fn new() -> Self {
        Self {
            type_name: FullyQualifiedTypeName::default(),
            kind: Kind::Resource,
            version: ResourceVersion::default(),
            capabilities: Vec::new(),
            deprecation_message: None,
            description: None,
            path: None,
            directory: None,
            implemented_as: Some(ImplementedAs::Command),
            author: None,
            registry: local_registry(),
            installer: None,
            install_context: None,
            cache_manifest: None,
            cache_lease: None,
            discovery_generation: None,
            properties: None,
            require_adapter: None,
            schema: None,
            manifest: None,
            adapted_manifest: None,
            adapted_content: None,
            config_resource: None,
        }
    }

    pub(crate) fn cache_path(&self) -> Option<&std::path::Path> {
        self.cache_manifest.as_deref().or(self.path.as_deref())
    }

    fn ensure_available(&self) -> Result<Option<std::fs::File>, DscError> {
        if let Some(registry) = self.registry.as_deref()
            && registry != "local" && self.cache_path().is_none() {
            return Err(DscError::Operation(t!(
                "dscresources.dscresource.registryResourceNotInstalled",
                resource = self.type_name,
                registry = registry
            ).to_string()));
        }
        crate::cache::use_resource(self.cache_path())
    }

    fn create_config_for_adapter(self, adapter: &FullyQualifiedTypeName, input: &str, context: &Context) -> Result<Configurator, DscError> {
        // create new configuration with adapter and use this as the resource
        let mut configuration = Configuration::new();
        let mut property_map = Map::new();
        property_map.insert("name".to_string(), Value::String(self.type_name.to_string()));
        property_map.insert("type".to_string(), Value::String(self.type_name.to_string()));
        if !input.is_empty() {
            let resource_properties: Value = serde_json::from_str(input)?;
            property_map.insert("properties".to_string(), resource_properties);
        }
        let mut resources_map = Map::new();
        resources_map.insert("resources".to_string(), Value::Array(vec![Value::Object(property_map)]));
        let adapter_resource = Resource {
            name: self.type_name.to_string(),
            resource_type: adapter.parse()?,
            properties: Some(resources_map),
            ..Default::default()
        };
        configuration.resources.push(adapter_resource);
        let config_json = serde_json::to_string(&configuration)?;
        let mut child_context = Context::new();
        child_context.execution_type = context.execution_type.clone();
        let mut configurator = Configurator::new_with_context(&config_json, crate::progress::ProgressFormat::None, child_context)?;
        // don't process expressions again as they would have already been processed before being passed to the adapter
        configurator.context.process_mode.set(ProcessMode::NoExpressionEvaluation);
        configurator.context.reuse_resources &= context.reuse_resources;
        configurator.context.config_root.clone_from(&context.config_root);
        configurator.context.config_resource_stack.clone_from(&context.config_resource_stack);
        Ok(configurator)
    }

    fn invoke_get_with_adapter(&self, adapter: &FullyQualifiedTypeName, filter: &str, context: &Context) -> Result<GetResult, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, filter, context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            return adapter.get(filter, context);
        }

        let result = invoke_full_adapter(&mut configurator, context, Configurator::invoke_get)?;
        let GetResult::Resource(ref resource_result) = result.results[0].result else {
            return Err(DscError::Operation(t!("dscresources.dscresource.invokeReturnedWrongResult", operation = "get", resource = self.type_name).to_string()));
        };
        let properties = resource_result.actual_state
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "actualState", property_type = "object").to_string()))?
            .get("result").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "result").to_string()))?
            .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "array").to_string()))?[0]
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "object").to_string()))?
            .get("properties").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "properties").to_string()))?.clone();
        let get_result = GetResult::Resource(ResourceGetResponse {
            actual_state: properties.clone(),
        });
        Ok(get_result)
    }

    fn invoke_set_with_adapter(&self, adapter: &FullyQualifiedTypeName, desired: &str, skip_test: bool, context: &Context) -> Result<SetResult, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, desired, context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            return adapter.set(desired, skip_test, context);
        }

        let result = invoke_full_adapter(&mut configurator, context, |configurator| configurator.invoke_set(false))?;
        if !configurator.context.simulated_sets.is_empty() {
            // The adapter runs in its own configuration, so pass on that it simulated the what-if.
            context.synthetic_what_if.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let SetResult::Resource(ref resource_result) = result.results[0].result else {
            return Err(DscError::Operation(t!("dscresources.dscresource.invokeReturnedWrongResult", operation = "set", resource = self.type_name).to_string()));
        };
        let before_state = resource_result.before_state
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "beforeState", property_type = "object").to_string()))?
            .get("resources").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "resources").to_string()))?
            .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "array").to_string()))?[0]
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "object").to_string()))?
            .get("properties").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "properties").to_string()))?.clone();
        let after_state = resource_result.after_state
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "afterState", property_type = "object").to_string()))?
            .get("result").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "result").to_string()))?
            .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "array").to_string()))?[0]
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "object").to_string()))?
            .get("properties").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "properties").to_string()))?.clone();
        let diff = get_diff_with_diagnostics(&before_state, &after_state, None, context);
        let set_result = SetResult::Resource(ResourceSetResponse {
            before_state: before_state.clone(),
            after_state: after_state.clone(),
            changed_properties: if diff.is_empty() { None } else { Some(diff) },
        });
        Ok(set_result)
    }

    fn invoke_test_with_adapter(&self, adapter: &FullyQualifiedTypeName, expected: &str, context: &Context) -> Result<TestResult, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, expected, context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            return adapter.test(expected, context);
        }

        let result = invoke_full_adapter(&mut configurator, context, Configurator::invoke_test)?;
        let TestResult::Resource(ref resource_result) = result.results[0].result else {
            return Err(DscError::Operation(t!("dscresources.dscresource.invokeReturnedWrongResult", operation = "test", resource = self.type_name).to_string()));
        };
        let desired_state = resource_result.desired_state
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "desiredState", property_type = "object").to_string()))?
            .get("resources").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "resources").to_string()))?
            .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "resources", property_type = "array").to_string()))?[0]
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "resources", property_type = "object").to_string()))?
            .get("properties").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "properties").to_string()))?.clone();
        let actual_state = resource_result.actual_state
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "actualState", property_type = "object").to_string()))?
            .get("result").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "result").to_string()))?
            .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "array").to_string()))?[0]
            .as_object().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "object").to_string()))?
            .get("properties").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "properties").to_string()))?.clone();
        let diff_properties = get_diff_with_diagnostics(&desired_state, &actual_state, None, context);
        let test_result = TestResult::Resource(ResourceTestResponse {
            desired_state,
            actual_state,
            in_desired_state: resource_result.in_desired_state,
            diff_properties,
        });
        Ok(test_result)
    }

    fn invoke_delete_with_adapter(&self, adapter: &FullyQualifiedTypeName, filter: &str, context: &Context) -> Result<DeleteResultKind, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, filter, context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            if adapter.has_resource_capability(&ResourceCapability::Delete) {
                return adapter.delete(filter, context);
            }
            return Err(DscError::NotSupported(t!("dscresources.dscresource.adapterDoesNotSupportDelete", adapter = adapter.type_name()).to_string()));
        }

        invoke_full_adapter(&mut configurator, context, |configurator| configurator.invoke_set(false))?;
        Ok(DeleteResultKind::ResourceActual)
    }

    /// Validate the input of a delete without invoking it.
    ///
    /// A get only validates the properties that identify the instance when a single-input adapter
    /// runs it, so a caller that skips the delete after a get uses this to validate the rest. Any
    /// other resource validates the same schema for both operations.
    ///
    /// # Errors
    ///
    /// Returns an error when the input doesn't match the schema of the adapted resource.
    pub(crate) fn validate_delete_input(&self, filter: &str, context: &Context) -> Result<(), DscError> {
        let Some(adapter) = &self.require_adapter else {
            return Ok(());
        };
        let mut context = context.clone();
        context.target_resource = Some(self.clone());
        context.transfer_adapter_properties(convert_input_to_map(filter)?);
        let mut configurator = self.clone().create_config_for_adapter(adapter, filter, &context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single
            && let Some(adapter) = adapter.as_dsc_resource() {
            return command_resource::verify_json_from_manifest(adapter, filter, &context);
        }
        Ok(())
    }

    fn invoke_export_with_adapter(&self, adapter: &FullyQualifiedTypeName, input: &str, context: &Context) -> Result<ExportResult, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, input, context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            return adapter.export(input, context);
        }

        let result = invoke_full_adapter(&mut configurator, context, Configurator::invoke_export)?;
        let Some(configuration) = result.result else {
            return Err(DscError::Operation(t!("dscresources.dscresource.invokeExportReturnedNoResult", resource = self.type_name).to_string()));
        };
        let mut export_result = ExportResult {
            actual_state: Vec::new(),
        };
        for resource in configuration.resources {
            let Some(properties) = resource.properties else {
                return Err(DscError::Operation(t!("dscresources.dscresource.invokeExportReturnedNoResult", resource = self.type_name).to_string()));
            };
            let results = properties
                .get("result").ok_or(DscError::Operation(t!("dscresources.dscresource.propertyNotFound", property = "result").to_string()))?
                .as_array().ok_or(DscError::Operation(t!("dscresources.dscresource.propertyIncorrectType", property = "result", property_type = "array").to_string()))?;
            for result in results {
                export_result.actual_state.push(serde_json::to_value(result.clone())?);
            }
        }
        Ok(export_result)
    }

    fn invoke_schema_with_adapter(&self, adapter: &FullyQualifiedTypeName, context: &Context) -> Result<String, DscError> {
        let mut configurator = self.clone().create_config_for_adapter(adapter, "", context)?;
        let adapter = Self::get_adapter_resource(&mut configurator, adapter)?;
        if get_adapter_input_kind(&*adapter)? == AdapterInputKind::Single {
            return adapter.schema(context);
        }

        Err(DscError::NotSupported(t!(
            "dscresources.dscresource.invokeSchemaNotSupported",
            resource = self.type_name
        ).to_string()))
    }

    fn get_adapter_resource(configurator: &mut Configurator, adapter: &FullyQualifiedTypeName) -> Result<Box<dyn ResourceInvoke>, DscError> {
        if let Some(adapter_resource) = configurator.discovery().find_resource(&DiscoveryFilter::new(adapter, None, None))? && adapter_resource.kind() == ResourceKind::Adapter {
            return Ok(adapter_resource);
        }
        Err(DscError::Operation(t!("dscresources.dscresource.adapterResourceNotFound", adapter = adapter).to_string()))
    }
}

fn invoke_full_adapter<T>(
    configurator: &mut Configurator, context: &Context, invoke: impl FnOnce(&mut Configurator) -> Result<T, DscError>,
) -> Result<T, DscError> {
    let result = invoke(configurator);
    if configurator.context.sensitive_invocation_arguments.load(std::sync::atomic::Ordering::Relaxed) {
        context.sensitive_invocation_arguments.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    result
}

impl Default for DscResource {
    fn default() -> Self {
        DscResource::new()
    }
}

impl ResourceInvoke for DscResource {
    fn get(&self, filter: &str, context: &Context) -> Result<GetResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return config_resource.get(self, filter, context);
        }
        debug!("{}", t!("dscresources.dscresource.invokeGet", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            context.transfer_adapter_properties(convert_input_to_map(filter)?);
            return self.invoke_get_with_adapter(adapter, filter, &context);
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                command_resource::invoke_get(self, filter, context)
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn set(&self, desired: &str, skip_test: bool, context: &Context) -> Result<SetResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return config_resource.set(self, desired, skip_test, context);
        }
        debug!("{}", t!("dscresources.dscresource.invokeSet", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            context.transfer_adapter_properties(convert_input_to_map(desired)?);
            return self.invoke_set_with_adapter(adapter, desired, skip_test, &context);
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                command_resource::invoke_set(self, desired, skip_test, context)
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn test(&self, expected: &str, context: &Context) -> Result<TestResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return config_resource.test(self, expected, context);
        }
        debug!("{}", t!("dscresources.dscresource.invokeTest", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            context.transfer_adapter_properties(convert_input_to_map(expected)?);
            return self.invoke_test_with_adapter(adapter, expected, &context);
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                let Some(manifest) = &self.manifest else {
                    return Err(DscError::MissingManifest(self.type_name.to_string()));
                };

                // if test is not directly implemented, then we need to handle it here
                if manifest.test.is_none() {
                    if command_resource::is_single_resource_adapter(self, context) {
                        command_resource::verify_json_from_manifest(self, expected, context)?;
                    }
                    let get_result = self.get(expected, context)?;
                    let mut desired_state = serde_json::from_str(expected)?;
                    let actual_state = match get_result {
                        GetResult::Group(results) => {
                            let mut result_array: Vec<Value> = Vec::new();
                            for result in results {
                                result_array.push(serde_json::to_value(result)?);
                            }
                            Value::from(result_array)
                        },
                        GetResult::Resource(response) => {
                            response.actual_state
                        }
                    };
                    let schema: Option<Value> = if let Some(s) = &self.schema {
                        Some(serde_json::to_value(s)?)
                    } else {
                        match self.schema(context) {
                            Ok(schema) => Some(serde_json::from_str(&schema)?),
                            Err(DscError::SchemaNotAvailable(_)) => None,
                            Err(err) if manifest.jsonrpc.is_some() => return Err(err),
                            Err(_) => None,
                        }
                    };
                    let diff_properties = get_diff_with_diagnostics(&desired_state, &actual_state, schema.as_ref(), context);
                    desired_state = redact(&desired_state);
                    let test_result = TestResult::Resource(ResourceTestResponse {
                        desired_state,
                        actual_state,
                        in_desired_state: diff_properties.is_empty(),
                        diff_properties,
                    });
                    Ok(test_result)
                }
                else {
                    command_resource::invoke_test(self, expected, context)
                }
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn delete(&self, filter: &str, context: &Context) -> Result<DeleteResultKind, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return config_resource.delete(self, filter, context);
        }
        debug!("{}", t!("dscresources.dscresource.invokeDelete", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            context.transfer_adapter_properties(convert_input_to_map(filter)?);
            return self.invoke_delete_with_adapter(adapter, filter, &context);
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                command_resource::invoke_delete(self, filter, context)
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn validate(&self, config: &str, context: &Context) -> Result<ValidateResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            config_resource.validate_input(config)?;
            return Ok(ValidateResult { valid: true, reason: None });
        }
        debug!("{}", t!("dscresources.dscresource.invokeValidate", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if self.require_adapter.is_some() {
            return Err(DscError::NotSupported(t!("dscresources.dscresource.invokeValidateNotSupported", resource = self.type_name).to_string()));
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                command_resource::invoke_validate(self, config, context)
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn schema(&self, context: &Context) -> Result<String, DscError> {
        let availability = self.ensure_available();
        if let Err(error) = availability {
            if self.path.is_some() {
                return Err(error);
            }
            if let Some(SchemaKind::Embedded(schema)) = self.manifest.as_ref().and_then(|manifest| manifest.schema.as_ref()) {
                return Ok(serde_json::to_string(schema)?);
            }
            if let Some(manifest) = &self.adapted_manifest {
                let schema = manifest.schema.get("embedded")
                    .cloned().unwrap_or_else(|| Value::Object(manifest.schema.clone()));
                return Ok(serde_json::to_string(&schema)?);
            }
            return Err(error);
        }
        let _cache_lease = availability?;
        if let Some(config_resource) = self.as_config_resource()? {
            return Ok(serde_json::to_string(&config_resource.resource_schema()?)?);
        }
        let target_resource = context.target_resource.as_ref().unwrap_or(self);
        if let Some(schema) = get_resource_schema(self, target_resource) {
            debug!("{}", t!("dscresources.dscresource.retrievedSchemaFromCache", resource = target_resource.type_name, version = target_resource.version));
            return Ok(serde_json::to_string(&schema)?);
        }

        debug!("{}", t!("dscresources.dscresource.invokeSchema", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(schema) = &self.schema {
            return Ok(serde_json::to_string(schema)?);
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            return self.invoke_schema_with_adapter(adapter, &context);
        }

        match &self.implemented_as {
            Some(ImplementedAs::Command) => {
                command_resource::get_schema(self, context)
            },
            _ => {
                Err(DscError::NotImplemented(t!("dscresources.dscresource.customResourceNotSupported").to_string()))
            },
        }
    }

    fn export(&self, input: &str, context: &Context) -> Result<ExportResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return config_resource.export(self, input, context);
        }
        debug!("{}", t!("dscresources.dscresource.invokeExport", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if let Some(adapter) = &self.require_adapter {
            let mut context = context.clone();
            context.target_resource = Some(self.clone());
            context.transfer_adapter_properties(convert_input_to_map(input)?);
            return self.invoke_export_with_adapter(adapter, input, &context);
        }

        command_resource::invoke_export(self, Some(input), context)
    }

    fn resolve(&self, input: &str, context: &Context) -> Result<ResolveResult, DscError> {
        let _cache_lease = self.ensure_available()?;
        if let Some(config_resource) = self.as_config_resource()? {
            return Err(config_resource.unsupported("resolve"));
        }
        debug!("{}", t!("dscresources.dscresource.invokeResolve", resource = self.type_name));
        if let Some(deprecation_message) = self.deprecation_message.as_ref() {
            warn!("{}", t!("dscresources.dscresource.deprecationMessage", resource = self.type_name, message = deprecation_message));
        }
        if self.require_adapter.is_some() {
            return Err(DscError::NotSupported(t!("dscresources.dscresource.invokeResolveNotSupported", resource = self.type_name).to_string()));
        }

        command_resource::invoke_resolve(self, input, context)
    }

    fn invoke(&self, _input: &str, _context: &Context) -> Result<Value, DscError> {
        Err(DscError::NotSupported(t!("dscresources.dscresource.invokeNotSupported", resource = self.type_name).to_string()))
    }

    fn kind(&self) -> ResourceKind {
        match self.kind {
            Kind::Adapter => ResourceKind::Adapter,
            Kind::Exporter => ResourceKind::Exporter,
            _ => ResourceKind::Resource,
        }
    }

    fn version(&self) -> ResourceVersion {
        self.version.clone()
    }

    fn is_group(&self) -> bool {
        self.kind == Kind::Group
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::Resource(self.capabilities.clone())
    }

    fn type_name(&self) -> FullyQualifiedTypeName {
        self.type_name.clone()
    }

    fn manifest(&self) -> Option<ManifestKind> {
        self.manifest.as_ref().map(|manifest| ManifestKind::Resource(Box::new(manifest.clone())))
    }

    fn schema_as_map(&self) -> Option<Map<String, Value>> {
        self.schema.clone()
    }

    fn as_dsc_resource(&self) -> Option<&DscResource> {
        Some(self)
    }

    fn as_action(&self) -> Option<&DscAction> {
        None
    }

    fn clone_box(&self) -> Box<dyn ResourceInvoke> {
        Box::new(self.clone())
    }
}

#[must_use]
pub fn get_well_known_properties() -> HashMap<String, Value> {
    HashMap::<String, Value>::from([
        ("_exist".to_string(), Value::Bool(true)),
    ])
}

/// Checks if the JSON value is sensitive and should be redacted
///
/// # Arguments
///
/// * `value` - The JSON value to check
///
/// # Returns
///
/// Original value if not sensitive, otherwise a redacted value
pub fn redact(value: &Value) -> Value {
    redact_secure_values(value, false)
}

fn redact_secure_values(value: &Value, diagnostic: bool) -> Value {
    if value.as_object().is_some_and(|object| (diagnostic || object.len() == 1)
        && (object.contains_key("secureString") || object.contains_key("secureObject"))) {
        return Value::String(SECURE_VALUE_REDACTED.to_string());
    }

    if let Some(map) = value.as_object() {
        let mut new_map = Map::new();
        for (key, val) in map {
            new_map.insert(key.clone(), redact_secure_values(val, diagnostic));
        }
        return Value::Object(new_map);
    }

    if let Some(array) = value.as_array() {
        let new_array: Vec<Value> = array.iter().map(|value| redact_secure_values(value, diagnostic)).collect();
        return Value::Array(new_array);
    }

    value.clone()
}

pub(crate) fn redact_with_schema(value: &Value, schema: &Value) -> Value {
    redact_with_schemas(value, [schema])
}

pub(crate) fn redact_with_schemas<'a>(value: &Value, schemas: impl IntoIterator<Item = &'a Value>) -> Value {
    redact_schema_values(value, schemas, false)
}

pub(crate) fn redact_expression_inputs(value: &Value, schema: &Value) -> Value {
    redact_schema_values(value, [schema], true)
}

fn redact_schema_values<'a>(value: &Value, schemas: impl IntoIterator<Item = &'a Value>, expressions: bool) -> Value {
    fn may_be_sensitive(schema: &Value) -> bool {
        match schema {
            Value::Object(object) => object.contains_key("$ref") || object.contains_key("$dynamicRef") || object.contains_key("$recursiveRef")
                || object.get("writeOnly").and_then(Value::as_bool) == Some(true)
                || object.values().any(may_be_sensitive),
            Value::Array(values) => values.iter().any(may_be_sensitive),
            _ => false,
        }
    }

    type Scope<'a> = (&'a Value, Draft);
    type PatternMatchers<'a> = HashMap<&'a str, Option<Validator>>;
    type RedactionVisit = (*const Value, *const Value, (*const Value, Draft), Draft);
    struct Walk<'a> {
        visited: HashSet<RedactionVisit>,
        matchers: PatternMatchers<'a>,
        expressions: bool,
    }

    fn uses_legacy_definitions(draft: Draft) -> bool {
        matches!(draft, Draft::Draft4 | Draft::Draft6 | Draft::Draft7)
    }

    fn resolve_reference<'a>(reference: &str, document: &'a Value, scope: Scope<'a>) -> Option<(&'a Value, Draft, Scope<'a>)> {
        if reference.split_once('#').is_some_and(|(_, fragment)| fragment.contains('%')) {
            return None;
        }
        let (root, mut draft) = scope;
        if let Some(pointer) = reference.strip_prefix('#') {
            let mut referenced = root;
            let mut referenced_scope = scope;
            if !pointer.is_empty() {
                for segment in pointer.strip_prefix('/')?.split('/') {
                    referenced = referenced.pointer(&format!("/{segment}"))?;
                    draft = draft.detect(referenced);
                    // A pointer can cross an embedded schema-resource boundary.
                    if draft.create_resource_ref(referenced).id().is_some() {
                        referenced_scope = (referenced, draft);
                    }
                }
            }
            return Some((referenced, draft, referenced_scope));
        }
        // The bundled-ID lookup only understands modern `$defs` and `$id`.
        let document_draft = Draft::default().detect(document);
        if uses_legacy_definitions(draft) || uses_legacy_definitions(document_draft) {
            return None;
        }
        let scope_schema: &schemars::Schema = root.try_into().ok()?;
        let document_schema: &schemars::Schema = document.try_into().ok()?;
        let base = draft.create_resource_ref(root).id().and_then(|id| url::Url::parse(id).ok());
        if !std::ptr::eq(document, root) && base.is_none() {
            return None;
        }
        let absolute = base.and_then(|base| base.join(reference).ok());
        let id = match &absolute {
            Some(uri) => uri.as_str(),
            None if reference.starts_with("https://") => reference,
            None => return None,
        };
        let (referenced, containing_draft) = scope_schema.get_defs_subschema_from_id(id)
            .map(|referenced| (referenced.as_value(), draft))
            .or_else(|| document_schema.get_defs_subschema_from_id(id)
                .map(|referenced| (referenced.as_value(), document_draft)))?;
        let draft = containing_draft.detect(referenced);
        if uses_legacy_definitions(draft) {
            return None;
        }
        Some((referenced, draft, (referenced, draft)))
    }

    fn redact_node<'a>(
        value: &mut Value, schema: &'a Value, root: &'a Value, scope: Scope<'a>, draft: Draft,
        walk: &mut Walk<'a>,
    ) {
        let draft = draft.detect(schema);
        let scope = if draft.create_resource_ref(schema).id().is_some() { (schema, draft) } else { scope };
        // Redaction only removes subtrees, so repeated visits cannot reveal new values.
        let visit = (std::ptr::from_ref(&*value), std::ptr::from_ref(schema), (std::ptr::from_ref(scope.0), scope.1), draft);
        if !walk.visited.insert(visit) {
            return;
        }
        // The redactor does not track dynamic reference scope.
        if schema.get("writeOnly").and_then(Value::as_bool) == Some(true)
            || schema.get("$dynamicRef").is_some()
            || (draft == Draft::Draft201909 && schema.get("$recursiveRef").is_some())
            || ((!value.is_object() && (walk.expressions || schema.get("type").is_none_or(|kind| kind == "object"
                    || kind.as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "object")))))
                && ["properties", "patternProperties", "additionalProperties", "unevaluatedProperties", "dependentSchemas", "dependencies"]
                    .iter().any(|keyword| schema.get(keyword).is_some_and(may_be_sensitive)))
            || ((!value.is_array() && (walk.expressions || schema.get("type").is_none_or(|kind| kind == "array"
                    || kind.as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "array")))))
                && ["items", "prefixItems", "additionalItems", "contains", "unevaluatedItems"]
                    .iter().any(|keyword| schema.get(keyword).is_some_and(may_be_sensitive))) {
            *value = Value::String(SECURE_VALUE_REDACTED.to_string());
        } else {
            if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
                if let Some((referenced, referenced_draft, referenced_scope)) = resolve_reference(reference, root, scope) {
                    redact_node(value, referenced, root, referenced_scope, referenced_draft, walk);
                } else {
                    // Unresolved references cannot establish whether the value is sensitive.
                    *value = Value::String(SECURE_VALUE_REDACTED.to_string());
                }
            }
            if let Value::Object(properties) = value {
                let named = schema.get("properties").and_then(Value::as_object);
                let patterns = schema.get("patternProperties").and_then(Value::as_object);
                let additional = schema.get("additionalProperties").filter(|schema| schema.is_object());
                for (name, value) in properties {
                    if let Some(schemas) = named {
                        for (_, property_schema) in schemas.iter().filter(|(key, _)| {
                            key.to_lowercase() == name.to_lowercase() || key.to_uppercase() == name.to_uppercase()
                        }) {
                            redact_node(value, property_schema, root, scope, draft, walk);
                        }
                    }
                    let mut covered = named.is_some_and(|schemas| schemas.contains_key(name));
                    if let Some(patterns) = patterns.filter(|patterns| !patterns.is_empty()) {
                        let key = Value::String(name.clone());
                        for (pattern, property_schema) in patterns {
                            // Use the validator's ECMA-262 matcher; an uncertain match is not a miss.
                            let matcher = walk.matchers.entry(pattern).or_insert_with(|| {
                                jsonschema::validator_for(&serde_json::json!({"pattern": pattern})).ok()
                            });
                            match matcher.as_ref().map(|matcher| matcher.validate(&key)) {
                                Some(Ok(())) => {
                                    covered = true;
                                    redact_node(value, property_schema, root, scope, draft, walk);
                                }
                                Some(Err(err)) if matches!(err.kind(), ValidationErrorKind::Pattern { .. }) => {}
                                _ => {
                                    *value = Value::String(SECURE_VALUE_REDACTED.to_string());
                                    break;
                                }
                            }
                        }
                    }
                    if !covered && let Some(additional) = additional {
                        redact_node(value, additional, root, scope, draft, walk);
                    }
                    // Evaluation annotations can depend on other branches; mask conservatively.
                    if let Some(unevaluated) = schema.get("unevaluatedProperties") {
                        redact_node(value, unevaluated, root, scope, draft, walk);
                    }
                }
            }
            if value.is_object() {
                for keyword in ["dependentSchemas", "dependencies"] {
                    if let Some(dependencies) = schema.get(keyword).and_then(Value::as_object) {
                        // Apply schema dependencies even if their trigger is absent.
                        for dependency in dependencies.values().filter(|dependency| dependency.is_object()) {
                            redact_node(value, dependency, root, scope, draft, walk);
                        }
                    }
                }
            }
            if let Value::Array(items) = value {
                let (prefix, remaining) = match schema.get("items") {
                    Some(Value::Array(prefix)) => (Some(prefix), schema.get("additionalItems")),
                    remaining => (schema.get("prefixItems").and_then(Value::as_array), remaining),
                };
                for (index, item) in items.iter_mut().enumerate() {
                    if let Some(item_schema) = prefix.and_then(|schemas| schemas.get(index)).or(remaining) {
                        redact_node(item, item_schema, root, scope, draft, walk);
                    }
                    if let Some(contains_schema) = schema.get("contains") {
                        redact_node(item, contains_schema, root, scope, draft, walk);
                    }
                    if let Some(unevaluated) = schema.get("unevaluatedItems") {
                        redact_node(item, unevaluated, root, scope, draft, walk);
                    }
                }
            }
            for keyword in ["allOf", "anyOf", "oneOf"] {
                if let Some(branches) = schema.get(keyword).and_then(Value::as_array) {
                    for branch in branches {
                        redact_node(value, branch, root, scope, draft, walk);
                    }
                }
            }
            for keyword in ["if", "then", "else"] {
                if let Some(branch) = schema.get(keyword) {
                    redact_node(value, branch, root, scope, draft, walk);
                }
            }
        }
    }

    // Diagnostics also mask malformed wrappers, including properties without a schema.
    let mut redacted = redact_secure_values(value, true);
    let mut walk = Walk { visited: HashSet::new(), matchers: HashMap::new(), expressions };
    for schema in schemas {
        walk.visited.clear();
        let draft = Draft::default().detect(schema);
        redact_node(&mut redacted, schema, schema, (schema, draft), draft, &mut walk);
    }
    redacted
}

pub(crate) fn schema_error_message<'a>(error: &ValidationError<'_>, value: &Value, schemas: impl IntoIterator<Item = &'a Value>) -> String {
    let redacted = redact_with_schemas(value, schemas);
    schema_error_with_diagnostic_view(error, value, &redacted)
}

pub(crate) fn schema_error_with_diagnostic_view(error: &ValidationError<'_>, value: &Value, redacted: &Value) -> String {
    if redacted == value {
        return error.to_string();
    }
    let mut instance_path = error.instance_path().to_string();
    let diagnostic_instance = redacted.pointer(&instance_path);
    let unchanged_instance = diagnostic_instance.is_some_and(|instance| {
        value.pointer(&instance_path) == Some(instance) && error.instance().as_ref() == instance
    });
    let message = if unchanged_instance
        || (matches!(error.kind(), ValidationErrorKind::Required { .. } | ValidationErrorKind::AdditionalProperties { .. })
            && diagnostic_instance.is_some_and(Value::is_object)) {
            error.to_string().into()
    } else if is_secure_value(error.instance())
        && matches!(error.kind(), ValidationErrorKind::Type { .. }) {
            t!("dscresources.commandResource.redactedSchemaErrorMessage")
    } else {
        t!("dscresources.commandResource.sensitiveSchemaErrorMessage")
    };
    // A redacted object can contain sensitive property names as well as values.
    while redacted.pointer(&instance_path).is_none() {
        instance_path.truncate(instance_path.rfind('/').unwrap_or(0));
    }
    t!("dscresources.commandResource.schemaErrorLocation", message = message,
        instancePath = instance_path, schemaPath = error.schema_path()).to_string()
}

/// Gets the input kind for an adapter resource
///
/// # Arguments
/// * `adapter` - The adapter resource to get the input kind for
///
/// # Returns
/// * `Result<AdapterInputKind, DscError>` - The input kind of the adapter or an error if not found
///
/// # Errors
/// * `DscError` - The adapter manifest is not found or invalid
pub fn get_adapter_input_kind(adapter: &dyn ResourceInvoke) -> Result<AdapterInputKind, DscError> {
    if let Some(manifest) = &adapter.manifest() && let Some(adapter_operation) = &manifest.as_resource_manifest()?.adapter {
        return Ok(adapter_operation.input_kind.clone());
    }
    Err(DscError::Operation(t!("dscresources.dscresource.adapterManifestNotFound", adapter = adapter.type_name()).to_string()))
}

#[must_use]
/// Performs a comparison of two JSON Values if the expected is a strict subset of the actual
///
/// # Arguments
///
/// * `expected` - The expected value
/// * `actual` - The actual value
///
/// # Returns
///
/// An array of top level properties that differ, if any
pub fn get_diff(expected: &Value, actual: &Value) -> Vec<String> {
    get_diff_with_schema(expected, actual, None)
}

#[must_use]
/// Compares state without logging potentially sensitive property names.
pub fn get_diff_without_logging(expected: &Value, actual: &Value) -> Vec<String> {
    get_diff_impl(expected, actual, None, false)
}

#[must_use]
/// Performs a comparison of two JSON Values using an optional JSON Schema.
/// Properties whose schema sets `writeOnly` to `true` are ignored. If a property exists
/// in `expected` but not in `actual`, the schema's `default` value for that property is
/// used for comparison when available.
///
/// # Arguments
///
/// * `expected` - The expected value
/// * `actual` - The actual value
/// * `schema` - Optional JSON Schema to identify write-only properties and default values
///
/// # Returns
///
/// An array of top level properties that differ, if any
pub(crate) fn get_diff_with_schema(expected: &Value, actual: &Value, schema: Option<&Value>) -> Vec<String> {
    get_diff_impl(expected, actual, schema, true)
}

pub(crate) fn get_diff_with_diagnostics(expected: &Value, actual: &Value, schema: Option<&Value>, context: &Context) -> Vec<String> {
    let sensitive = context.has_sensitive_expression_inputs()
        || context.sensitive_invocation_arguments.load(std::sync::atomic::Ordering::Relaxed);
    get_diff_with_diagnostic_sensitivity(expected, actual, schema, sensitive)
}

pub(super) fn get_diff_with_diagnostic_sensitivity(expected: &Value, actual: &Value, schema: Option<&Value>, sensitive: bool) -> Vec<String> {
    let log_changes = !sensitive && schema.is_some_and(|schema| {
        redact_with_schema(expected, schema) == *expected && redact_with_schema(actual, schema) == *actual
    });
    get_diff_impl(expected, actual, schema, log_changes)
}

fn get_diff_impl(expected: &Value, actual: &Value, schema: Option<&Value>, log_changes: bool) -> Vec<String> {
    let mut diff_properties: Vec<String> = Vec::new();
    if expected.is_null() {
        return diff_properties;
    }

    let mut expected = expected.clone();
    let mut actual = actual.clone();

    if let Some(map) = expected.as_object_mut() {
        // handle well-known optional properties with default values by adding them
        for (key, value) in get_well_known_properties() {
            if !map.contains_key(&key) {
                map.insert(key.clone(), value.clone());
            }

            if actual.is_object() && actual[&key].is_null() {
                actual[key.clone()] = value.clone();
            }
        }

        for (key, value) in &*map {
            if is_schema_write_only(schema, key) {
                continue;
            }

            if contains_secure_value(value) {
                // skip secure values as they are not comparable
                continue;
            }

            if value.is_object() {
                // When comparing nested objects, pass the corresponding nested schema so that
                // nested `writeOnly` properties and nested defaults are handled correctly.
                let sub_schema = schema.and_then(|schema| {
                    let mut property_schema = schema
                        .get("properties")
                        .and_then(Value::as_object)
                        .and_then(|properties| properties.get(key))?;
                    // Resolve local refs so nested comparisons can still see `properties`, `default`, and `writeOnly`.
                    let mut visited_references = HashSet::<String>::new();
                    while let Some(reference) = property_schema.get("$ref").and_then(Value::as_str) {
                        let Some(pointer) = reference.strip_prefix('#') else {
                            break;
                        };
                        if !visited_references.insert(pointer.to_string()) {
                            break;
                        }
                        let Some(resolved_schema) = schema.pointer(pointer) else {
                            break;
                        };
                        property_schema = resolved_schema;
                    }
                    Some(property_schema)
                });
                let sub_diff = get_diff_impl(value, &actual[key], sub_schema, log_changes);
                if !sub_diff.is_empty() {
                    if log_changes {
                        debug!("{}", t!("dscresources.dscresource.subDiff", key = key));
                    }
                    diff_properties.push(key.to_string());
                }
            }
            else {
                // skip `$schema` key as that is provided as input, but not output typically
                if key == "$schema" {
                    continue;
                }

                if let Some(actual_object) = actual.as_object() {
                    if actual_object.contains_key(key) {
                        if let Some(value_array) = value.as_array() {
                            if let Some(actual_array) = actual[key].as_array() {
                                if !is_same_array(value_array, actual_array, log_changes) {
                                    if log_changes {
                                        info!("{}", t!("dscresources.dscresource.diffArray", key = key));
                                    }
                                    diff_properties.push(key.to_string());
                                }
                            } else {
                                if log_changes {
                                    info!("{}", t!("dscresources.dscresource.diffNotArray", key = key));
                                }
                                diff_properties.push(key.to_string());
                            }
                        } else if value != &actual[key] {
                            diff_properties.push(key.to_string());
                        }
                    } else {
                        // Property not in actual - check schema for a default value
                        if let Some(default_value) = get_schema_default(schema, key) {
                            if value != &default_value {
                                if log_changes {
                                    info!("{}", t!("dscresources.dscresource.diffKeyMissing", key = key));
                                }
                                diff_properties.push(key.to_string());
                            }
                        } else {
                            if log_changes {
                                info!("{}", t!("dscresources.dscresource.diffKeyMissing", key = key));
                            }
                            diff_properties.push(key.to_string());
                        }
                    }
                } else {
                    if log_changes {
                        info!("{}", t!("dscresources.dscresource.diffKeyNotObject", key = key));
                    }
                    diff_properties.push(key.to_string());
                }
            }
        }
    }

    diff_properties
}

/// Looks up the default value for a property from a JSON Schema.
///
/// # Arguments
///
/// * `schema` - Optional JSON Schema value
/// * `property_name` - The property name to look up
///
/// # Returns
///
/// The default value if found in the schema's properties definition, otherwise None
fn get_schema_default(schema: Option<&Value>, property_name: &str) -> Option<Value> {
    let schema = schema?;
    let properties = schema.get("properties")?.as_object()?;
    let property_schema = properties.get(property_name)?.as_object()?;
    property_schema.get("default").cloned()
}

/// Returns whether a property's JSON Schema sets `writeOnly` to `true`, directly or
/// through a local JSON Pointer reference.
fn is_schema_write_only(schema: Option<&Value>, property_name: &str) -> bool {
    let Some(schema) = schema else {
        return false;
    };
    let Some(mut property_schema) = schema
        .get("properties")
        .and_then(Value::as_object)
        .and_then(|properties| properties.get(property_name))
    else {
        return false;
    };
    let mut visited_references = HashSet::new();

    loop {
        if property_schema.get("writeOnly").and_then(Value::as_bool) == Some(true) {
            return true;
        }

        let Some(reference) = property_schema.get("$ref").and_then(Value::as_str) else {
            return false;
        };
        let Some(pointer) = reference.strip_prefix('#') else {
            return false;
        };
        if !visited_references.insert(pointer) {
            return false;
        }
        let Some(resolved_schema) = schema.pointer(pointer) else {
            return false;
        };
        property_schema = resolved_schema;
    }
}

/// Validates the properties of a resource against its schema.
///
/// # Arguments
///
/// * `properties` - The properties of the resource to validate.
/// * `schema` - The schema to validate against.
///
/// # Returns
///
/// * `Result<(), DscError>` - Ok if valid, Err with message if invalid.
///
/// # Errors
///
/// * `DscError` - Error if the schema is invalid
pub fn validate_properties(resource: &dyn ResourceInvoke, properties: &Value, context: &Context) -> Result<(), DscError> {
    if let Some(dsc_resource) = resource.as_dsc_resource()
        && dsc_resource.as_config_resource()?.is_some() {
        let input = if properties.is_null() { String::new() } else { properties.to_string() };
        resource.validate(&input, context)?;
        return Ok(());
    }
    // if so, see if it implements validate via the resource manifest
    let type_name = resource.type_name();
    let sensitive = context.has_sensitive_expression_inputs()
        || crate::configure::has_unclassified_input_envelope(resource)
        || crate::parser::Statement::new()?.value_may_use_sensitive_inputs(properties, context);
    let validate = |schema: &Value| {
        validate_json_with_diagnostics(&type_name, schema, properties, |value| {
            if sensitive {
                Value::String(SECURE_VALUE_REDACTED.to_string())
            } else {
                redact_expression_inputs(value, schema)
            }
        })
    };
    if let Some(schema) = &resource.schema_as_map() {
        debug!("{}: {type_name} ", t!("dscresources.dscresource.validatingAgainstSchema"));
        let schema = serde_json::to_value(schema)?;
        return validate(&schema);
    }
    if resource.kind() == ResourceKind::Action && properties.is_null() {
        // an action without an input schema expects no input
        return Ok(());
    }
    if let Some(manifest) = resource.manifest() {
        if let Ok(manifest) = manifest.as_resource_manifest() && manifest.validate.is_some() {
            debug!("{}: {type_name} ", t!("dscresources.dscresource.resourceImplementsValidate"));
            let resource_config = properties.to_string();
            let result = resource.validate(&resource_config, context)?;
            if !result.valid {
                let reason = if sensitive || context.sensitive_invocation_arguments.load(std::sync::atomic::Ordering::Relaxed)
                    || resource.as_dsc_resource().is_none_or(|resource| {
                        command_resource::validation_input_diagnostics(resource, &resource_config, context, false) != *properties
                    }) {
                    t!("dscresources.commandResource.sensitiveSchemaErrorMessage").to_string()
                } else {
                    result.reason.unwrap_or(t!("dscresources.dscresource.noReason").to_string())
                };
                return Err(DscError::Validation(format!("{}: {type_name} {reason}", t!("dscresources.dscresource.resourceValidationFailed"))));
            }
            return Ok(())
        }
        // use schema validation
        trace!("{}: {type_name}", t!("dscresources.dscresource.resourceDoesNotImplementValidate"));
        let schema = match resource.schema(context) {
            Ok(schema) => schema,
            Err(DscError::SchemaNotAvailable(_)) =>
                return Err(DscError::Validation(format!("{}: {type_name}", t!("dscresources.dscresource.noSchemaOrValidate")))),
            Err(err) => return Err(err),
        };
        let schema = serde_json::from_str(&schema)?;
        return validate(&schema)
    }
    Err(DscError::Validation(format!("{}: {type_name}", t!("dscresources.dscresource.noManifest"))))
}

/// Validate the JSON against the schema.
///
/// # Arguments
///
/// * `source` - The source of the JSON
/// * `schema` - The schema to validate against
/// * `json` - The JSON to validate
///
/// # Returns
///
/// Nothing on success.
///
/// # Errors
///
/// * `DscError` - The JSON is invalid
pub fn validate_json(source: &str, schema: &Value, json: &Value) -> Result<(), DscError> {
    validate_json_with_diagnostics(source, schema, json, |value| redact_expression_inputs(value, schema))
}

#[test]
fn configuration_validation_masks_object_expressions_with_sensitive_fields() {
    use serde_json::json;
    let schema = json!({"properties": {"settings": {
        "type": "object", "properties": {"token": {"writeOnly": true}}
    }}});
    for value in [
        json!("[createObject('token', 'private-canary')]"),
        json!("[[createObject('token', 'private-canary')]"),
        json!("private-canary-suffix"),
        json!([{"token": "private-canary"}]),
    ] {
        let input = json!({"settings": value});
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("/settings"), "{error}");
        assert!(!error.contains("private-canary"), "{error}");
        assert_eq!(redact_expression_inputs(&input, &schema)["settings"], SECURE_VALUE_REDACTED);
    }
}

pub(crate) fn validate_json_with_diagnostics(
    source: &str, schema: &Value, json: &Value, diagnostic_view: impl Fn(&Value) -> Value,
) -> Result<(), DscError> {
    debug!("{}: {source}", t!("dscresources.dscresource.validatingSchema"));
    trace!("{}", t!("dscresources.dscresource.json", json = diagnostic_view(json)));
    trace!("{}", t!("dscresources.dscresource.schema", schema = schema));
    let compiled_schema = match Validator::new(schema) {
        Ok(compiled_schema) => compiled_schema,
        Err(err) => {
            return Err(DscError::Validation(format!("{}: {err}", t!("dscresources.dscresource.failedToCompileSchema"))));
        }
    };

    if let Err(err) = compiled_schema.validate(json) {
        return Err(DscError::Validation(format!("{}: '{source}' {}", t!("dscresources.dscresource.validationFailed"),
            schema_error_with_diagnostic_view(&err, json, &diagnostic_view(json)))));
    }

    Ok(())
}

#[cfg(test)]
mod jsonrpc_tests {
    use super::*;

    #[test]
    fn adapter_wrapper_inherits_only_document_reuse_restriction() {
        for document_reuse in [false, true] {
            let mut context = Context::new();
            context.reuse_resources = document_reuse;
            context.reuse_resource = false;
            context.config_root = Some(PathBuf::from("document-root"));
            context.config_resource_stack.push(("Test/ConfigResource".to_string(), "1.0.0".to_string()));
            let mut resource = DscResource::new();
            resource.type_name = "Adapted/JsonRpcOne".parse().unwrap();
            let wrapper = resource.create_config_for_adapter(
                &"Test/JsonRpcAdapter".parse().unwrap(), "{}", &context,
            ).unwrap();
            assert_eq!(wrapper.context.reuse_resources, document_reuse);
            assert!(wrapper.context.reuse_resource);
            assert_eq!(wrapper.context.config_root, context.config_root);
            assert_eq!(wrapper.context.config_resource_stack, context.config_resource_stack);
            assert!(!std::sync::Arc::ptr_eq(&wrapper.context.resource_processes, &context.resource_processes));
        }
    }
}

/// Compares two arrays independent of order
fn is_same_array(expected: &[Value], actual: &[Value], log_changes: bool) -> bool {
    if expected.len() != actual.len() {
        if log_changes {
            info!("{}", t!("dscresources.dscresource.diffArraySize"));
        }
        return false;
    }

    for item in expected {
        if !array_contains(actual, item, log_changes) {
            if log_changes {
                info!("{}", t!("dscresources.dscresource.diffMissingItem"));
            }
            return false;
        }
    }

    true
}

fn array_contains(array: &[Value], find: &Value, log_changes: bool) -> bool {
    for item in array {
        if find.is_boolean() && item.is_boolean() && find.as_bool().unwrap() == item.as_bool().unwrap() {
            return true;
        }

        if find.is_f64() && item.is_f64() && (find.as_f64().unwrap() - item.as_f64().unwrap()).abs() < 0.1 {
            return true;
        }

        if find.is_i64() && item.is_i64() && find.as_i64().unwrap() == item.as_i64().unwrap() {
            return true;
        }

        if find.is_null() && item.is_null() {
            return true;
        }

        if find.is_number() && item.is_number() && find.as_number().unwrap() == item.as_number().unwrap() {
            return true;
        }

        if find.is_string() && item.is_string() && find.as_str().unwrap() == item.as_str().unwrap() {
            return true;
        }

        if find.is_u64() && item.is_u64() && find.as_u64().unwrap() == item.as_u64().unwrap() {
            return true;
        }

        if find.is_object() && item.is_object() {
            let obj_diff = get_diff_impl(find, item, None, log_changes);
            if obj_diff.is_empty() {
                return true;
            }
        }

        if find.is_array() && item.is_array() && is_same_array(item.as_array().unwrap(), find.as_array().unwrap(), log_changes) {
            return true;
        }
    }

    false
}

fn convert_input_to_map(input: &str) -> Result<Map<String, Value>, DscError> {
    if input.is_empty() {
        return Ok(Map::new());
    }

    match serde_json::from_str::<Map<String, Value>>(input) {
        Ok(map) => Ok(map),
        Err(err) => {
            Err(DscError::Validation(t!("dscresources.dscresource.invalidPropertiesJson", err = err).to_string()))
        }
    }
}

#[test]
fn same_array() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"}), json!(null)];
    let array_two = vec![json!("a"), json!(1), json!({"a":"b"}), json!(null)];
    assert_eq!(is_same_array(&array_one, &array_two, true), true);
}

#[test]
fn same_array_out_of_order() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(true), json!({"a":"b"})];
    let array_two = vec![json!({"a":"b"}), json!("a"), json!(true)];
    assert_eq!(is_same_array(&array_one, &array_two, true), true);
}

#[test]
fn different_array() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"})];
    let array_two = vec![json!({"a":"b"}), json!("a"), json!(2)];
    assert_eq!(is_same_array(&array_one, &array_two, true), false);
}

#[test]
fn different_array_sizes() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"})];
    let array_two = vec![json!({"a":"b"}), json!("a")];
    assert_eq!(is_same_array(&array_one, &array_two, true), false);
}

#[test]
fn array_with_multiple_objects_with_actual_superset() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"}), json!({"c":"d"})];
    let array_two = vec![json!("a"), json!(1), json!({"c":"d", "a":"b"}), json!({"c":"d"})];
    assert_eq!(is_same_array(&array_one, &array_two, true), true);
}

#[test]
fn array_with_multiple_objects_with_expected_superset() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b", "c":"d"}), json!({"c":"d"})];
    let array_two = vec![json!("a"), json!(1), json!({"a":"b"}), json!({"c":"d"})];
    assert_eq!(is_same_array(&array_one, &array_two, true), false);
}

#[test]
fn array_with_duplicates_out_of_order() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"}), json!({"a":"b"})];
    let array_two = vec![json!({"a":"b"}), json!("a"), json!(1), json!({"a":"b"})];
    assert_eq!(is_same_array(&array_one, &array_two, true), true);
}

#[test]
fn same_array_with_nested_array() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"}), json!(vec![json!("a"), json!(1)])];
    let array_two = vec![json!("a"), json!(1), json!({"a":"b"}), json!(vec![json!("a"), json!(1)])];
    assert_eq!(is_same_array(&array_one, &array_two, true), true);
}

#[test]
fn different_array_with_nested_array() {
    use serde_json::json;
    let array_one = vec![json!("a"), json!(1), json!({"a":"b"}), json!(vec![json!("a"), json!(1)])];
    let array_two = vec![json!("a"), json!(1), json!({"a":"b"}), json!(vec![json!("a"), json!(2)])];
    assert_eq!(is_same_array(&array_one, &array_two, true), false);
}

#[test]
fn diff_with_schema_default_matches_expected() {
    use serde_json::json;
    let expected = json!({"name": "test", "enabled": true});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "enabled": { "type": "boolean", "default": true }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert!(diff.is_empty(), "Expected no diff when expected matches schema default, got: {diff:?}");
}

#[test]
fn diff_with_schema_default_differs_from_expected() {
    use serde_json::json;
    let expected = json!({"name": "test", "enabled": false});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "enabled": { "type": "boolean", "default": true }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["enabled".to_string()]);
}

#[test]
fn diff_with_schema_no_default_reports_missing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "enabled": true});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "enabled": { "type": "boolean" }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["enabled".to_string()]);
}

#[test]
fn diff_with_schema_write_only_ignores_differing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "action": "remove"});
    let actual = json!({"name": "test", "action": "ignore"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "action": { "type": "string", "writeOnly": true }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert!(diff.is_empty(), "Expected write-only property to be ignored, got: {diff:?}");
}

#[test]
fn diff_with_schema_write_only_ignores_missing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "action": "remove"});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "action": { "type": "string", "writeOnly": true }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert!(diff.is_empty(), "Expected write-only property to be ignored, got: {diff:?}");
}

#[test]
fn diff_with_schema_write_only_local_ref_ignores_missing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "action": "remove"});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "action": { "$ref": "#/$defs/action" }
        },
        "$defs": {
            "action": { "type": "string", "writeOnly": true }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert!(diff.is_empty(), "Expected referenced write-only property to be ignored, got: {diff:?}");
}

#[test]
fn diff_with_schema_nested_external_ref_falls_back_to_normal_comparison() {
    use serde_json::json;
    let expected = json!({"nested": {"value": "expected"}});
    let actual = json!({"nested": {"value": "actual"}});
    let schema = json!({
        "type": "object",
        "properties": {
            "nested": { "$ref": "https://example.com/nested.schema.json" }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["nested".to_string()]);
}

#[test]
fn diff_with_schema_nested_cyclic_ref_falls_back_to_normal_comparison() {
    use serde_json::json;
    let expected = json!({"nested": {"value": "expected"}});
    let actual = json!({"nested": {"value": "actual"}});
    let schema = json!({
        "type": "object",
        "properties": {
            "nested": { "$ref": "#/$defs/first" }
        },
        "$defs": {
            "first": { "$ref": "#/$defs/second" },
            "second": { "$ref": "#/$defs/first" }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["nested".to_string()]);
}

#[test]
fn diff_with_schema_nested_missing_ref_falls_back_to_normal_comparison() {
    use serde_json::json;
    let expected = json!({"nested": {"value": "expected"}});
    let actual = json!({"nested": {"value": "actual"}});
    let schema = json!({
        "type": "object",
        "properties": {
            "nested": { "$ref": "#/$defs/missing" }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["nested".to_string()]);
}

#[test]
fn diff_with_schema_write_only_false_reports_missing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "action": "remove"});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "action": { "type": "string", "writeOnly": false }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert_eq!(diff, vec!["action".to_string()]);
}

#[test]
fn diff_without_schema_reports_missing_property() {
    use serde_json::json;
    let expected = json!({"name": "test", "enabled": true});
    let actual = json!({"name": "test"});
    let diff = get_diff_with_schema(&expected, &actual, None);
    assert_eq!(diff, vec!["enabled".to_string()]);
}

#[test]
fn schema_redaction_masks_unevaluated_properties_and_object_expressions() {
    let schema = serde_json::json!({"unevaluatedProperties": {"writeOnly": true}});
    let literal = serde_json::json!({"credential": "private-canary"});
    let redacted = serde_json::json!({"credential": SECURE_VALUE_REDACTED});
    assert_eq!(redact_with_schema(&literal, &schema), redacted);
    assert_eq!(redact_expression_inputs(&literal, &schema), redacted);
    let expression = serde_json::json!("[createObject('credential', 'private-canary')]");
    assert_eq!(redact_expression_inputs(&expression, &schema), SECURE_VALUE_REDACTED);
}

#[test]
fn schema_redaction_masks_unevaluated_items_and_dependency_expressions() {
    use serde_json::json;
    for (schema, literal, expected, expression) in [
        (
            json!({"unevaluatedItems": {"writeOnly": true}}),
            json!(["private-canary"]),
            json!([SECURE_VALUE_REDACTED]),
            "[createArray('private-canary')]",
        ),
        (
            json!({"dependentSchemas": {"trigger": {"properties": {"token": {"writeOnly": true}}}}}),
            json!({"trigger": true, "token": "private-canary"}),
            json!({"trigger": true, "token": SECURE_VALUE_REDACTED}),
            "[createObject('trigger', true, 'token', 'private-canary')]",
        ),
    ] {
        assert_eq!(redact_with_schema(&literal, &schema), expected);
        assert_eq!(redact_expression_inputs(&literal, &schema), expected);
        assert_eq!(redact_expression_inputs(&json!(expression), &schema), SECURE_VALUE_REDACTED);
    }
}

#[test]
fn schema_redaction_preserves_wrappers_and_resolves_recursive_compositions() {
    use serde_json::json;
    let schema = json!({
        "$defs": {
            "secret": {"type": "integer", "writeOnly": true},
            "node": {
                "allOf": [{"$ref": "#/$defs/node"}],
                "properties": {
                    "password": {"anyOf": [{"$ref": "#/$defs/secret"}]},
                    "child": {"$ref": "#/$defs/node"}
                }
            }
        },
        "properties": {
            "known": {"type": "integer"},
            "node": {"$ref": "#/$defs/node"}
        }
    });
    let input = json!({
        "known": {"secureString": "canary-string"},
        "unknown": {"secureObject": {"password": "canary-object"}},
        "node": {"password": "canary-parent", "child": {"password": "canary-child"}}
    });
    let output = redact_with_schema(&input, &schema);
    assert_eq!(output, json!({
        "known": SECURE_VALUE_REDACTED,
        "unknown": SECURE_VALUE_REDACTED,
        "node": {"password": SECURE_VALUE_REDACTED, "child": {"password": SECURE_VALUE_REDACTED}}
    }));
}

#[test]
fn schema_validation_errors_redact_referenced_sensitive_values() {
    use serde_json::json;
    for keyword in ["allOf", "anyOf", "oneOf"] {
        let schema = json!({
            "$defs": {"secret": {"type": "integer", "writeOnly": true}},
            "properties": {"password": {keyword: [{"$ref": "#/$defs/secret"}]}}
        });
        let input = json!({"password": "validation-canary"});
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("validation-canary"), "{error}");
    }
}

#[test]
fn schema_redaction_reuses_visits_for_overlapping_recursive_patterns() {
    use serde_json::json;
    let schema = json!({
        "$defs": {"node": {
            "properties": {"secret": {"writeOnly": true}},
            "patternProperties": {
                "^child": {"$ref": "#/$defs/node"},
                "child$": {"$ref": "#/$defs/node"}
            }
        }},
        "$ref": "#/$defs/node"
    });
    let mut value = json!({"secret": "nested-canary", "name": "public"});
    let mut expected = json!({"secret": SECURE_VALUE_REDACTED, "name": "public"});
    for _ in 0..24 {
        value = json!({"child": value});
        expected = json!({"child": expected});
    }
    assert_eq!(redact_with_schema(&value, &schema), expected);
}

#[test]
fn schema_redaction_applies_dynamic_properties_without_masking_public_matches() {
    let schema = serde_json::json!({
        "$defs": {"secret": {"type": "integer", "writeOnly": true}},
        "properties": {"known": {}, "secretToken": {}},
        "patternProperties": {
            "Token$": {},
            "^(?=secret)": {"$ref": "#/$defs/secret"}
        },
        "additionalProperties": {"$ref": "#/$defs/secret"}
    });
    let input = serde_json::json!({
        "known": "public-1",
        "publicToken": "public-2",
        "secretToken": "overlap-canary",
        "KNOWN": "additional-canary"
    });
    assert_eq!(redact_with_schema(&input, &schema), serde_json::json!({
        "known": "public-1",
        "publicToken": "public-2",
        "secretToken": SECURE_VALUE_REDACTED,
        "KNOWN": SECURE_VALUE_REDACTED
    }));
    for (property, canary) in [("secretToken", "overlap-canary"), ("KNOWN", "additional-canary")] {
        let error = validate_json("test", &schema, &serde_json::json!({property: canary})).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains(canary), "{error}");
    }
}

#[test]
fn schema_redaction_masks_recursive_references_in_dynamic_properties() {
    use serde_json::json;
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2019-09/schema",
        "$recursiveAnchor": true,
        "properties": {"secret": {"type": "integer", "writeOnly": true}, "name": {}},
        "patternProperties": {"^child": {"$recursiveRef": "#"}}
    });
    let input = json!({"name": "public", "child1": {"secret": "nested-canary"}});
    assert_eq!(redact_with_schema(&input, &schema), json!({"name": "public", "child1": SECURE_VALUE_REDACTED}));
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(!error.contains("nested-canary"), "{error}");
    assert!(error.contains("/child1"), "{error}");
}

#[test]
fn authored_schema_trace_payload_redacts_dynamic_references_and_dependencies() {
    use serde_json::json;
    for (schema, input) in authored_schema_redaction_cases() {
        let mut expected = input.clone();
        expected["token"] = json!(SECURE_VALUE_REDACTED);
        assert_eq!(redact_with_schema(&input, &schema), expected, "{schema}");
    }

    let schema = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "dependencies": {"trigger": ["token"]}
    });
    let input = json!({"trigger": true, "token": "public-value"});
    assert_eq!(redact_with_schema(&input, &schema), input);
    assert!(validate_json("test", &schema, &json!({"trigger": true})).is_err());
}

#[test]
fn authored_schema_validation_errors_redact_dynamic_references_and_dependencies() {
    use serde_json::json;
    for (schema, input) in authored_schema_redaction_cases() {
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("instance path '/token'"), "{error}");
        assert!(error.contains("/type"), "{error}");
        assert!(!error.contains("private-canary"), "{error}");

        let mut input = input;
        input["token"] = json!(42);
        validate_json("test", &schema, &input).unwrap();
    }
}

#[cfg(test)]
fn authored_schema_redaction_cases() -> [(Value, Value); 4] {
    use serde_json::json;
    let sensitive = json!({"properties": {"token": {"type": "integer", "writeOnly": true}}});
    [
        (json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$defs": {"secret": {"$dynamicAnchor": "secret", "type": "integer", "writeOnly": true}},
            "properties": {"token": {"$dynamicRef": "#secret"}}
        }), json!({"token": "private-canary", "name": "public-value"})),
        (json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "dependentSchemas": {"trigger": sensitive}
        }), json!({"trigger": true, "token": "private-canary", "name": "public-value"})),
        (json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "properties": {"token": {"type": "integer"}},
            "dependentSchemas": {"absentTrigger": sensitive}
        }), json!({"token": "private-canary", "name": "public-value"})),
        (json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "dependencies": {"trigger": sensitive, "name": ["trigger"]}
        }), json!({"trigger": true, "token": "private-canary", "name": "public-value"})),
    ]
}

#[test]
fn schema_redaction_preserves_embedded_resource_scope() {
    use serde_json::json;
    for (reference, nested_input, expected) in [
        ("https://example.test/inner.json", json!({"password": "scope-canary", "name": "example"}),
            json!({"password": SECURE_VALUE_REDACTED, "name": "example"})),
        ("#/$defs/inner", json!({"password": "scope-canary", "name": "example"}),
            json!({"password": SECURE_VALUE_REDACTED, "name": "example"})),
        ("#/$defs/inner/properties/password", json!("scope-canary"), json!(SECURE_VALUE_REDACTED)),
    ] {
        let schema = json!({
            "$id": "https://example.test/outer.json",
            "$defs": {
                "secret": {"type": "integer"},
                "inner": {
                    "$id": "https://example.test/inner.json",
                    "$defs": {"secret": {"type": "integer", "writeOnly": true}},
                    "properties": {"password": {"$ref": "#/$defs/secret"}, "name": {"type": "string"}}
                }
            },
            "properties": {"nested": {"$ref": reference}}
        });
        let input = json!({"nested": nested_input});
        assert_eq!(redact_with_schema(&input, &schema), json!({"nested": expected}));
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("scope-canary"), "{error}");
    }
}

#[test]
fn schema_redaction_resolves_site_relative_references_in_current_origin() {
    use serde_json::json;
    let schema = json!({
        "$id": "https://public.test/outer.json",
        "$defs": {
            "public": {"$id": "https://public.test/secret.json", "type": "integer"},
            "private": {"$id": "https://private.test/secret.json", "type": "integer", "writeOnly": true},
            "inner": {
                "$id": "https://private.test/inner.json",
                "properties": {"password": {"$ref": "/secret.json"}}
            }
        },
        "properties": {"nested": {"$ref": "https://private.test/inner.json"}}
    });
    let input = json!({"nested": {"password": "origin-canary"}});
    assert_eq!(redact_with_schema(&input, &schema), json!({"nested": {"password": SECURE_VALUE_REDACTED}}));
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(error.contains("redacted"), "{error}");
    assert!(!error.contains("origin-canary"), "{error}");
}

#[test]
fn config_diagnostics_mask_wrong_shaped_sensitive_containers() {
    use serde_json::json;
    let input = json!({"settings": "private-container", "public": "public-value"});
    for keywords in [
        json!({"type": ["object", "null"], "properties": {"token": {"writeOnly": true}}}),
        json!({"properties": {"token": {"writeOnly": true}}}),
        json!({"type": ["array", "null"], "items": {"writeOnly": true}}),
        json!({"items": {"writeOnly": true}}),
    ] {
        let schema = json!({"properties": {"settings": keywords}});
        let diagnostic = redact_with_schema(&input, &schema);
        assert_eq!(diagnostic, json!({"settings": SECURE_VALUE_REDACTED, "public": "public-value"}));
    }
}

#[test]
fn schema_redaction_applies_contains_to_every_array_element() {
    use serde_json::json;
    for (contains, input, expected) in [
        (
            json!({"type": "integer", "writeOnly": true}),
            json!(["contains-first-canary", "contains-second-canary"]),
            json!([SECURE_VALUE_REDACTED, SECURE_VALUE_REDACTED]),
        ),
        (
            json!({"type": "object", "properties": {"password": {"type": "integer", "writeOnly": true}}}),
            json!([{"name": "public", "password": "contains-nested-canary"}]),
            json!([{"name": "public", "password": SECURE_VALUE_REDACTED}]),
        ),
    ] {
        let schema = json!({"type": "array", "contains": contains});
        assert_eq!(redact_with_schema(&input, &schema), expected);
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("canary"), "{error}");
    }
}

#[test]
fn schema_redaction_applies_positional_and_remaining_array_schemas() {
    use serde_json::json;
    for (dialect, prefix, remaining) in [
        ("https://json-schema.org/draft/2020-12/schema", "prefixItems", "items"),
        ("http://json-schema.org/draft-07/schema#", "items", "additionalItems"),
    ] {
        let schema = json!({
            "$schema": dialect,
            "type": "array",
            prefix: [{"type": "string"}, {"type": "integer", "writeOnly": true}],
            remaining: {"type": "integer", "writeOnly": true}
        });
        let input = json!(["public", "tuple-canary", "remaining-canary", "last-canary"]);
        assert_eq!(redact_with_schema(&input, &schema), json!([
            "public", SECURE_VALUE_REDACTED, SECURE_VALUE_REDACTED, SECURE_VALUE_REDACTED
        ]));
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("canary"), "{error}");
    }
}

#[test]
fn bundled_configuration_redaction_preserves_public_errors_and_sensitive_paths() {
    use crate::schemas::dsc_repo::{RecognizedSchemaVersion, SchemaForm, SchemaUriPrefix};
    use serde_json::json;
    let mut schema = serde_json::to_value(Configuration::generate_schema(
        RecognizedSchemaVersion::default(), SchemaForm::Bundled, SchemaUriPrefix::AkaDotMs,
    )).unwrap();
    let mut input = json!({
        "$schema": Configuration::default_schema_id_uri(),
        "resources": [{"name": 42, "type": "Test/Example"}]
    });
    assert_eq!(redact_with_schema(&input, &schema), input);
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(error.contains("42") && error.contains("string"), "{error}");
    assert!(!error.contains("redacted"), "{error}");

    schema["properties"]["credential"] = json!({"type": "string", "writeOnly": true});
    input["credential"] = json!("bundled-sibling-canary");
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(error.contains("instance path '/resources/0/name'"), "{error}");
    assert!(!error.contains("bundled-sibling-canary"), "{error}");
}

#[test]
fn schema_redaction_does_not_trust_legacy_ids_in_modern_definitions() {
    use serde_json::json;
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$defs": {
            "public": {
                "$schema": "http://json-schema.org/draft-04/schema#",
                "id": "https://example.test/public",
                "$id": "https://example.test/secret",
                "type": "string"
            },
            "secret": {
                "$schema": "http://json-schema.org/draft-04/schema#",
                "id": "https://example.test/secret",
                "type": "integer",
                "writeOnly": true
            }
        },
        "patternProperties": {"^credential": {"$ref": "https://example.test/secret"}}
    });
    let input = json!({"credential1": "mixed-draft-canary", "name": "public"});
    assert_eq!(redact_with_schema(&input, &schema), json!({
        "credential1": SECURE_VALUE_REDACTED, "name": "public"
    }));
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(error.contains("/credential1"), "{error}");
    assert!(!error.contains("mixed-draft-canary"), "{error}");
}

#[test]
fn schema_redaction_applies_all_case_insensitive_property_matches() {
    use serde_json::json;
    let schema = json!({
        "properties": {
            "Password": {"type": "string"},
            "password": {"type": "integer", "writeOnly": true}
        }
    });
    for name in ["Password", "password", "PASSWORD"] {
        let input = json!({name: "case-collision-canary"});
        assert_eq!(redact_with_schema(&input, &schema), json!({name: SECURE_VALUE_REDACTED}));
    }
    let error = validate_json("test", &schema, &json!({"password": "case-collision-canary"})).unwrap_err().to_string();
    assert!(!error.contains("case-collision-canary"), "{error}");
}

#[test]
fn response_redaction_preserves_states_with_secure_looking_property_names() {
    use serde_json::json;
    for marker in ["secureString", "secureObject"] {
        let input = json!({
            "name": "example", marker: "ordinary-field",
            "credential": {"secureString": "response-canary"}
        });
        assert_eq!(redact(&input), json!({
            "name": "example", marker: "ordinary-field", "credential": SECURE_VALUE_REDACTED
        }));
        assert_eq!(redact_with_schema(&input, &json!({})), json!(SECURE_VALUE_REDACTED));
    }
}

#[test]
fn schema_redaction_masks_unresolved_encoded_pointers_and_anchors() {
    use serde_json::json;
    for reference in ["#/$defs/secret%20value", "#secret"] {
        let schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$defs": {
                "secret value": {"$anchor": "secret", "type": "integer", "writeOnly": true},
                "secret%20value": {"type": "integer"}
            },
            "properties": {"password": {"$ref": reference}, "name": {"type": "string"}}
        });
        let input = json!({"password": "unresolved-reference-canary", "name": "example"});
        assert_eq!(redact_with_schema(&input, &schema), json!({
            "password": SECURE_VALUE_REDACTED, "name": "example"
        }));
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("unresolved-reference-canary"), "{error}");
    }
}

#[test]
fn validation_redacts_malformed_wrappers_and_unicode_sensitive_names() {
    use serde_json::json;
    for marker in ["secureString", "secureObject"] {
        let schema = json!({"properties": {"value": {"type": "integer"}}});
        let input = json!({"value": {marker: "malformed-wrapper-canary", "extra": true}});
        assert!(!redact_with_schema(&input, &schema).to_string().contains("canary"));
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(!error.contains("canary"), "{error}");
    }
    for (name, variant) in [("Cl\u{e9}", "CL\u{c9}"), ("Stra\u{df}e", "STRASSE"), ("\u{212a}ey", "key")] {
        let schema = json!({"additionalProperties": false, "properties": {name: {"type": "string", "writeOnly": true}}});
        let input = json!({variant: "unicode-canary"});
        assert!(!redact_with_schema(&input, &schema).to_string().contains("unicode-canary"));
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(!error.contains("unicode-canary"), "{error}");
    }
}

#[test]
fn sensitive_validation_errors_identify_unrelated_failures_without_wrapper_advice() {
    use serde_json::json;
    let schema = json!({
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": {"type": "string"},
            "count": {"type": "integer"},
            "credential": {"type": "object", "writeOnly": true}
        }
    });
    for credential in [json!({"secureString": "wrapper-canary"}), json!({"password": "credential-canary"})] {
        for (input, instance_path, schema_path) in [
            (json!({"name": "test", "count": "bad", "credential": credential}), "/count", "/properties/count/type"),
            (json!({"credential": credential}), "", "/required"),
        ] {
            let error = validate_json("test", &schema, &input).unwrap_err().to_string();
            assert!(error.contains(&format!("instance path '{instance_path}'")), "{error}");
            assert!(error.contains(&format!("schema path '{schema_path}'")), "{error}");
            assert!(!error.contains("use '.secureString'"), "{error}");
            assert!(!error.contains("canary"), "{error}");
        }
    }
    let schema = json!({"properties": {"credential": {"type": "string"}}});
    let input = json!({"credential": {"secureString": "incompatible-wrapper-canary"}});
    let error = validate_json("test", &schema, &input).unwrap_err().to_string();
    assert!(error.contains("use '.secureString'"), "{error}");
    assert!(error.contains("instance path '/credential'"), "{error}");
    assert!(!error.contains("incompatible-wrapper-canary"), "{error}");
}

#[test]
fn sensitive_validation_errors_preserve_safe_property_names() {
    use serde_json::json;
    let schema = json!({
        "type": "object", "required": ["name"], "additionalProperties": false,
        "properties": {"name": {"type": "string"}, "credential": {"writeOnly": true}}
    });
    for (input, name, schema_path) in [
        (json!({"credential": "sibling-canary"}), "name", "/required"),
        (json!({"name": "test", "PascalName": "public", "credential": "sibling-canary"}), "PascalName", "/additionalProperties"),
    ] {
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains(name), "{error}");
        assert!(error.contains("instance path ''"), "{error}");
        assert!(error.contains(&format!("schema path '{schema_path}'")), "{error}");
        assert!(!error.contains("sibling-canary"), "{error}");
    }
}

#[test]
fn sensitive_validation_paths_do_not_reveal_keys_inside_redacted_objects() {
    use serde_json::json;
    for (credential_schema, schema_path) in [
        (json!({"writeOnly": true, "type": "object", "additionalProperties": {"type": "integer"}}), "/additionalProperties/type"),
        (json!({"writeOnly": true, "type": "object", "additionalProperties": false}), "/additionalProperties"),
        (json!({"writeOnly": true, "type": "object", "required": ["private-missing-key-canary"]}), "/required"),
    ] {
        let schema = json!({"properties": {"credential": credential_schema}});
        let input = json!({"credential": {"private-key-canary": "private-value-canary"}});
        let error = validate_json("test", &schema, &input).unwrap_err().to_string();
        assert!(error.contains("instance path '/credential'"), "{error}");
        assert!(error.contains(&format!("schema path '/properties/credential{schema_path}'")), "{error}");
        assert!(!error.contains("canary"), "{error}");
    }
}

#[test]
fn diff_with_schema_default_integer() {
    use serde_json::json;
    let expected = json!({"name": "test", "count": 5});
    let actual = json!({"name": "test"});
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "count": { "type": "integer", "default": 5 }
        }
    });
    let diff = get_diff_with_schema(&expected, &actual, Some(&schema));
    assert!(diff.is_empty(), "Expected no diff when expected matches schema default integer, got: {diff:?}");
}
