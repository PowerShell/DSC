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
        Configurator, invoke_property_expressions, validate_parameter_type,
        config_doc::{Configuration, DataType, ExecutionKind, ValueOrCopy},
        constraints::{check_allowed_values, check_length, check_number_limits},
        context::{Context, ConfigResourceOutcome},
    },
    progress::ProgressFormat,
    parser::Statement,
    resources::invoke_result::{
        GetResult, ResourceGetResponse, ResourceSetResponse, ResourceTestResponse,
        SetResult, TestResult, get_in_desired_state,
    },
    schemas::{dsc_repo::DscRepoSchema, transforms::idiomaticize_string_enum},
    types::{FullyQualifiedTypeName, ResourceVersion, TagList},
    util::{contains_secure_value, is_secure_value, resource_id},
};

use super::{dscresource::{DscResource, ImplementedAs, ResourceCapability}, resource_manifest::Kind};

pub(crate) const CONFIG_RESOURCE_STACK_ENV: &str = "DSC_CONFIG_RESOURCE_STACK";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline, transform = idiomaticize_string_enum)]
pub enum ConfigResourceOperation {
    Get,
    Set,
    Test,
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
            || !self.configuration.outputs.as_ref().is_some_and(|outputs| outputs.values().any(|output|
                !matches!(output.r#type, DataType::SecureString | DataType::SecureObject)
                    && matches!(output.value_or_copy, ValueOrCopy::Value(_))))
        {
            return Err(DscError::InvalidManifest(t!("configResource.invalidDefinition").to_string()));
        }
        self.resource_schema()?;
        let mut resource = DscResource::new();
        resource.type_name.clone_from(&self.manifest.type_name);
        resource.version.clone_from(&self.manifest.version);
        resource.description.clone_from(&self.manifest.description);
        resource.author.clone_from(&self.manifest.author);
        resource.kind = Kind::ConfigResource;
        resource.implemented_as = Some(ImplementedAs::Configuration);
        resource.path = path.map(Path::to_path_buf);
        resource.directory = path.and_then(Path::parent).map(Path::to_path_buf);
        resource.capabilities = self.manifest.operations.iter().map(|op| match op {
            ConfigResourceOperation::Get => ResourceCapability::Get,
            ConfigResourceOperation::Set => ResourceCapability::Set,
            ConfigResourceOperation::Test => ResourceCapability::Test,
        }).collect();
        resource.config_resource = Some(Box::new(self));
        Ok(resource)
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
                || (secure_parameter_key(&output.r#type).is_none()
                    && matches!(output.value_or_copy, ValueOrCopy::Value(_)))).map(|(name, output)| {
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
        let sensitive = properties.is_some_and(|properties| properties.keys().any(|name|
            parameters.and_then(|parameters| parameters.get(name))
                .is_some_and(|parameter| secure_parameter_key(&parameter.parameter_type).is_some())));
        let mut evaluate = || invoke_property_expressions(parser, context, properties);
        let mut result = if sensitive {
            tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), evaluate)
                .map_err(|_| DscError::Validation(t!("configResource.invalidInput", resource = self.manifest.type_name).to_string()))?
        } else {
            evaluate()?
        };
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
        let mut configuration = self.configuration.clone();
        configuration.schema = Configuration::default_schema_id_uri();
        let mut context = Context::new();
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
        let mut input: Map<String, Value> = if input.is_empty() { Map::new() } else { serde_json::from_str(input)? };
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
            parameters.keys().any(|name| !configurator.context.parameters.contains_key(name))) {
            return Err(DscError::Validation(t!("configResource.invalidInput", resource = resource.type_name).to_string()));
        }
        Ok(configurator)
    }

    pub(crate) fn check_operation(&self, operation: ConfigResourceOperation, context: &Context) -> Result<(), DscError> {
        if context.execution_type == ExecutionKind::WhatIf || !self.manifest.operations.contains(&operation) {
            return Err(self.unsupported());
        }
        Ok(())
    }

    pub(crate) fn unsupported(&self) -> DscError {
        DscError::NotSupported(t!("configResource.unsupported", resource = self.manifest.type_name).to_string())
    }

    fn outputs(configurator: &Configurator) -> Result<Value, DscError> {
        let value = Value::Object(configurator.context.outputs.clone());
        if contains_secure_value(&value) {
            return Err(DscError::Validation(t!("configResource.secureOutput").to_string()));
        }
        Ok(value)
    }

    fn report(configurator: &Configurator, parent: &Context, changed: bool) {
        *parent.config_resource_outcome.lock().unwrap() = Some(ConfigResourceOutcome {
            changed,
            restart_required: configurator.context.restart_required.clone(),
        });
    }

    pub(crate) fn get(&self, resource: &DscResource, input: &str, context: &Context) -> Result<GetResult, DscError> {
        self.check_operation(ConfigResourceOperation::Get, context)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "get").entered();
        let mut config = self.prepare(resource, input, context)?;
        config.invoke_get()?;
        let actual_state = Self::outputs(&config)?;
        Self::report(&config, context, false);
        Ok(GetResult::Resource(ResourceGetResponse { actual_state }))
    }

    pub(crate) fn set(&self, resource: &DscResource, input: &str, skip_test: bool, context: &Context) -> Result<SetResult, DscError> {
        self.check_operation(ConfigResourceOperation::Set, context)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "set").entered();
        let mut config = self.prepare(resource, input, context)?;
        let result = config.invoke_set(skip_test)?;
        let after_state = Self::outputs(&config)?;
        for child in &result.results {
            config.context.references.insert(resource_id(&child.resource_type, &child.name), set_view(&child.result)?);
        }
        config.context.outputs.clear();
        config.process_output()?;
        let before_state = Self::outputs(&config)?;
        let changed_properties = output_diff(&before_state, &after_state);
        let changed = config.context.state_changed.values().any(|changed| *changed);
        Self::report(&config, context, changed);
        Ok(SetResult::Resource(ResourceSetResponse {
            before_state, after_state, changed_properties: Some(changed_properties),
        }))
    }

    pub(crate) fn test(&self, resource: &DscResource, input: &str, context: &Context) -> Result<TestResult, DscError> {
        self.check_operation(ConfigResourceOperation::Test, context)?;
        let _span = tracing::info_span!("configResource", resource = %resource.type_name, version = %resource.version, source = ?resource.path, operation = "test").entered();
        let mut config = self.prepare(resource, input, context)?;
        let result = config.invoke_test()?;
        let actual_state = Self::outputs(&config)?;
        for child in &result.results {
            config.context.references.insert(resource_id(&child.resource_type, &child.name), test_view(&child.result)?);
        }
        config.context.outputs.clear();
        config.process_parameter_outputs()?;
        let desired_state = Self::outputs(&config)?;
        let diff_properties = output_diff(&desired_state, &actual_state).into_iter()
            .filter(|name| config.context.parameters.contains_key(name)).collect();
        let in_desired_state = result.results.iter().all(|child| get_in_desired_state(&child.result));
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
                let bound = &config.context.parameters["settings"].0;
                assert_eq!(if kind == "secureObject" { &bound["secureObject"] } else { bound }, &value);
            }
        }
    }

    #[test]
    fn config_resource_definition_rejects_invalid_contracts() {
        for update in [
            json!({"manifest": {"operations": []}}),
            json!({"manifest": {"operations": ["get", "get"]}}),
            json!({"manifest": {"operations": ["export"]}}),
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
        parent.parameters.insert("parent".to_string(), (json!("private"), DataType::String));
        parent.references.insert("parent".to_string(), json!("private"));
        parent.reuse_resources = false;
        let config_resource = resource.config_resource.as_ref().unwrap();
        let child = config_resource.prepare(&resource, "", &parent).unwrap();
        assert!(!child.context.parameters.contains_key("parent"));
        assert!(child.context.references.is_empty());
        assert!(!child.context.reuse_resources);
        assert!(!std::sync::Arc::ptr_eq(&child.context.resource_processes, &parent.resource_processes));
        assert!(config_resource.prepare(&resource, "", &child.context).is_err());
        assert!(config_resource.prepare(&resource, "", &parent).is_ok());
        parent.execution_type = ExecutionKind::WhatIf;
        assert!(resource.set("{}", true, &parent).is_err());
        assert!(resource.export("", &parent).is_err());
        assert!(resource.delete("", &parent).is_err());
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
