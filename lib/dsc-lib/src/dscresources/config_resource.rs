// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{collections::HashSet, path::Path};

use rust_i18n::t;
use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    DscError,
    configure::{
        Configurator, invoke_resource_property_expressions, validate_parameter_type,
        config_doc::{Configuration, DataType, ExecutionKind, Output, ValueOrCopy},
        config_result::ResourceSetResult,
        constraints::{check_allowed_values, check_length, check_number_limits},
        context::{Context, ConfigResourceOutcome},
    },
    progress::ProgressFormat,
    parser::Statement,
    resources::invoke_result::{
        DeleteResult, DeleteResultKind, DeleteWhatIfResult, ExportResult, GetResult, ResourceGetResponse,
        ResourceSetResponse, ResourceTestResponse, SetResult, TestResult, get_in_desired_state,
    },
    schemas::{dsc_repo::DscRepoSchema, transforms::idiomaticize_string_enum},
    types::{FullyQualifiedTypeName, ResourceVersion, TagList},
    util::{contains_secure_value, is_secure_value, resource_id},
};

use super::{dscresource::{DscResource, ImplementedAs, ResourceCapability}, resource_manifest::Kind};

pub(crate) const CONFIG_RESOURCE_STACK_ENV: &str = "DSC_CONFIG_RESOURCE_STACK";

/// The canonical property that says whether an instance should exist.
const EXIST_PROPERTY: &str = "_exist";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline, transform = idiomaticize_string_enum)]
pub enum ConfigResourceOperation {
    Get,
    Set,
    Test,
    Delete,
    Export,
}

impl ConfigResourceOperation {
    /// The name of the operation as it's written in the manifest.
    fn name(&self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Set => "set",
            Self::Test => "test",
            Self::Delete => "delete",
            Self::Export => "export",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "manifest", folder_path = "configResource")]
#[schemars(transform = Self::transform_export_schema_uris, transform = Self::transform_schema_docs)]
pub struct ConfigResourceManifest {
    #[serde(rename = "type")]
    pub type_name: FullyQualifiedTypeName,
    pub version: ResourceVersion,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "TagList::is_empty")]
    pub tags: TagList,
    #[schemars(length(min = 1), extend("uniqueItems" = true))]
    pub operations: Vec<ConfigResourceOperation>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "configResource", folder_path = "configResource", should_bundle = true)]
#[schemars(
    transform = Self::config_resource_schema,
    transform = Self::transform_export_schema_uris,
    transform = Self::transform_schema_docs
)]
pub struct ConfigResource {
    pub manifest: ConfigResourceManifest,
    #[serde(flatten)]
    pub configuration: Configuration,
}

impl ConfigResource {
    fn is_public_output(output: &Output) -> bool {
        !matches!(output.r#type, DataType::SecureString | DataType::SecureObject)
            && matches!(output.value_or_copy, ValueOrCopy::Value(_))
    }

    fn config_resource_schema(schema: &mut Schema) {
        if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            properties.insert("$schema".to_string(),
                Self::recognized_schema_uris_subschema(&mut schemars::SchemaGenerator::default()).to_value());
            if let Some(outputs) = properties.get_mut("outputs").and_then(Value::as_object_mut) {
                outputs.insert("type".to_string(), json!("object"));
                outputs.insert("minProperties".to_string(), json!(1));
            }
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.push(json!("outputs"));
        }
    }

    pub fn load(self, path: Option<&Path>) -> Result<DscResource, DscError> {
        if !Self::is_recognized_schema_uri(&self.configuration.schema)
            || self.manifest.operations.is_empty()
            || self.manifest.operations.iter().enumerate().any(|(i, op)| self.manifest.operations[..i].contains(op))
            || !self.configuration.outputs.as_ref().is_some_and(|outputs| outputs.values().any(Self::is_public_output))
        {
            return Err(DscError::InvalidManifest(t!("configResource.invalidDefinition").to_string()));
        }
        let exist_parameter = self.configuration.parameters.as_ref()
            .and_then(|parameters| parameters.get(EXIST_PROPERTY));
        if let Some(parameter) = exist_parameter {
            // DSC handles `_exist` itself for `delete`, so an author-handled `_exist` would be ambiguous.
            if self.handles_exist() {
                return Err(DscError::InvalidManifest(t!("configResource.existConflict", resource = self.manifest.type_name).to_string()));
            }
            if parameter.parameter_type != DataType::Bool {
                return Err(DscError::InvalidManifest(t!("configResource.existNotBoolean", resource = self.manifest.type_name).to_string()));
            }
        }
        self.resource_schema()?;
        let mut capabilities = Vec::new();
        for operation in &self.manifest.operations {
            match operation {
                ConfigResourceOperation::Get => capabilities.push(ResourceCapability::Get),
                ConfigResourceOperation::Set => {
                    // DSC simulates the nested configuration itself, so what-if always comes with set.
                    capabilities.extend([ResourceCapability::Set, ResourceCapability::SetWhatIf]);
                    if exist_parameter.is_some() {
                        capabilities.push(ResourceCapability::SetHandlesExist);
                    }
                },
                ConfigResourceOperation::Test => capabilities.push(ResourceCapability::Test),
                ConfigResourceOperation::Delete => capabilities.extend([ResourceCapability::Delete, ResourceCapability::DeleteWhatIf]),
                ConfigResourceOperation::Export => capabilities.push(ResourceCapability::Export),
            }
        }
        let mut resource = DscResource::new();
        resource.type_name.clone_from(&self.manifest.type_name);
        resource.version.clone_from(&self.manifest.version);
        resource.description.clone_from(&self.manifest.description);
        resource.author.clone_from(&self.manifest.author);
        resource.kind = Kind::ConfigResource;
        resource.implemented_as = Some(ImplementedAs::Configuration);
        resource.path = path.map(Path::to_path_buf);
        resource.directory = path.and_then(Path::parent).map(Path::to_path_buf);
        resource.capabilities = capabilities;
        resource.config_resource = Some(Box::new(self));
        Ok(resource)
    }

    /// Whether DSC handles the `_exist` property for this resource.
    ///
    /// A definition that declares `delete` accepts `_exist` without declaring it as a parameter.
    /// DSC removes it from the input and, when it's `false`, asks every child to not exist.
    fn handles_exist(&self) -> bool {
        self.manifest.operations.contains(&ConfigResourceOperation::Delete)
    }

    /// Whether a property name is accepted as input for this resource.
    fn accepts_input(&self, name: &str) -> bool {
        self.configuration.parameters.as_ref().is_some_and(|parameters| parameters.contains_key(name))
            || (name == EXIST_PROPERTY && self.handles_exist())
    }

    /// Remove the `_exist` property that DSC handles from the input and return its value.
    ///
    /// The input is left alone when the definition doesn't declare `delete`, because `_exist` is
    /// then either an ordinary parameter or an unknown property.
    ///
    /// # Returns
    ///
    /// Whether the instance is expected to exist, which is `true` when the property is omitted.
    ///
    /// # Errors
    ///
    /// Returns `DscError::Validation` when the value isn't a boolean.
    fn take_exist(&self, input: &mut Map<String, Value>) -> Result<bool, DscError> {
        if !self.handles_exist() {
            return Ok(true);
        }
        match input.remove(EXIST_PROPERTY) {
            None => Ok(true),
            Some(Value::Bool(exist)) => Ok(exist),
            Some(_) => Err(DscError::Validation(t!("configResource.existNotBoolean", resource = self.manifest.type_name).to_string())),
        }
    }

    pub(crate) fn resource_schema(&self) -> Result<Value, DscError> {
        fn property_schema(kind: &DataType) -> Value {
            match kind {
                DataType::String => json!({"type": "string"}),
                DataType::SecureString => json!({"type": "string", "writeOnly": true}),
                DataType::Int => json!({"type": "integer"}),
                DataType::Bool => json!({"type": "boolean"}),
                DataType::Object => json!({"type": "object"}),
                DataType::SecureObject => json!({"type": "object", "writeOnly": true}),
                DataType::Array => json!({"type": "array"}),
            }
        }
        let parameters: Map<String, Value> = self.configuration.parameters.iter().flat_map(|parameters|
            parameters.iter().map(|(name, parameter)| (name.clone(), property_schema(&parameter.parameter_type)))).collect();
        let outputs: Map<String, Value> = self.configuration.outputs.iter().flat_map(|outputs|
            // Skipped outputs have no public state; retain shared names only to validate their types.
            outputs.iter().filter(|(name, output)| parameters.contains_key(*name)
                || Self::is_public_output(output)).map(|(name, output)| {
                let schema = property_schema(&output.r#type);
                let schema = if matches!(output.value_or_copy, ValueOrCopy::Copy(_)) {
                    json!({"type": "array", "items": schema})
                } else { schema };
                (name.clone(), schema)
            })).collect();
        // Names only in `parameters` are write-only; names only in `outputs` are read-only.
        let mut properties = Map::new();
        for (name, schema) in &parameters {
            match outputs.get(name) {
                Some(output) if output == schema => { properties.insert(name.clone(), schema.clone()); },
                Some(_) => return Err(DscError::InvalidManifest(t!("configResource.schemaMismatch", property = name, resource = self.manifest.type_name).to_string())),
                None => {
                    let mut schema = schema.clone();
                    schema["writeOnly"] = json!(true);
                    properties.insert(name.clone(), schema);
                },
            }
        }
        for (name, schema) in &outputs {
            if !parameters.contains_key(name) {
                let mut schema = schema.clone();
                schema["readOnly"] = json!(true);
                properties.insert(name.clone(), schema);
            }
        }
        if self.handles_exist() {
            // DSC accepts `_exist` as input, so an output with that name is a read-write property.
            let exist = json!({"type": "boolean"});
            if outputs.get(EXIST_PROPERTY).is_some_and(|output| output != &exist) {
                return Err(DscError::InvalidManifest(t!("configResource.existNotBoolean", resource = self.manifest.type_name).to_string()));
            }
            properties.insert(EXIST_PROPERTY.to_string(), exist);
        }
        let parameters = properties;
        // Defaults and constraints govern input binding; conditional outputs can omit properties.
        Ok(json!({"type": "object", "properties": parameters, "additionalProperties": false}))
    }

    pub(crate) fn validate_input(&self, input: &str) -> Result<(), DscError> {
        fn has_expression(value: &Value) -> bool {
            match value {
                Value::String(value) => value.starts_with('[') && !value.starts_with("[[") && value.ends_with(']'),
                Value::Object(object) if !is_secure_value(value) => object.values().any(has_expression),
                Value::Array(values) => values.iter().any(has_expression),
                _ => false,
            }
        }

        let invalid = || DscError::Validation(t!("configResource.invalidInput", resource = self.manifest.type_name).to_string());
        let mut effective: Map<String, Value> = if input.is_empty() { Map::new() } else {
            serde_json::from_str(input).map_err(|_| invalid())?
        };
        // An unresolved `_exist` expression is checked when the resource runs.
        if self.handles_exist() && effective.get(EXIST_PROPERTY).is_some_and(has_expression) {
            effective.remove(EXIST_PROPERTY);
        }
        self.take_exist(&mut effective)?;
        let parameters = self.configuration.parameters.as_ref();
        if effective.keys().any(|name| !parameters.is_some_and(|parameters| parameters.contains_key(name))) {
            return Err(invalid());
        }
        if let Some(parameters) = parameters {
            for (name, parameter) in parameters {
                if !effective.contains_key(name) && let Some(default) = &parameter.default_value {
                    effective.insert(name.clone(), default.clone());
                }
                let Some(value) = effective.get_mut(name) else { return Err(invalid()) };
                if has_expression(value) {
                    continue;
                }
                if let Some(string) = value.as_str().and_then(|value| value.strip_prefix("[[")) {
                    *value = Value::String(format!("[{string}"));
                }
                let key = secure_parameter_key(&parameter.parameter_type);
                if is_secure_value(value) && let Some(inner) = key.and_then(|key| value.get(key)) {
                    *value = inner.clone();
                }
                let typed = if let Some(key) = key { json!({key: value}) } else { value.clone() };
                validate_parameter_type(name, &typed, &parameter.parameter_type).map_err(|_| invalid())?;
                check_length(name, value, parameter).map_err(|_| invalid())?;
                check_allowed_values(name, value, parameter).map_err(|_| invalid())?;
                check_number_limits(name, value, parameter).map_err(|_| invalid())?;
            }
        }
        Ok(())
    }

    pub(crate) fn evaluate_properties(&self, parser: &mut Statement, context: &Context, properties: Option<&Map<String, Value>>) -> Result<Option<Map<String, Value>>, DscError> {
        let parameters = self.configuration.parameters.as_ref();
        let mut result = invoke_resource_property_expressions(parser, context, properties, Some(&self.resource_schema()?), Some(&self.manifest.type_name))?;
        if let Some(properties) = &mut result {
            for (name, value) in properties {
                if let Some(key) = parameters.and_then(|parameters| parameters.get(name))
                    .and_then(|parameter| secure_parameter_key(&parameter.parameter_type))
                    && !is_secure_value(value) {
                    *value = json!({key: value.take()});
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn prepare(&self, resource: &DscResource, input: &str, parent: &Context) -> Result<Configurator, DscError> {
        self.prepare_instance(resource, input, parent).map(|(configurator, _)| configurator)
    }

    /// Create the nested configurator for an instance and bind its input to the parameters.
    ///
    /// When DSC handles `_exist` for the resource and the input sets it to `false`, every child
    /// instance is asked to not exist as well.
    ///
    /// # Returns
    ///
    /// The nested configurator and whether the instance is expected to exist.
    ///
    /// # Errors
    ///
    /// Returns an error when the invocation is recursive or the input doesn't bind to the
    /// parameters.
    fn prepare_instance(&self, resource: &DscResource, input: &str, parent: &Context) -> Result<(Configurator, bool), DscError> {
        let mut configuration = self.configuration.clone();
        configuration.schema = Configuration::default_schema_id_uri();
        let mut input: Map<String, Value> = if input.is_empty() { Map::new() } else { serde_json::from_str(input)? };
        let exist = self.take_exist(&mut input)?;
        if !exist {
            for child in &mut configuration.resources {
                child.properties.get_or_insert_with(Map::new).insert(EXIST_PROPERTY.to_string(), Value::Bool(false));
            }
        }
        let mut context = Context::new();
        context.inherited_sensitive_inputs = parent.has_sensitive_expression_inputs()
            || self.configuration.parameters.as_ref().is_some_and(|parameters| {
                parameters.iter().any(|(name, parameter)| (input.contains_key(name) || parameter.default_value.is_some())
                    && !self.configuration.outputs.as_ref().is_some_and(|outputs| {
                        outputs.get(name).is_some_and(Self::is_public_output)
                    }))
            });
        // Discovery runs while the configurator is constructed, so it has to know about a what-if
        // by then. Otherwise it installs children that aren't available yet.
        context.execution_type.clone_from(&parent.execution_type);
        context.dsc_version.clone_from(&parent.dsc_version);
        context.system_root.clone_from(&parent.system_root);
        context.security_context.clone_from(&parent.security_context);
        context.reuse_resources = parent.reuse_resources && parent.reuse_resource;
        context.config_resource_stack.clone_from(&parent.config_resource_stack);
        if context.config_resource_stack.is_empty() && let Some(stack) = std::env::var_os(CONFIG_RESOURCE_STACK_ENV) {
            let stack = stack.to_str().ok_or_else(||
                DscError::Validation(t!("configResource.invalidStack").to_string()))?;
            context.config_resource_stack = serde_json::from_str(stack)
                .map_err(|_| DscError::Validation(t!("configResource.invalidStack").to_string()))?;
        }
        let identity = (resource.type_name.to_string().to_lowercase(), resource.version.to_string());
        if context.config_resource_stack.contains(&identity) {
            return Err(DscError::Validation(t!("configResource.recursion", resource = resource.type_name).to_string()));
        }
        context.config_resource_stack.push(identity);
        context.config_root = resource.directory.clone().or_else(|| parent.config_root.clone());
        let mut configurator = Configurator::new_with_context(
            &serde_json::to_string(&configuration)?, ProgressFormat::None, context,
        )?;
        // Caller expressions already ran; unwrap secure transport values only for secure parameters.
        if let Some(parameters) = &configuration.parameters {
            for (name, value) in &mut input {
                if let Some(parameter) = parameters.get(name) {
                    let key = secure_parameter_key(&parameter.parameter_type);
                    if let Some(inner) = key.filter(|_| crate::util::is_secure_value(value)).and_then(|key| value.get(key)) {
                        *value = inner.clone();
                    }
                }
            }
        }
        let parameters = (!input.is_empty()).then(|| {
            let parameters: Map<String, Value> = input.into_iter()
                .map(|(name, value)| (name, json!({"value": value}))).collect();
            json!({"parameters": parameters})
        });
        configurator.set_context(parameters.as_ref())
            .map_err(|_| DscError::Validation(t!("configResource.invalidInput", resource = resource.type_name).to_string()))?;
        if configuration.parameters.as_ref().is_some_and(|parameters|
            parameters.keys().any(|name| !configurator.context.parameters().contains_key(name))) {
            return Err(DscError::Validation(t!("configResource.invalidInput", resource = resource.type_name).to_string()));
        }
        Ok((configurator, exist))
    }

    /// Check that the definition declares an operation before any child is invoked.
    ///
    /// # Errors
    ///
    /// Returns `DscError::NotSupported` when the manifest doesn't list the operation.
    pub(crate) fn check_operation(&self, operation: &ConfigResourceOperation) -> Result<(), DscError> {
        if !self.manifest.operations.contains(operation) {
            return Err(DscError::NotSupported(t!("configResource.operationNotDeclared",
                resource = self.manifest.type_name, operation = operation.name()).to_string()));
        }
        Ok(())
    }

    /// The error for an operation that no configuration resource can declare, such as `resolve`.
    pub(crate) fn unsupported(&self, operation: &str) -> DscError {
        DscError::NotSupported(t!("configResource.operationNotSupported",
            resource = self.manifest.type_name, operation = operation).to_string())
    }

    fn outputs(configurator: &Configurator) -> Result<Value, DscError> {
        let value = Value::Object(configurator.context.outputs.clone());
        if contains_secure_value(&value) {
            return Err(DscError::Validation(t!("configResource.secureOutput").to_string()));
        }
        Ok(value)
    }

    /// Read the outputs after the children were observed with get or test.
    ///
    /// An ordinary configuration skips its outputs during a what-if. They're the state of a
    /// configuration resource, so they're projected here when the observation is part of a what-if.
    ///
    /// # Errors
    ///
    /// Returns an error when an output fails to evaluate or holds a secure value.
    fn observed_outputs(configurator: &mut Configurator) -> Result<Value, DscError> {
        if configurator.context.execution_type == ExecutionKind::WhatIf {
            configurator.project_outputs()?;
        }
        Self::outputs(configurator)
    }

    fn report_output_sensitivity(parent: &Context, sensitive: bool) {
        if sensitive {
            parent.sensitive_invocation_arguments.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Hand the aggregate change and restart signals of the children to the invoking configuration.
    ///
    /// A pending outcome is kept, because removing an instance through `_exist` invokes get,
    /// delete, and get again before the invoking configuration reads the outcome. Without that,
    /// the final get would erase the change and the restart requirements that the delete reported.
    fn report(configurator: &Configurator, parent: &Context, changed: bool) {
        let mut outcome = parent.config_resource_outcome.lock().unwrap();
        let pending = outcome.take();
        let changed = changed || pending.as_ref().is_some_and(|pending| pending.changed);
        let mut restart_required = pending.and_then(|pending| pending.restart_required);
        for restart in configurator.context.restart_required.iter().flatten() {
            let restarts = restart_required.get_or_insert_with(Vec::new);
            if !restarts.contains(restart) {
                restarts.push(restart.clone());
            }
        }
        *outcome = Some(ConfigResourceOutcome { changed, restart_required });
    }

    pub(crate) fn get(&self, resource: &DscResource, input: &str, context: &Context) -> Result<GetResult, DscError> {
        self.check_operation(&ConfigResourceOperation::Get)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "get").entered();
        let mut config = self.prepare(resource, input, context)?;
        config.invoke_get()?;
        let actual_state = Self::observed_outputs(&mut config)?;
        Self::report_output_sensitivity(context, !config.context.sensitive_outputs.is_empty());
        Self::report(&config, context, false);
        Ok(GetResult::Resource(ResourceGetResponse { actual_state }))
    }

    pub(crate) fn set(&self, resource: &DscResource, input: &str, skip_test: bool, context: &Context) -> Result<SetResult, DscError> {
        self.check_operation(&ConfigResourceOperation::Set)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "set").entered();
        let (mut config, exist) = self.prepare_instance(resource, input, context)?;
        if !exist {
            // The engine routes `_exist: false` to delete; refuse rather than apply the present state.
            return Err(DscError::Validation(t!("configResource.existRequiresDelete", resource = resource.type_name).to_string()));
        }
        let what_if = config.context.execution_type == ExecutionKind::WhatIf;
        // A what-if changes nothing, and children without native what-if are simulated from their pretest.
        let result = config.invoke_set(skip_test && !what_if)?;
        if what_if {
            // The engine skips outputs during what-if, so project them from the simulated child states.
            for child in &result.results {
                let id = resource_id(&child.resource_type, &child.name);
                let simulated = config.context.simulated_sets.contains(&id);
                config.context.insert_reference(id, what_if_view(&child.result, simulated)?, true);
            }
            config.project_outputs()?;
        }
        let mut after_state = Self::outputs(&config)?;
        let after_state_sensitive = !config.context.sensitive_outputs.is_empty();
        for child in &result.results {
            config.context.insert_reference(resource_id(&child.resource_type, &child.name), set_view(&child.result)?, true);
        }
        config.context.clear_outputs();
        config.project_outputs()?;
        let before_state = Self::outputs(&config)?;
        let changed_properties = output_diff(&before_state, &after_state);
        let changed = config.context.state_changed.values().any(|changed| *changed);
        let messages = what_if_messages(&result.results);
        let has_unclassified_messages = what_if && !messages.is_empty();
        if has_unclassified_messages {
            // Native what-if resources return their messages the same way.
            after_state["_metadata"] = json!({"whatIf": messages});
        }
        Self::report_output_sensitivity(context, after_state_sensitive || has_unclassified_messages);
        Self::report(&config, context, changed);
        Ok(SetResult::Resource(ResourceSetResponse {
            before_state, after_state, changed_properties: Some(changed_properties),
        }))
    }

    /// Remove an instance by removing its children in reverse invocation order.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition doesn't declare `delete`, when a child can't be
    /// removed, or when a child fails. The capability check runs before any child is removed.
    pub(crate) fn delete(&self, resource: &DscResource, input: &str, context: &Context) -> Result<DeleteResultKind, DscError> {
        self.check_operation(&ConfigResourceOperation::Delete)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "delete").entered();
        let mut config = self.prepare(resource, input, context)?;
        let (messages, changed) = config.invoke_delete()?;
        // A what-if reports the change as well. The state of the instance is the same before and
        // after, so this is how the invoking configuration learns that it would be removed.
        Self::report(&config, context, changed);
        if config.context.execution_type == ExecutionKind::WhatIf {
            let metadata = (!messages.is_empty())
                .then(|| DeleteWhatIfResult { what_if: Some(Value::Array(unique_messages(messages))) });
            return Ok(DeleteResultKind::ResourceWhatIf(DeleteResult { metadata }));
        }
        Ok(DeleteResultKind::ResourceActual)
    }

    /// Export the instance that the input describes.
    ///
    /// A configuration resource can't enumerate its instances, so the export holds the single
    /// instance that get returns for the input. Read-only outputs are left out, because the
    /// resource rejects them as input and the exported instance has to be usable as input.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition doesn't declare `export` or when a child fails.
    pub(crate) fn export(&self, resource: &DscResource, input: &str, context: &Context) -> Result<ExportResult, DscError> {
        self.check_operation(&ConfigResourceOperation::Export)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "export").entered();
        let mut config = self.prepare(resource, input, context)?;
        config.invoke_get()?;
        let mut state = Self::observed_outputs(&mut config)?;
        Self::report_output_sensitivity(context, config.context.sensitive_outputs.iter().any(|name| self.accepts_input(name)));
        if let Some(state) = state.as_object_mut() {
            state.retain(|name, _| self.accepts_input(name));
        }
        Ok(ExportResult { actual_state: vec![state] })
    }

    pub(crate) fn test(&self, resource: &DscResource, input: &str, context: &Context) -> Result<TestResult, DscError> {
        self.check_operation(&ConfigResourceOperation::Test)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "test").entered();
        let (mut config, exist) = self.prepare_instance(resource, input, context)?;
        let result = config.invoke_test()?;
        let actual_state = Self::observed_outputs(&mut config)?;
        let actual_state_sensitive = !config.context.sensitive_outputs.is_empty();
        for child in &result.results {
            config.context.insert_reference(resource_id(&child.resource_type, &child.name), test_view(&child.result)?, true);
        }
        config.context.clear_outputs();
        config.process_parameter_outputs()?;
        let mut desired_state = Self::outputs(&config)?;
        // DSC handles `_exist` itself, so an `_exist` output has no parameter to compare against.
        let reports_exist = self.handles_exist() && actual_state.get(EXIST_PROPERTY).is_some();
        if !exist || reports_exist {
            desired_state[EXIST_PROPERTY] = Value::Bool(exist);
        }
        // The definition describes the present state, so only absence decides for a removed instance.
        let in_desired_state = result.results.iter().all(|child|
            get_in_desired_state(&child.result) || (!exist && is_absent(&child.result)));
        let diff_properties = if exist {
            output_diff(&desired_state, &actual_state).into_iter()
                .filter(|name| config.context.parameters().contains_key(name)
                    || (reports_exist && name == EXIST_PROPERTY)).collect()
        } else if in_desired_state {
            Vec::new()
        } else {
            vec![EXIST_PROPERTY.to_string()]
        };
        Self::report_output_sensitivity(context, actual_state_sensitive);
        Self::report(&config, context, false);
        Ok(TestResult::Resource(ResourceTestResponse {
            desired_state, actual_state, diff_properties, in_desired_state,
        }))
    }
}

fn set_view(result: &SetResult) -> Result<Value, DscError> {
    fn before(result: &mut SetResult) {
        match result {
            SetResult::Resource(result) => {
                result.after_state.clone_from(&result.before_state);
                result.changed_properties = Some(Vec::new());
            },
            SetResult::Group(children) => children.iter_mut().for_each(|child| before(&mut child.result)),
        }
    }
    let mut result = result.clone();
    before(&mut result);
    match result {
        SetResult::Resource(result) => Ok(result.before_state),
        SetResult::Group(children) => children.iter().map(|child| serde_json::to_value(&child.result))
            .collect::<Result<Vec<_>, _>>().map(Value::Array).map_err(DscError::from),
    }
}

/// Build the state a child is expected to have after a what-if set.
///
/// A child with its own what-if support returns the state that it expects, which is used as it
/// is. A synthetic what-if returns only the desired properties as the after state:
///
/// - When the child is already in the desired state, its observed state is used, because an
///   actual set would skip the child.
/// - When the child is being removed, its after state is used as it is.
/// - Otherwise the desired properties are merged into the observed state, so that the properties
///   that the child merely observes are carried over. An observed `_exist` is carried over as
///   `true`, because an after state that omits it means the instance exists, and an output that
///   reads the property still has to evaluate.
///
/// # Arguments
///
/// * `result` - The result of the what-if set for the child.
/// * `simulated` - Whether DSC simulated the set from the test of the child.
///
/// # Errors
///
/// Returns an error when a group result can't be serialized.
fn what_if_view(result: &SetResult, simulated: bool) -> Result<Value, DscError> {
    match result {
        SetResult::Resource(response) => {
            if !simulated {
                return Ok(response.after_state.clone());
            }
            if !result.is_changed() {
                return Ok(response.before_state.clone());
            }
            let (Some(before), Some(after)) = (response.before_state.as_object(), response.after_state.as_object()) else {
                return Ok(response.after_state.clone());
            };
            if after.get(EXIST_PROPERTY) == Some(&Value::Bool(false)) {
                return Ok(response.after_state.clone());
            }
            let mut state = before.clone();
            if let Some(exist) = state.get_mut(EXIST_PROPERTY) {
                *exist = Value::Bool(true);
            }
            merge_desired(&mut state, after);
            Ok(Value::Object(state))
        },
        SetResult::Group(children) => children.iter().map(|child| serde_json::to_value(&child.result))
            .collect::<Result<Vec<_>, _>>().map(Value::Array).map_err(DscError::from),
    }
}

/// Merge the desired properties of a child into its observed state.
///
/// Nested objects are merged property by property, which is how the synthetic test compares them.
/// Every other value, including an array, replaces the observed value.
///
/// # Arguments
///
/// * `observed` - The observed state, which receives the desired properties.
/// * `desired` - The desired properties.
fn merge_desired(observed: &mut Map<String, Value>, desired: &Map<String, Value>) {
    for (name, value) in desired {
        match (observed.get_mut(name), value) {
            (Some(Value::Object(observed)), Value::Object(desired)) => merge_desired(observed, desired),
            _ => { observed.insert(name.clone(), value.clone()); },
        }
    }
}

/// Collect the what-if messages that the children reported for a simulated set.
///
/// A group returns the messages of its own children on their results, and an importer returns those
/// results as its state, so those are collected too. Children that share a dependency often report
/// the same message, so repeats are dropped.
fn what_if_messages(children: &[ResourceSetResult]) -> Vec<Value> {
    fn collect(children: &[ResourceSetResult], reported: &mut Vec<Value>) {
        for child in children {
            match child.metadata.as_ref().and_then(|metadata| metadata.other.get("whatIf")) {
                Some(Value::Array(messages)) => reported.extend(messages.iter().cloned()),
                Some(message) => reported.push(message.clone()),
                None => {},
            }
            if let SetResult::Group(group) = &child.result {
                collect(group, reported);
            } else if let Some(included) = child.included_results() {
                collect(&included, reported);
            }
        }
    }
    let mut reported = Vec::new();
    collect(children, &mut reported);
    unique_messages(reported)
}

/// Keep the first occurrence of each what-if message, in the order the children reported them.
fn unique_messages(reported: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut messages = Vec::new();
    for message in reported {
        if !messages.contains(&message) {
            messages.push(message);
        }
    }
    messages
}

/// Whether a tested child reports that it doesn't exist.
///
/// A child without a test operation is compared on every desired property, which fails for the
/// properties that describe its present state even when the child is already gone.
fn is_absent(result: &TestResult) -> bool {
    matches!(result, TestResult::Resource(result)
        if result.actual_state.get(EXIST_PROPERTY) == Some(&Value::Bool(false)))
}

fn test_view(result: &TestResult) -> Result<Value, DscError> {
    fn desired(result: &mut TestResult) {
        match result {
            TestResult::Resource(result) => {
                result.actual_state.clone_from(&result.desired_state);
                result.in_desired_state = true;
                result.diff_properties.clear();
            },
            TestResult::Group(children) => children.iter_mut().for_each(|child| desired(&mut child.result)),
        }
    }
    let mut result = result.clone();
    desired(&mut result);
    match result {
        TestResult::Resource(result) => Ok(result.desired_state),
        TestResult::Group(children) => children.iter().map(|child| serde_json::to_value(&child.result))
            .collect::<Result<Vec<_>, _>>().map(Value::Array).map_err(DscError::from),
    }
}

fn secure_parameter_key(parameter_type: &DataType) -> Option<&'static str> {
    match parameter_type {
        DataType::SecureString => Some("secureString"),
        DataType::SecureObject => Some("secureObject"),
        _ => None,
    }
}

fn output_diff(before: &Value, after: &Value) -> Vec<String> {
    let keys: HashSet<_> = before.as_object().into_iter().chain(after.as_object()).flat_map(Map::keys).collect();
    let mut changed: Vec<_> = keys.into_iter().filter(|key| before.get(*key) != after.get(*key)).cloned().collect();
    changed.sort();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dscresources::dscresource::validate_properties;
    use crate::resources::resource_invoke::ResourceInvoke;

    fn definition() -> Value {
        json!({
            "$schema": ConfigResource::default_schema_id_uri(),
            "manifest": {
                "type": "Test/ConfigResource", "version": "1.0.0", "operations": ["get", "set", "test"]
            },
            "parameters": {"text": {"type": "string", "defaultValue": "default", "minLength": 1}},
            "resources": [],
            "outputs": {"text": {"type": "string", "value": "[parameters('text')]"}}
        })
    }

    fn resource(value: Value) -> Result<DscResource, DscError> {
        serde_json::from_value::<ConfigResource>(value)?.load(None)
    }

    fn invoke_operations(resource: &DscResource) -> [(&'static str, Result<(), DscError>); 8] {
        let context = Context::new();
        [
            ("get", resource.get("", &context).map(|_| ())),
            ("set", resource.set("", false, &context).map(|_| ())),
            ("test", resource.test("", &context).map(|_| ())),
            ("delete", resource.delete("", &context).map(|_| ())),
            ("validate", resource.validate("", &context).map(|_| ())),
            ("schema", resource.schema(&context).map(|_| ())),
            ("export", resource.export("", &context).map(|_| ())),
            ("resolve", resource.resolve("", &context).map(|_| ())),
        ]
    }

    #[test]
    fn config_resource_implementation_preserves_wire_format() {
        for (implementation, wire) in [
            (ImplementedAs::Command, json!(null)),
            (ImplementedAs::Configuration, json!("configResource")),
            (ImplementedAs::Custom("ClassBased".to_string()), json!("ClassBased")),
        ] {
            assert_eq!(serde_json::to_value(&implementation).unwrap(), wire);
            assert_eq!(serde_json::from_value::<ImplementedAs>(wire).unwrap(), implementation);
        }
        let resource = resource(definition()).unwrap();
        let restored: DscResource = serde_json::from_value(serde_json::to_value(&resource).unwrap()).unwrap();
        assert_eq!(restored.implemented_as, Some(ImplementedAs::Configuration));
        assert!(restored.get("", &Context::new()).is_ok());
    }

    #[test]
    fn config_resource_evaluation_masks_input_only_errors_and_wraps_secure_values() {
        let mut document = definition();
        document["outputs"] = json!({"public": {"type": "string", "value": "public"}});
        document["parameters"]["credential"] = json!({"type": "secureString"});
        let resource = resource(document).unwrap();
        let config = resource.as_config_resource().unwrap().unwrap();
        let mut parser = Statement::new().unwrap();
        let context = Context::new();
        let invalid = json!({"text": "[concat('private-canary', , 'other')]"});
        let error = config.evaluate_properties(&mut parser, &context, invalid.as_object()).unwrap_err().to_string();
        assert!(!error.contains("private-canary"), "{error}");

        let valid = json!({"text": "[concat('input', '-only')]", "credential": "private-canary"});
        let evaluated = config.evaluate_properties(&mut parser, &context, valid.as_object()).unwrap().unwrap();
        assert_eq!(evaluated["text"], "input-only");
        assert_eq!(evaluated["credential"], json!({"secureString": "private-canary"}));
    }

    #[test]
    fn config_resource_preparation_requires_all_parameter_bindings() {
        let mut definition = definition();
        definition["parameters"]["text"].as_object_mut().unwrap().remove("defaultValue");
        let resource = resource(definition).unwrap();
        let config_resource = resource.as_config_resource().unwrap().unwrap();
        for input in ["", "{}"] {
            assert!(matches!(
                config_resource.prepare(&resource, input, &Context::new()),
                Err(DscError::Validation(_))
            ));
        }
        assert!(config_resource.prepare(&resource, r#"{"text":"supplied"}"#, &Context::new()).is_ok());
    }

    #[test]
    fn config_resource_dispatch_uses_implementation_metadata() {
        for implementation in [
            Some(ImplementedAs::Command),
            Some(ImplementedAs::Custom("other".to_string())),
            None,
        ] {
            let mut resource = resource(definition()).unwrap();
            resource.implemented_as = implementation;
            for (operation, result) in invoke_operations(&resource) {
                let error = result.unwrap_err();
                if resource.implemented_as == Some(ImplementedAs::Command) || matches!(operation, "export" | "resolve") {
                    assert!(matches!(error, DscError::MissingManifest(_)), "{operation}: {error}");
                } else {
                    assert!(matches!(error, DscError::NotImplemented(_)), "{operation}: {error}");
                }
            }
        }
    }

    #[test]
    fn config_resource_dispatch_rejects_missing_definition() {
        let mut resource = resource(definition()).unwrap();
        resource.config_resource = None;
        for (operation, result) in invoke_operations(&resource) {
            let error = result.unwrap_err();
            assert!(matches!(error, DscError::MissingManifest(_)), "{operation}: {error}");
        }
    }

    #[test]
    fn config_resource_property_validation_uses_implementation_metadata() {
        let mut resource = resource(definition()).unwrap();
        resource.implemented_as = Some(ImplementedAs::Command);
        resource.schema = Some(json!({
            "type": "object", "properties": {"port": {"type": "integer"}}, "additionalProperties": false
        }).as_object().unwrap().clone());
        let context = Context::new();
        let input = json!({"port": 42});
        assert!(validate_properties(&resource, &input, &context).is_ok());

        resource.implemented_as = Some(ImplementedAs::Configuration);
        resource.config_resource = None;
        assert!(matches!(
            validate_properties(&resource, &input, &context),
            Err(DscError::MissingManifest(_))
        ));
    }

    #[test]
    fn config_resource_defaults_and_literal_inputs() {
        let resource = resource(definition()).unwrap();
        let GetResult::Resource(default) = resource.get("", &Context::new()).unwrap() else { panic!() };
        assert_eq!(default.actual_state, json!({"text": "default"}));
        let GetResult::Resource(literal) = resource.get(r#"{"text":"[notAFunction()]"}"#, &Context::new()).unwrap() else { panic!() };
        assert_eq!(literal.actual_state, json!({"text": "[notAFunction()]"}));
        assert!(resource.get(r#"{"text":""}"#, &Context::new()).is_err());
        assert!(resource.get(r#"{"unknown":"value"}"#, &Context::new()).is_err());
    }

    #[test]
    fn config_resource_static_validation_defers_only_unresolved_inputs() {
        let mut definition = definition();
        definition["parameters"]["port"] = json!({"type": "int", "minValue": 1});
        definition["parameters"]["portExtra"] = json!({"type": "int", "defaultValue": 1, "minValue": 1});
        definition["parameters"]["settings"] = json!({"type": "object", "defaultValue": {}});
        definition["outputs"]["port"] = json!({"type": "int", "value": "[parameters('port')]"});
        definition["outputs"]["portExtra"] = json!({"type": "int", "value": "[parameters('portExtra')]"});
        definition["outputs"]["settings"] = json!({"type": "object", "value": "[parameters('settings')]"});
        let resource = resource(definition).unwrap();
        for input in [
            json!({"port": "[variables('port')]"}),
            json!({"port": 42, "text": "[reference(resourceId('Test/Child', 'child')).value]"}),
            json!({"port": 42, "settings": {"count": "[variables('port')]"}}),
        ] {
            assert!(resource.validate(&input.to_string(), &Context::new()).is_ok(), "{input}");
        }
        assert!(resource.get(r#"{"port":"[variables('port')]"}"#, &Context::new()).is_err());
        for input in [
            json!({}),
            json!({"port": "invalid"}),
            json!({"port": 0}),
            json!({"port": "[variables('port')]", "text": ""}),
            json!({"port": "[variables('port')]", "portExtra": 0}),
            json!({"port": "[variables('port')]", "unknown": true}),
        ] {
            assert!(resource.validate(&input.to_string(), &Context::new()).is_err(), "{input}");
        }
    }

    #[test]
    fn config_resource_static_validation_handles_secure_and_escaped_defaults() {
        let mut definition = definition();
        definition["parameters"]["secret"] = json!({"type": "secureString"});
        definition["parameters"]["settings"] = json!({"type": "secureObject"});
        definition["parameters"]["text"]["defaultValue"] = json!("[[literal]");
        definition["parameters"]["text"]["allowedValues"] = json!(["[literal]"]);
        definition["outputs"]["secret"] = json!({"type": "secureString", "value": "[parameters('secret')]"});
        definition["outputs"]["settings"] = json!({"type": "secureObject", "value": "[parameters('settings')]"});
        let resource = resource(definition).unwrap();
        for input in [
            json!({"secret": {"secureString": "[literal]"}, "settings": {"secureObject": {"token": "[literal]"}}}),
            json!({"secret": "plain", "settings": {"token": "plain"}}),
        ] {
            assert!(resource.validate(&input.to_string(), &Context::new()).is_ok(), "{input}");
        }
        assert!(resource.validate(r#"{"secret":42}"#, &Context::new()).is_err());
    }

    #[test]
    fn config_resource_object_inputs_preserve_value_members() {
        for kind in ["object", "secureObject"] {
            for value in [
                json!({"value": "x", "other": 1}),
                json!({"value": {"nested": true}, "other": 1}),
                json!({"secureObject": {"nested": true}, "value": "x", "other": 1}),
            ] {
                let mut definition = definition();
                definition["parameters"]["settings"] = json!({"type": kind});
                definition["outputs"]["settings"] = json!({"type": kind, "value": "[parameters('settings')]"});
                let resource = resource(definition).unwrap();
                let config_resource = resource.config_resource.as_ref().unwrap();
                let config = config_resource.prepare(&resource, &json!({"settings": value}).to_string(), &Context::new()).unwrap();
                let bound = &config.context.parameters()["settings"].0;
                assert_eq!(if kind == "secureObject" { &bound["secureObject"] } else { bound }, &value);
            }
        }
    }

    #[test]
    fn config_resource_definition_rejects_invalid_contracts() {
        for update in [
            json!({"manifest": {"operations": []}}),
            json!({"manifest": {"operations": ["get", "get"]}}),
            json!({"manifest": {"operations": ["resolve"]}}),
            json!({"manifest": {"operations": ["get", "delete"]}, "parameters": {"text": {"type": "string", "defaultValue": "x"}, "_exist": {"type": "bool", "defaultValue": true}}}),
            json!({"parameters": {"text": {"type": "string", "defaultValue": "x"}, "_exist": {"type": "string", "defaultValue": "yes"}}}),
            json!({"manifest": {"operations": ["get", "delete"]}, "outputs": {"text": {"type": "string", "value": "x"}, "_exist": {"type": "string", "value": "yes"}}}),
            json!({"manifest": {"schema": {"type": "object"}}}),
            json!({"outputs": {"text": {"type": "int", "value": "[length('a')]"}}}),
            json!({"outputs": {"text": {"type": "secureString", "value": "value"}, "extra": {"type": "string", "value": "value"}}, "parameters": {"text": {"type": "string"}}}),
            json!({"outputs": {}}),
            json!({"outputs": {"secret": {"type": "secureString", "value": "secret"}}}),
            json!({"unexpected": true}),
        ] {
            let mut definition = definition();
            for (key, value) in update.as_object().unwrap() {
                if key == "manifest" {
                    definition[key].as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
                } else {
                    definition[key] = value.clone();
                }
            }
            assert!(resource(definition).is_err(), "{update}");
        }
    }

    #[test]
    fn config_resource_scopes_and_unsupported_operations() {
        let resource = resource(definition()).unwrap();
        let mut parent = Context::new();
        parent.bind_parameter("parent".to_string(), json!("private"), DataType::String, false);
        parent.insert_reference("parent".to_string(), json!("private"), false);
        parent.reuse_resources = false;
        let config_resource = resource.config_resource.as_ref().unwrap();
        let child = config_resource.prepare(&resource, "", &parent).unwrap();
        assert!(!child.context.parameters().contains_key("parent"));
        assert!(child.context.reference("parent").is_none());
        assert!(!child.context.reuse_resources);
        assert!(!std::sync::Arc::ptr_eq(&child.context.resource_processes, &parent.resource_processes));
        assert!(config_resource.prepare(&resource, "", &child.context).is_err());
        assert!(config_resource.prepare(&resource, "", &parent).is_ok());
        for (operation, error) in [
            ("export", resource.export("", &parent).unwrap_err()),
            ("delete", resource.delete("", &parent).map(|_| ()).unwrap_err()),
            ("resolve", resource.resolve("", &parent).map(|_| ()).unwrap_err()),
        ] {
            assert!(matches!(error, DscError::NotSupported(_)), "{operation}: {error}");
            assert!(error.to_string().contains(&format!("'{operation}'")), "{error}");
        }
    }

    fn full_definition() -> Value {
        let mut definition = definition();
        definition["manifest"]["operations"] = json!(["get", "set", "test", "delete", "export"]);
        definition
    }

    #[test]
    fn config_resource_capabilities_follow_operations_and_exist_parameter() {
        let resource = resource(definition()).unwrap();
        assert_eq!(resource.capabilities, vec![
            ResourceCapability::Get, ResourceCapability::Set, ResourceCapability::SetWhatIf, ResourceCapability::Test,
        ]);
        let resource = self::resource(full_definition()).unwrap();
        for capability in [ResourceCapability::Delete, ResourceCapability::DeleteWhatIf, ResourceCapability::Export] {
            assert!(resource.capabilities.contains(&capability), "{capability:?}");
        }
        assert!(!resource.capabilities.contains(&ResourceCapability::SetHandlesExist));
        let mut definition = definition();
        definition["parameters"]["_exist"] = json!({"type": "bool", "defaultValue": true});
        definition["outputs"]["_exist"] = json!({"type": "bool", "value": "[parameters('_exist')]"});
        let resource = self::resource(definition).unwrap();
        assert!(resource.capabilities.contains(&ResourceCapability::SetHandlesExist));
        let SetResult::Resource(result) = resource.set(r#"{"_exist":false}"#, true, &Context::new()).unwrap() else { panic!() };
        assert_eq!(result.after_state, json!({"text": "default", "_exist": false}));
    }

    #[test]
    fn config_resource_what_if_projects_outputs_without_secure_or_stale_state() {
        let resource = resource(definition()).unwrap();
        let mut context = Context::new();
        context.execution_type = ExecutionKind::WhatIf;
        let SetResult::Resource(result) = resource.set(r#"{"text":"preview"}"#, true, &context).unwrap() else { panic!() };
        assert_eq!(result.before_state, json!({"text": "preview"}));
        assert_eq!(result.after_state, json!({"text": "preview"}));
        assert_eq!(result.changed_properties, Some(Vec::new()));
        // Get, test, and export also run as part of a what-if and still report the outputs.
        let GetResult::Resource(result) = resource.get("", &context).unwrap() else { panic!() };
        assert_eq!(result.actual_state, json!({"text": "default"}));
        let TestResult::Resource(result) = resource.test(r#"{"text":"preview"}"#, &context).unwrap() else { panic!() };
        assert_eq!(result.actual_state, json!({"text": "preview"}));
        assert_eq!(result.desired_state, json!({"text": "preview"}));

        let view = |before: Value, after: Value, simulated: bool| what_if_view(&SetResult::Resource(ResourceSetResponse {
            before_state: before, after_state: after, changed_properties: Some(vec!["value".to_string()]),
        }), simulated).unwrap();
        assert_eq!(view(json!({"id": "observed", "value": "old", "_exist": false}), json!({"value": "new"}), true),
            json!({"id": "observed", "value": "new", "_exist": true}));
        assert_eq!(view(json!({"id": "observed", "value": "old"}), json!({"value": "new"}), true),
            json!({"id": "observed", "value": "new"}));
        assert_eq!(view(json!({"id": "observed", "_exist": true}), json!({"_exist": false}), true), json!({"_exist": false}));
        assert_eq!(view(json!("scalar"), json!({"value": "new"}), true), json!({"value": "new"}));
        // Nested objects keep what the child observes, and an array is replaced.
        assert_eq!(view(json!({"settings": {"id": "observed", "value": "old"}, "items": [1, 2]}),
            json!({"settings": {"value": "new"}, "items": [3]}), true),
            json!({"settings": {"id": "observed", "value": "new"}, "items": [3]}));
        // A child with its own what-if support returns the state it expects, so nothing is carried over.
        assert_eq!(view(json!({"id": "observed", "value": "old"}), json!({"value": "new"}), false), json!({"value": "new"}));
        // A child that is already in the desired state keeps its observed state.
        let compliant = SetResult::Resource(ResourceSetResponse {
            before_state: json!({"value": "same"}), after_state: json!({"value": "same", "defaulted": true}), changed_properties: None,
        });
        assert_eq!(what_if_view(&compliant, true).unwrap(), json!({"value": "same"}));
    }

    #[test]
    fn config_resource_discovery_inherits_what_if() {
        let resource = resource(definition()).unwrap();
        let config_resource = resource.config_resource.as_ref().unwrap();
        let mut context = Context::new();
        let mut config = config_resource.prepare(&resource, "", &context).unwrap();
        assert_eq!(config.discovery().execution_type, ExecutionKind::Actual);
        context.execution_type = ExecutionKind::WhatIf;
        // Discovery refuses to install a resource during what-if, so it has to inherit the mode.
        let mut config = config_resource.prepare(&resource, "", &context).unwrap();
        assert_eq!(config.discovery().execution_type, ExecutionKind::WhatIf);
        assert_eq!(config.context.execution_type, ExecutionKind::WhatIf);
    }

    #[test]
    fn config_resource_report_keeps_the_pending_outcome() {
        use crate::configure::config_doc::RestartRequired;

        let resource = resource(full_definition()).unwrap();
        let config_resource = resource.config_resource.as_ref().unwrap();
        let parent = Context::new();
        let restart = |system: &str| RestartRequired::System(system.to_string());
        let mut removal = config_resource.prepare(&resource, "", &parent).unwrap();
        removal.context.restart_required = Some(vec![restart("removed")]);
        ConfigResource::report(&removal, &parent, true);
        // The get that follows a delete changes nothing and requires no restart of its own.
        let mut observed = config_resource.prepare(&resource, "", &parent).unwrap();
        ConfigResource::report(&observed, &parent, false);
        observed.context.restart_required = Some(vec![restart("removed"), restart("observed")]);
        ConfigResource::report(&observed, &parent, false);
        let outcome = parent.config_resource_outcome.lock().unwrap().take().unwrap();
        assert!(outcome.changed);
        assert_eq!(outcome.restart_required, Some(vec![restart("removed"), restart("observed")]));

        // A what-if delete reports its outcome too, so that the caller sees the simulated change.
        let mut context = Context::new();
        context.execution_type = ExecutionKind::WhatIf;
        assert!(resource.delete("", &context).is_ok());
        assert!(context.config_resource_outcome.lock().unwrap().is_some());
    }

    #[test]
    fn config_resource_export_returns_one_instance_without_read_only_outputs() {
        let mut definition = full_definition();
        definition["outputs"]["computed"] = json!({"type": "int", "value": "[length(parameters('text'))]"});
        let resource = resource(definition).unwrap();
        assert_eq!(resource.export("", &Context::new()).unwrap().actual_state, vec![json!({"text": "default"})]);
        assert_eq!(resource.export(r#"{"text":"supplied"}"#, &Context::new()).unwrap().actual_state,
            vec![json!({"text": "supplied"})]);
        let GetResult::Resource(result) = resource.get("", &Context::new()).unwrap() else { panic!() };
        assert_eq!(result.actual_state, json!({"text": "default", "computed": 7}));
    }

    #[test]
    fn config_resource_reports_stored_output_sensitivity_to_the_parent() {
        use std::sync::atomic::Ordering;

        for sensitive in [false, true] {
            let mut definition = full_definition();
            let input = if sensitive {
                definition["parameters"]["credential"] = json!({"type": "secureString"});
                r#"{"credential":"private-canary"}"#
            } else {
                ""
            };
            let resource = resource(definition).unwrap();
            let parent = Context::new();
            let GetResult::Resource(result) = resource.get(input, &parent).unwrap() else { panic!() };
            assert_eq!(result.actual_state, json!({"text": "default"}));
            assert_eq!(parent.sensitive_invocation_arguments.load(Ordering::Relaxed), sensitive, "get");

            let parent = Context::new();
            let result = resource.export(input, &parent).unwrap();
            assert_eq!(result.actual_state, vec![json!({"text": "default"})]);
            assert_eq!(parent.sensitive_invocation_arguments.load(Ordering::Relaxed), sensitive, "export");

            let parent = Context::new();
            let SetResult::Resource(result) = resource.set(input, false, &parent).unwrap() else { panic!() };
            assert_eq!(result.after_state, json!({"text": "default"}));
            assert_eq!(parent.sensitive_invocation_arguments.load(Ordering::Relaxed), sensitive, "set");

            let parent = Context::new();
            let TestResult::Resource(result) = resource.test(input, &parent).unwrap() else { panic!() };
            assert_eq!(result.actual_state, json!({"text": "default"}));
            assert_eq!(parent.sensitive_invocation_arguments.load(Ordering::Relaxed), sensitive, "test");
        }
    }

    #[test]
    fn config_resource_delete_handles_exist_for_the_definition() {
        let resource = resource(full_definition()).unwrap();
        let schema: Value = serde_json::from_str(&resource.schema(&Context::new()).unwrap()).unwrap();
        assert_eq!(schema["properties"]["_exist"], json!({"type": "boolean"}));
        for input in [json!({"_exist": false}), json!({"_exist": true}), json!({"_exist": "[variables('exist')]"})] {
            assert!(resource.validate(&input.to_string(), &Context::new()).is_ok(), "{input}");
        }
        assert!(resource.validate(r#"{"_exist":"no"}"#, &Context::new()).is_err());
        assert!(resource.get(r#"{"_exist":"no"}"#, &Context::new()).is_err());
        let absent = r#"{"_exist":false}"#;
        assert!(matches!(resource.delete(absent, &Context::new()), Ok(DeleteResultKind::ResourceActual)));
        let mut context = Context::new();
        context.execution_type = ExecutionKind::WhatIf;
        assert!(matches!(resource.delete(absent, &context),
            Ok(DeleteResultKind::ResourceWhatIf(DeleteResult { metadata: None }))));
        let GetResult::Resource(result) = resource.get(absent, &Context::new()).unwrap() else { panic!() };
        assert_eq!(result.actual_state, json!({"text": "default"}));
        let TestResult::Resource(result) = resource.test(absent, &Context::new()).unwrap() else { panic!() };
        assert_eq!(result.desired_state, json!({"text": "default", "_exist": false}));
        assert!(result.diff_properties.is_empty());
        assert!(matches!(resource.set(absent, true, &Context::new()), Err(DscError::Validation(_))));

        let mut definition = full_definition();
        definition["resources"] = json!([{"name": "child", "type": "Test/Child", "properties": {"value": 1}}]);
        // Defer discovery so the unknown child type isn't looked up while preparing the instance.
        definition["directives"] = json!({"resourceDiscovery": "duringDeployment"});
        let resource = self::resource(definition).unwrap();
        let config_resource = resource.config_resource.as_ref().unwrap();
        let (config, exist) = config_resource.prepare_instance(&resource, absent, &Context::new()).unwrap();
        assert!(!exist);
        assert_eq!(config.get_config().resources[0].properties, json!({"value": 1, "_exist": false}).as_object().cloned());
        let (config, exist) = config_resource.prepare_instance(&resource, "", &Context::new()).unwrap();
        assert!(exist);
        assert_eq!(config.get_config().resources[0].properties, json!({"value": 1}).as_object().cloned());
    }

    #[test]
    fn config_resource_conditional_projection_removes_stale_outputs() {
        let mut value = definition();
        value["outputs"]["text"]["condition"] = json!("[false()]");
        let resource = resource(value).unwrap();
        let GetResult::Resource(result) = resource.get("", &Context::new()).unwrap() else { panic!() };
        assert_eq!(result.actual_state, json!({}));
        assert_eq!(output_diff(&json!({"removed": 1}), &json!({"added": 1})), vec!["added", "removed"]);
    }

    #[test]
    fn config_resource_what_if_messages_include_group_children() {
        let child = |name: &str, messages: Option<Value>, result: SetResult| ResourceSetResult {
            execution_information: None,
            metadata: messages.map(|messages| crate::configure::config_doc::Metadata {
                microsoft: None, other: Map::from_iter([("whatIf".to_string(), messages)]),
            }),
            name: name.to_string(),
            resource_type: "Test/Child".parse().unwrap(),
            result,
        };
        let leaf = || SetResult::Resource(ResourceSetResponse {
            before_state: json!({}), after_state: json!({}), changed_properties: None,
        });
        let group = SetResult::Group(vec![
            child("inner", Some(json!(["inner", "shared"])), leaf()),
            child("nested", None, SetResult::Group(vec![child("deep", Some(json!("deep")), leaf())])),
        ]);
        let children = [child("outer", Some(json!(["shared"])), leaf()), child("group", None, group)];
        assert_eq!(what_if_messages(&children), vec![json!("shared"), json!("inner"), json!("deep")]);
    }

    #[test]
    fn config_resource_what_if_messages_include_included_children() {
        let child = |name: &str, messages: Option<Value>, result: SetResult| ResourceSetResult {
            execution_information: None,
            metadata: messages.map(|messages| crate::configure::config_doc::Metadata {
                microsoft: None, other: Map::from_iter([("whatIf".to_string(), messages)]),
            }),
            name: name.to_string(),
            resource_type: "Test/Child".parse().unwrap(),
            result,
        };
        let state = |after_state: Value| SetResult::Resource(ResourceSetResponse {
            before_state: json!([]), after_state, changed_properties: Some(Vec::new()),
        });
        let included = |children: Vec<ResourceSetResult>| {
            let mut importer = child("include", None, state(serde_json::to_value(children).unwrap()));
            importer.execution_information = Some(crate::configure::config_doc::ExecutionInformation {
                state_changed: Some(false), ..Default::default()
            });
            importer
        };
        let nested = included(vec![child("deep", Some(json!("deep")), state(json!({})))]);
        let children = [
            child("outer", Some(json!("outer")), state(json!({}))),
            included(vec![child("inner", Some(json!(["inner", "outer"])), state(json!({}))), nested]),
            // The state of a resource that isn't an importer can also be a list of results
            child("lookalike", None, state(serde_json::to_value(vec![child("hidden", Some(json!("hidden")), state(json!({})))]).unwrap())),
        ];
        assert_eq!(what_if_messages(&children), vec![json!("outer"), json!("inner"), json!("deep")]);
    }

    #[test]
    fn config_resource_child_absence_is_read_from_the_actual_state() {
        let tested = |actual_state: Value| TestResult::Resource(ResourceTestResponse {
            desired_state: json!({"value": 1, "_exist": false}), actual_state,
            diff_properties: vec!["value".to_string()], in_desired_state: false,
        });
        assert!(is_absent(&tested(json!({"_exist": false}))));
        assert!(!is_absent(&tested(json!({"value": 1, "_exist": true}))));
        assert!(!is_absent(&tested(json!({"value": 1}))));
        assert!(!is_absent(&TestResult::Group(Vec::new())));
    }

    #[test]
    fn config_resource_read_only_and_write_only_properties() {
        let mut definition = definition();
        definition["parameters"]["input"] = json!({"type": "string", "defaultValue": "x"});
        definition["outputs"]["computed"] = json!({"type": "int", "value": "[length('a')]"});
        let dsc_resource = resource(definition).unwrap();
        let schema: Value = serde_json::from_str(&dsc_resource.schema(&Context::new()).unwrap()).unwrap();
        assert_eq!(schema["properties"]["input"], json!({"type": "string", "writeOnly": true}));
        assert_eq!(schema["properties"]["computed"], json!({"type": "integer", "readOnly": true}));
        assert_eq!(schema["properties"]["text"], json!({"type": "string"}));
        let config = dsc_resource.config_resource.as_ref().unwrap();
        assert!(config.validate_input(r#"{"computed": 1}"#).is_err());
        assert!(config.validate_input(r#"{"text": "a", "input": "b"}"#).is_ok());
    }

    #[test]
    fn config_resource_schema_omits_skipped_output_only_properties() {
        for kind in ["string", "secureString", "secureObject"] {
            for output in [
                json!({"type": kind, "value": "secret"}),
                json!({"type": kind, "copy": {"name": "secrets", "count": 1}}),
            ] {
                if kind == "string" && output.get("value").is_some() {
                    continue;
                }
                let mut definition = definition();
                definition["outputs"]["secret"] = output;
                let resource = resource(definition).unwrap();
                let schema: Value = serde_json::from_str(&resource.schema(&Context::new()).unwrap()).unwrap();
                assert_eq!(schema["properties"], json!({"text": {"type": "string"}}));
                assert!(resource.validate(r#"{"secret":"input"}"#, &Context::new()).is_err());
                let GetResult::Resource(result) = resource.get("", &Context::new()).unwrap() else { panic!() };
                assert_eq!(result.actual_state, json!({"text": "default"}));
            }
        }
    }

    #[test]
    fn config_resource_schema_uses_its_own_identity_and_configuration_fields() {
        let schema = schemars::schema_for!(ConfigResource).to_value();
        assert_eq!(schema["properties"]["$schema"]["enum"], json!(ConfigResource::recognized_schema_uris()));
        assert!(schema["properties"]["resources"].is_object());
        assert!(schema["properties"]["manifest"].is_object());
    }

    #[test]
    fn config_resource_schema_matches_parameter_and_output_types() {
        let mut definition = definition();
        for kind in ["string", "secureString", "int", "bool", "object", "secureObject", "array"] {
            definition["parameters"][kind] = json!({"type": kind});
            definition["outputs"][kind] = json!({"type": kind, "value": format!("[parameters('{kind}')]")});
        }
        let dsc_resource = resource(definition.clone()).unwrap();
        let schema: Value = serde_json::from_str(&dsc_resource.schema(&Context::new()).unwrap()).unwrap();
        assert_eq!(schema["properties"], json!({
            "text": {"type": "string"},
            "string": {"type": "string"},
            "secureString": {"type": "string", "writeOnly": true},
            "int": {"type": "integer"},
            "bool": {"type": "boolean"},
            "object": {"type": "object"},
            "secureObject": {"type": "object", "writeOnly": true},
            "array": {"type": "array"},
        }));
        for (parameter_type, output_type) in [("string", "int"), ("string", "secureString"), ("object", "secureObject")] {
            definition["parameters"]["text"]["type"] = json!(parameter_type);
            definition["outputs"]["text"]["type"] = json!(output_type);
            let error = resource(definition.clone()).unwrap_err().to_string();
            assert!(error.contains("Property 'text'"), "{error}");
            assert!(error.contains("must have the same type in parameters and outputs"), "{error}");
        }
    }

    #[test]
    fn config_resource_contract_is_not_required_for_ordinary_configuration_execution() {
        for matching in [true, false] {
            let mut definition = definition();
            if !matching {
                definition["outputs"] = json!({"different": {"type": "int", "value": "[length('a')]" }});
            }
            let mut config = Configurator::new(&definition.to_string(), ProgressFormat::None).unwrap();
            config.set_context(None).unwrap();
            config.invoke_get().unwrap();
            assert_eq!(config.context.outputs, if matching {
                json!({"text": "default"}).as_object().unwrap().clone()
            } else {
                json!({"different": 1}).as_object().unwrap().clone()
            });
        }
    }
}
