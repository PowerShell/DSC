// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Configuration materialization without discovery or resource invocation.

use super::{
    Configurator,
    config_doc::{
        Configuration, DataType, IntOrExpression, MicrosoftDscMetadata, Resource, ValueOrCopy,
    },
    context::{Context, ProcessMode},
    depends_on::{invalid_dependency, parse_dependency},
    include::{self, Include, IncludeKind},
    validate_configuration_document_with_diagnostics,
};
use crate::{
    discovery::Discovery,
    dscerror::DscError,
    parser::{Statement, evaluate_with_redacted_diagnostics},
    progress::ProgressFormat,
    schemas::dsc_repo::{DscRepoSchema, RecognizedSchemaVersion, SchemaForm, SchemaUriPrefix},
    types::{FullyQualifiedTypeName, SemanticVersion},
    util::{is_secure_value, parse_input_to_json, resource_id},
};
use rust_i18n::t;
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const INCLUDE: &str = "Microsoft.DSC/Include";
const GROUP: &str = "Microsoft.DSC/Group";
const ASSERTION: &str = "Microsoft.DSC/Assertion";
type ResourceIdentity = (FullyQualifiedTypeName, String);

impl Configurator {
    /// Prepare a document for static evaluation without discovering its resources.
    ///
    /// # Errors
    /// Returns an error for an invalid document or an unsatisfied DSC version requirement.
    pub fn new_for_resolve(json: &str, dsc_version: SemanticVersion) -> Result<Self, DscError> {
        Self::new_for_resolve_with_sensitivity(json, dsc_version, false)
    }

    fn new_for_resolve_with_sensitivity(json: &str, dsc_version: SemanticVersion, sensitive: bool) -> Result<Self, DscError> {
        let mut configurator = Self::new_for_include_with_sensitivity(json, dsc_version, sensitive)?;
        configurator.context.process_mode =
            ProcessMode::StaticResolution(Box::new(ProcessMode::Normal));
        Ok(configurator)
    }

    /// Prepare a legacy, unresolved Include envelope with runtime-capable expression binding.
    /// Resources and extensions are not discovered or invoked.
    ///
    /// # Errors
    /// Returns an error for an invalid document or an unsatisfied DSC version requirement.
    pub fn new_for_include(json: &str, dsc_version: SemanticVersion) -> Result<Self, DscError> {
        Self::new_for_include_with_sensitivity(json, dsc_version, true)
    }

    fn new_for_include_with_sensitivity(json: &str, dsc_version: SemanticVersion, sensitive: bool) -> Result<Self, DscError> {
        let value: Value = serde_json::from_str(json)?;
        validate_document(&value, sensitive)?;
        let config = || Ok(serde_json::from_value::<Configuration>(value)?);
        let config = if sensitive {
            evaluate_with_redacted_diagnostics(config, || t!("configure.resolve.includeLoadFailed").to_string())?
        } else {
            config()?
        };
        if let Some(required) = config.directives.as_ref().and_then(|d| d.version.as_ref())
            && !required.matches(&dsc_version)
        {
            return Err(DscError::Validation(
                t!(
                    "configure.mod.versionNotSatisfied",
                    required_version = required,
                    current_version = dsc_version
                )
                .to_string(),
            ));
        }
        let mut context = Context::new();
        context.dsc_version = dsc_version;
        context.inherited_sensitive_inputs = sensitive;
        Ok(Self {
            json: json.to_owned(),
            config,
            context,
            discovery: Discovery::new(),
            statement_parser: Statement::new()?,
            progress_format: ProgressFormat::None,
        })
    }

    /// Materialize a prepared static configuration, embedding built-in includes and groups.
    ///
    /// # Errors
    /// Returns an error for runtime expressions, invalid dependencies, or unreadable includes.
    pub fn resolve(
        &mut self,
        base: &Path,
        preserve_properties: &[FullyQualifiedTypeName],
    ) -> Result<Configuration, DscError> {
        if !self.context.process_mode.is_static_resolution() {
            return Err(DscError::Validation(
                t!("configure.resolve.staticContextRequired").to_string(),
            ));
        }
        self.resolve_inner(base, &mut Vec::new(), preserve_properties)
    }

    fn resolve_inner(
        &mut self,
        base: &Path,
        files: &mut Vec<PathBuf>,
        preserve_properties: &[FullyQualifiedTypeName],
    ) -> Result<Configuration, DscError> {
        let mut config = self.config.clone();
        let mut resources = Vec::new();
        let mut excluded = HashSet::new();
        for resource in &config.resources {
            self.expand_resource(
                resource,
                base,
                files,
                &mut resources,
                &mut excluded,
                preserve_properties,
            )
            .map_err(|error| {
                DscError::Validation(
                    t!(
                        "configure.resolve.resourceError",
                        name = self.context.diagnostic_expression(&resource.name),
                        error = error
                    )
                    .to_string(),
                )
            })?;
        }
        let group_type: FullyQualifiedTypeName = GROUP.parse()?;
        let replacements: HashMap<_, _> = resources
            .iter()
            .filter(|r| r.resource_type == INCLUDE)
            .map(|r| {
                (
                    (r.resource_type.clone(), r.name.clone()),
                    (group_type.clone(), r.name.clone()),
                )
            })
            .collect();
        for resource in &mut resources {
            if resource.resource_type == INCLUDE {
                resource.resource_type = group_type.clone();
            }
            if let Some(dependencies) = &mut resource.depends_on {
                for dependency in dependencies {
                    let identity = parse_dependency(dependency, self.context.diagnostic_expression(dependency) != dependency)?;
                    let (resource_type, name) = replacements.get(&identity).unwrap_or(&identity);
                    let sensitive = self.context.is_sensitive_name(dependency);
                    *dependency = resource_id(resource_type, name);
                    if sensitive {
                        self.context.mark_sensitive_name(dependency.clone());
                    }
                }
            }
        }
        config.resources = order_resources(resources, &self.context)?;
        let excluded: HashSet<_> = excluded
            .into_iter()
            .map(|id| replacements.get(&id).cloned().unwrap_or(id))
            .collect();
        config.resources.retain(|resource| {
            !excluded.contains(&(resource.resource_type.clone(), resource.name.clone()))
        });
        for resource in &mut config.resources {
            if let Some(dependencies) = &mut resource.depends_on {
                let mut resolved = Vec::new();
                for dependency in dependencies.iter() {
                    let identity = parse_dependency(dependency, self.context.diagnostic_expression(dependency) != dependency)?;
                    if !excluded.contains(&identity) {
                        resolved.push(dependency_expression(&identity.0, &identity.1));
                    }
                }
                *dependencies = resolved;
            }
            resource.name = escape_string(&resource.name);
        }
        if let Some(outputs) = &mut config.outputs {
            let mut resolved = HashMap::new();
            for (name, output) in outputs.iter() {
                let secure = matches!(output.r#type, DataType::SecureString | DataType::SecureObject);
                let secure_output_error = || t!("configure.resolve.secureOutputEvaluationFailed", name = name).to_string();
                if let Some(condition) = &output.condition {
                    let mut evaluate = || self.statement_parser.parse_and_execute(condition, &self.context);
                    let condition = if secure { evaluate_with_redacted_diagnostics(evaluate, secure_output_error)? } else { evaluate()? };
                    if condition != Value::Bool(true) {
                        continue;
                    }
                }
                let ValueOrCopy::Value(expression) = &output.value_or_copy else {
                    return Err(DscError::NotSupported(
                        t!("configure.mod.copyNotSupported", name = name).to_string(),
                    ));
                };
                let evaluate = || self.statement_parser.parse_and_execute(expression, &self.context);
                let value = if secure {
                    evaluate_with_redacted_diagnostics(evaluate, secure_output_error)?
                } else {
                    let mut evaluate = evaluate;
                    evaluate()?
                };
                // Secure outputs are suppressed by deployment, not validated as parameter wrappers.
                if !secure {
                    super::validate_parameter_type(name, &value, &output.r#type)?;
                }
                let mut output = output.clone();
                output.condition = None;
                output.value_or_copy = ValueOrCopy::Value(constant_expression(&value)?);
                resolved.insert(name.clone(), output);
            }
            *outputs = resolved;
        }
        config.parameters = None;
        config.variables = None;
        config.functions = None;
        let sensitive = self.context.has_sensitive_expression_inputs()
            || self.statement_parser.value_may_produce_sensitive_value(&serde_json::to_value(&self.config)?);
        validate_document(&serde_json::to_value(&config)?, sensitive)?;
        Ok(config)
    }

    fn expand_resource(
        &mut self,
        resource: &Resource,
        base: &Path,
        files: &mut Vec<PathBuf>,
        resources: &mut Vec<Resource>,
        excluded: &mut HashSet<ResourceIdentity>,
        preserve_properties: &[FullyQualifiedTypeName],
    ) -> Result<(), DscError> {
        if let Some(copy) = &resource.copy {
            if copy.mode.is_some() || copy.batch_size.is_some() {
                return Err(DscError::NotSupported(
                    t!("configure.resolve.copyOptions").to_string(),
                ));
            }
            let count = match &copy.count {
                IntOrExpression::Int(count) => *count,
                IntOrExpression::Expression(expression) => self
                    .statement_parser
                    .parse_and_execute(expression, &self.context)?
                    .as_i64()
                    .ok_or_else(|| {
                        DscError::Validation(t!("configure.resolve.invalidCopyCount").to_string())
                    })?,
            };
            if count < 0 {
                return Err(DscError::Validation(
                    t!("configure.resolve.invalidCopyCount").to_string(),
                ));
            }
            let saved_mode = self.context.process_mode.clone();
            let saved_copy = self.context.copy.clone();
            let saved_loop_name = self.context.copy_current_loop_name.clone();
            self.context.process_mode.set(ProcessMode::Copy);
            self.context.copy_current_loop_name.clone_from(&copy.name);
            for index in 0..count {
                self.context.copy.insert(copy.name.clone(), index);
                let mut instance = resource.clone();
                instance.copy = None;
                if let Some(copy_loops) = instance
                    .metadata
                    .as_mut()
                    .and_then(|metadata| metadata.microsoft.as_mut())
                    .and_then(|microsoft| microsoft.copy_loops.as_mut())
                {
                    copy_loops.insert(copy.name.clone(), Value::from(index));
                }
                self.expand_resource(
                    &instance,
                    base,
                    files,
                    resources,
                    excluded,
                    preserve_properties,
                )?;
            }
            self.context.process_mode = saved_mode;
            self.context.copy = saved_copy;
            self.context.copy_current_loop_name = saved_loop_name;
            return Ok(());
        }
        let mut resource = resource.clone();
        let sensitive_name = super::value_is_expression(&resource.name)
            && self.statement_parser.redacts_expression_diagnostics(&resource.name, &self.context);
        resource.name = self
            .statement_parser
            .parse_and_execute(&resource.name, &self.context)?
            .as_str()
            .ok_or_else(|| {
                DscError::Validation(t!("configure.mod.nameResultNotString").to_string())
            })?
            .to_owned();
        if sensitive_name {
            self.context.mark_sensitive_name(resource.name.clone());
        }
        if let Some(dependencies) = &mut resource.depends_on {
            for dependency in dependencies {
                let redact = self.statement_parser.redacts_expression_diagnostics(dependency, &self.context);
                *dependency = self
                    .statement_parser
                    .parse_and_execute(dependency, &self.context)?
                    .as_str()
                    .ok_or_else(|| invalid_dependency(dependency, redact))?
                    .to_owned();
                parse_dependency(dependency, redact)?;
                if redact {
                    self.context.mark_sensitive_name(dependency.clone());
                }
            }
        }
        if let Some(condition) = &resource.condition
            && self
                .statement_parser
                .parse_and_execute(condition, &self.context)?
                != Value::Bool(true)
        {
            excluded.insert((resource.resource_type.clone(), resource.name.clone()));
            resource.properties = None;
            resources.push(resource);
            return Ok(());
        }
        resource.condition = None;
        let preserved = preserve_properties.contains(&resource.resource_type)
            && resource.resource_type != INCLUDE
            && resource.resource_type != GROUP
            && resource.resource_type != ASSERTION;
        // Consumed copy metadata must not mark serialized names as already unrolled.
        let copy_loops = resource
            .metadata
            .as_mut()
            .and_then(|metadata| metadata.microsoft.as_mut())
            .and_then(|microsoft| microsoft.copy_loops.take());
        if copy_loops.is_some()
            && let Some(metadata) = &mut resource.metadata
        {
            if metadata.microsoft.as_ref() == Some(&MicrosoftDscMetadata::default()) {
                metadata.microsoft = None;
            }
            if metadata.microsoft.is_none() && metadata.other.is_empty() {
                resource.metadata = None;
            }
        }
        if preserved
            && (self.context.process_mode.is(ProcessMode::Copy)
                || copy_loops.as_ref().is_some_and(|loops| !loops.is_empty()))
        {
            return Err(DscError::NotSupported(
                t!("configure.resolve.preservedCopy").to_string(),
            ));
        }
        let copy_context = copy_loops.map(|copy_loops| {
            let mut context = self.context.clone();
            context.restore_copy_loops(&copy_loops);
            context
        });
        let property_context = copy_context.as_ref().unwrap_or(&self.context);
        let properties = resource.properties.take();
        let sensitive = property_context.has_sensitive_expression_inputs() || properties.as_ref().is_some_and(|properties| {
            properties.values().any(|value| self.statement_parser.value_may_produce_sensitive_value(value))
        });
        resource.properties = if resource.resource_type == INCLUDE {
            let mut descriptor = properties.unwrap_or_default();
            let sensitive_path = sensitive || ["configurationFile", "parametersFile"].iter().any(|key| {
                descriptor.get(*key).is_some_and(super::value_contains_expression)
            });
            // Includes are ordinary resources: inline configurations receive a parent pass.
            for value in descriptor.values_mut() {
                *value = evaluate_without_input_diagnostics(&resource.resource_type, || {
                    evaluate_value(&mut self.statement_parser, property_context, value)
                })?;
            }
            let load = || {
                let input = serde_json::to_string(&descriptor)?;
                let include: Include = serde_json::from_str(&input)?;
                let (parameters, document) =
                    include::get_contents(&input, base).map_err(DscError::Validation)?;
                let parameters = parameters.as_deref().map(serde_json::from_str).transpose()?;
                let path = if let IncludeKind::ConfigurationFile(file) = include.configuration {
                    Some(include::normalize_path(Path::new(&file), base)
                        .map_err(DscError::Validation)?.canonicalize()?)
                } else {
                    None
                };
                Ok((parameters, document, path))
            };
            let (parameters, document, path) = if sensitive_path {
                evaluate_with_redacted_diagnostics(load, || t!("configure.resolve.includeLoadFailed").to_string())?
            } else {
                load()?
            };
            let child_base = if let Some(file) = &path {
                if files.contains(file) {
                    let chain = if sensitive_path {
                        crate::configure::parameters::SECURE_VALUE_REDACTED.to_string()
                    } else {
                        files.iter().chain(std::iter::once(file))
                            .map(|p| p.display().to_string()).collect::<Vec<_>>().join(" -> ")
                    };
                    return Err(DscError::Validation(
                        t!("configure.resolve.includeCycle", chain = chain)
                            .to_string(),
                    ));
                }
                files.push(file.clone());
                file.parent().unwrap_or(base)
            } else {
                base
            };
            let child = self.resolve_child(
                &document,
                parameters.as_ref(),
                child_base,
                files,
                preserve_properties,
                true,
            )?;
            if path.is_some() {
                files.pop();
            }
            Some(
                serde_json::to_value(child)?
                    .as_object()
                    .expect("configuration object")
                    .clone(),
            )
        } else if resource.resource_type == GROUP || resource.resource_type == ASSERTION {
            let document = serde_json::to_string(&properties.unwrap_or_default())?;
            let child = self.resolve_child(&document, None, base, files, preserve_properties, sensitive)?;
            Some(
                serde_json::to_value(child)?
                    .as_object()
                    .expect("configuration object")
                    .clone(),
            )
        } else if preserved {
            properties
        } else {
            properties
                .as_ref()
                .map(|properties| {
                    let value = evaluate_without_input_diagnostics(&resource.resource_type, || {
                        evaluate_value(
                            &mut self.statement_parser,
                            property_context,
                            &Value::Object(properties.clone()),
                        )
                    })?;
                    Ok::<_, DscError>(
                        escape_literals(value)?
                            .as_object()
                            .expect("properties object")
                            .clone(),
                    )
                })
                .transpose()?
        };
        if resource.resources.is_some() {
            return Err(DscError::NotSupported(
                t!("configure.resolve.nestedResources").to_string(),
            ));
        }
        resources.push(resource);
        Ok(())
    }

    fn resolve_child(
        &self,
        document: &str,
        parameters: Option<&Value>,
        base: &Path,
        files: &mut Vec<PathBuf>,
        preserve_properties: &[FullyQualifiedTypeName],
        sensitive: bool,
    ) -> Result<Configuration, DscError> {
        let json = if sensitive {
            evaluate_with_redacted_diagnostics(|| parse_input_to_json(document), || {
                t!("configure.resolve.includeLoadFailed").to_string()
            })?
        } else {
            parse_input_to_json(document)?
        };
        let mut child = Self::new_for_resolve_with_sensitivity(&json, self.context.dsc_version.clone(), sensitive)?;
        child.set_context(parameters)?;
        child.resolve_inner(base, files, preserve_properties)
    }
}

fn validate_document(value: &Value, hide_document: bool) -> Result<(), DscError> {
    let schema = Configuration::generate_schema(
        RecognizedSchemaVersion::default(),
        SchemaForm::Bundled,
        SchemaUriPrefix::AkaDotMs,
    );
    validate_configuration_document_with_diagnostics(&serde_json::to_value(schema)?, value, hide_document)
}

fn evaluate_without_input_diagnostics(resource_type: &FullyQualifiedTypeName, evaluate: impl FnOnce() -> Result<Value, DscError>) -> Result<Value, DscError> {
    evaluate_with_redacted_diagnostics(evaluate, || t!("configure.resolve.inputEvaluationFailed", resource_type = resource_type).to_string())
}

pub(super) fn evaluate_value(
    parser: &mut Statement,
    context: &Context,
    value: &Value,
) -> Result<Value, DscError> {
    match value {
        Value::String(value) => parser.parse_and_execute(value, context),
        Value::Array(values) => values
            .iter()
            .map(|v| evaluate_value(parser, context, v))
            .collect(),
        Value::Object(_) if is_secure_value(value) => Ok(value.clone()),
        Value::Object(values) => values
            .iter()
            .map(|(k, v)| Ok((k.clone(), evaluate_value(parser, context, v)?)))
            .collect::<Result<Map<_, _>, DscError>>()
            .map(Value::Object),
        _ => Ok(value.clone()),
    }
}

fn escape_string(value: &str) -> String {
    if value.starts_with('[') {
        format!("[{value}")
    } else {
        value.to_owned()
    }
}

fn escape_literals(value: Value) -> Result<Value, DscError> {
    match value {
        Value::String(value) => Ok(Value::String(escape_string(&value))),
        Value::Array(values) if values.iter().any(Value::is_array) => {
            // Deployment rejects literal nested arrays but accepts typed expression results.
            constant_expression(&Value::Array(values)).map(Value::String)
        }
        Value::Array(values) => values.into_iter().map(escape_literals).collect(),
        Value::Object(_) if is_secure_value(&value) => Ok(value),
        Value::Object(values) => values
            .into_iter()
            .map(|(k, v)| Ok((k, escape_literals(v)?)))
            .collect::<Result<Map<_, _>, DscError>>()
            .map(Value::Object),
        value => Ok(value),
    }
}

fn constant_expression(value: &Value) -> Result<String, DscError> {
    Ok(format!(
        "[json('{}')]",
        serde_json::to_string(value)?.replace('\'', "''")
    ))
}

fn dependency_expression(resource_type: &str, name: &str) -> String {
    format!(
        "[resourceId('{}','{}')]",
        resource_type,
        name.replace('\'', "''")
    )
}

fn order_resources(resources: Vec<Resource>, context: &Context) -> Result<Vec<Resource>, DscError> {
    let mut identities = HashMap::new();
    for (index, resource) in resources.iter().enumerate() {
        if identities
            .insert(
                (resource.resource_type.clone(), resource.name.clone()),
                index,
            )
            .is_some()
        {
            return Err(DscError::Validation(
                t!(
                    "configure.dependsOn.duplicateResource",
                    name = context.diagnostic_expression(&resource.name),
                    type_name = resource.resource_type
                )
                .to_string(),
            ));
        }
    }
    let mut result = Vec::new();
    let mut states = vec![0; resources.len()];
    for index in 0..resources.len() {
        visit(index, &resources, &identities, &mut states, &mut result, context)?;
    }
    Ok(result)
}

fn visit(
    index: usize,
    resources: &[Resource],
    identities: &HashMap<ResourceIdentity, usize>,
    states: &mut [u8],
    result: &mut Vec<Resource>,
    context: &Context,
) -> Result<(), DscError> {
    let resource = &resources[index];
    match states[index] {
        2 => return Ok(()),
        1 => {
            return Err(DscError::Validation(
                t!(
                    "configure.dependsOn.circularDependency",
                    resource = context.diagnostic_expression(&resource.name)
                )
                .to_string(),
            ));
        }
        _ => {}
    }
    states[index] = 1;
    for id in resource.depends_on.iter().flatten() {
        let identity = parse_dependency(id, context.has_sensitive_expression_inputs() || context.is_sensitive_name(id))?;
        let dependency_index = identities.get(&identity).ok_or_else(|| {
            DscError::Validation(
                t!(
                    "configure.dependsOn.dependencyNotFound",
                    dependency_name = context.diagnostic_expression(id),
                    resource_name = context.diagnostic_expression(&resource.name)
                )
                .to_string(),
            )
        })?;
        visit(*dependency_index, resources, identities, states, result, context)?;
    }
    states[index] = 2;
    result.push(resource.clone());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document(resources: Value) -> Value {
        json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
            "resources": resources,
        })
    }

    fn resolve(value: &Value, parameters: Option<&Value>) -> Result<Value, DscError> {
        let mut configurator =
            Configurator::new_for_resolve(&value.to_string(), "3.4.0".parse().unwrap())?;
        configurator.set_context(parameters)?;
        serde_json::to_value(configurator.resolve(Path::new("."), &[])?).map_err(DscError::from)
    }

    #[test]
    fn static_resolve_typed_values_and_roundtrip() {
        let mut config = document(json!([{
            "type": "NotInstalled/Resource", "name": "[concat('Ex', 'ample')]",
            "properties": {
                "number": "[add(1,2)]", "flag": "[true()]",
                "nested": [["[int('4')]", {"literal": "[[envvar('PATH')]"}]],
                "provided": "[parameters('count')]", "variable": "[variables('value')]",
            }
        }]));
        config["parameters"] = json!({"count": {"type": "int", "defaultValue": 10}});
        config["variables"] = json!({"value": {"nested": ["[add(2,3)]"]}});
        let result = resolve(&config, Some(&json!({"parameters":{"count":7}}))).unwrap();
        let properties = &result["resources"][0]["properties"];
        assert_eq!(properties["number"], 3);
        assert_eq!(properties["flag"], true);
        let nested = Statement::new()
            .unwrap()
            .parse_and_execute(properties["nested"].as_str().unwrap(), &Context::new())
            .unwrap();
        assert_eq!(nested[0][0], 4);
        assert_eq!(nested[0][1]["literal"], "[envvar('PATH')]");
        assert_eq!(properties["provided"], 7);
        assert_eq!(properties["variable"], json!({"nested":[5]}));
        assert_eq!(result, resolve(&result, None).unwrap());
        assert!(result.get("parameters").is_none());
    }

    #[test]
    fn static_resolve_preserves_opaque_secure_wrappers() {
        let config = document(json!([{
            "type":"Unknown/Resource","name":"Secure",
            "properties":{
                "direct":{"secureString":"[parameters('missing')]"},
                "array":[{"secureObject":{"token":"[envvar('PATH')]"}}],
                "plain":"[string(5)]"
            }
        }]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(
            result["resources"][0]["properties"]["direct"],
            config["resources"][0]["properties"]["direct"]
        );
        assert_eq!(
            result["resources"][0]["properties"]["array"],
            config["resources"][0]["properties"]["array"]
        );
        assert_eq!(result["resources"][0]["properties"]["plain"], "5");
        assert_eq!(result, resolve(&result, None).unwrap());
    }

    #[test]
    fn static_resolve_runtime_functions_are_blocked_in_all_modes() {
        for expression in [
            "[envvar('PATH')]",
            "[context()]",
            "[reference('Example:One')]",
            "[secret('password')]",
            "[tryWhich('dsc')]",
            "[utcNow()]",
            "[systemRoot()]",
            "[path('a','b')]",
            "[properties()]",
            "[restartRequired()]",
            "[stateChanged('Example:One')]",
            "[stdout()]",
            "[map(createArray(1), lambda('x', envvar('PATH')))]",
        ] {
            let config = document(json!([{
                "type":"Unknown/Resource", "name":"Example", "properties":{"value":expression}
            }]));
            let error = resolve(&config, None).unwrap_err().to_string();
            assert!(
                error.contains("requires runtime information"),
                "{expression}: {error}"
            );
        }
        let mut config = document(json!([]));
        config["parameters"] = json!({"value":{"type":"string","defaultValue":"[utcNow()]" }});
        assert!(
            resolve(&config, None)
                .unwrap_err()
                .to_string()
                .contains("utcNow")
        );
    }

    #[test]
    fn static_resolve_user_functions_keep_safety_policy() {
        let mut config = document(json!([{
            "type":"Unknown/Resource", "name":"Example", "properties":{"value":"[test.value()]"}
        }]));
        config["functions"] = json!([{"namespace":"test","members":{
            "value":{"parameters":[],"output":{"type":"string","value":"[concat('a','b')]"}}
        }}]);
        assert_eq!(
            resolve(&config, None).unwrap()["resources"][0]["properties"]["value"],
            "ab"
        );
        config["functions"][0]["members"]["value"]["output"]["value"] = json!("[envvar('PATH')]");
        assert!(
            resolve(&config, None)
                .unwrap_err()
                .to_string()
                .contains("requires runtime information")
        );
    }

    #[test]
    fn static_resolve_nested_modes_keep_static_restrictions() {
        let default = "[map(range(0,2),lambda('x',test.increment(lambdaVariables('x'))))]";
        let mut config = document(json!([{
            "type":"Unknown/Resource","name":"[format('Item-{0}',copyIndex())]",
            "copy":{"name":"items","count":2},
            "properties":{
                "values":"[map(parameters('values'),lambda('x',test.increment(lambdaVariables('x'))))]",
                "zIndex":"[copyIndex()]"
            }
        }]));
        config["parameters"] = json!({"values":{"type":"array","defaultValue":default}});
        config["functions"] = json!([{"namespace":"test","members":{
            "increment":{"parameters":[{"name":"value","type":"int"}],
                "output":{"type":"int","value":"[add(parameters('value'),1)]"}}
        }}]);
        let result = resolve(&config, None).unwrap();
        assert_eq!(
            result["resources"][1]["properties"]["values"],
            json!([2, 3])
        );
        assert_eq!(result["resources"][1]["properties"]["zIndex"], 1);

        config["functions"][0]["members"]["increment"]["output"]["value"] =
            json!("[length(envvar('PATH'))]");
        for value in [json!(default), json!([1, 2])] {
            config["parameters"]["values"]["defaultValue"] = value;
            let error = resolve(&config, None).unwrap_err().to_string();
            assert!(error.contains("requires runtime information"), "{error}");
        }
    }

    #[test]
    fn static_resolve_hides_sensitive_child_binding_errors() {
        let parent = Configurator::new_for_resolve(
            &document(json!([])).to_string(), "3.4.0".parse().unwrap(),
        ).unwrap();
        let mut child = document(json!([]));
        child["parameters"] = json!({"count": {"type": "int", "minValue": 90000, "defaultValue": 54321}});
        let child = child.to_string();
        let supplied = json!({"parameters": {"count": 65432}});
        for (parameters, rejected) in [(Some(&supplied), "65432"), (None, "54321")] {
            let error = parent.resolve_child(&child, parameters, Path::new("."), &mut vec![], &[], false)
                .unwrap_err().to_string();
            assert!(error.contains("minimum value"), "{error}");
            let error = parent.resolve_child(&child, parameters, Path::new("."), &mut vec![], &[], true)
                .unwrap_err().to_string();
            assert!(error.contains("binding details are redacted"), "{error}");
            assert!(!error.contains(rejected), "{error}");
        }
    }

    #[test]
    fn static_resolve_assertion_uses_child_scope() {
        let mut child = document(json!([{
            "type":"Unknown/Resource","name":"Child","properties":{"text":"[parameters('text')]"}
        }]));
        child["parameters"] = json!({"text":{"type":"string","defaultValue":"child"}});
        let mut config = document(json!([{
            "type":ASSERTION,"name":"Assertion","properties":child
        }]));
        config["parameters"] = json!({"text":{"type":"string","defaultValue":"parent"}});
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"][0]["type"], ASSERTION);
        assert_eq!(
            result["resources"][0]["properties"]["resources"][0]["properties"]["text"],
            "child"
        );
    }

    #[test]
    fn static_resolve_preserves_custom_properties_inside_groups_and_includes() {
        let custom = json!({
            "type":"Unknown/Group","name":"Custom",
            "properties":{"expression":"[parameters('childOnly')]","runtime":"[envvar('PATH')]"}
        });
        let child = document(json!([custom]));
        let config = document(json!([{
            "type":GROUP,"name":"Group","properties":document(json!([{
                "type":INCLUDE,"name":"Include","properties":{"configurationContent":child.to_string()}
            }]))
        }]));
        assert!(resolve(&config, None).is_err());
        let mut configurator =
            Configurator::new_for_resolve(&config.to_string(), "3.4.0".parse().unwrap()).unwrap();
        configurator.set_context(None).unwrap();
        let result = serde_json::to_value(
            configurator
                .resolve(Path::new("."), &["unknown/GROUP".parse().unwrap()])
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            result["resources"][0]["properties"]["resources"][0]["properties"]["resources"][0],
            custom
        );
    }

    #[test]
    fn static_resolve_rejects_preserved_properties_in_copy_loops() {
        let config = document(json!([{
            "type":"Unknown/Group","name":"[format('[Item-{0}]',copyIndex())]",
            "copy":{"name":"items","count":2},
            "properties":{"index":"[copyIndex()]"}
        }]));
        let mut configurator =
            Configurator::new_for_resolve(&config.to_string(), "3.4.0".parse().unwrap()).unwrap();
        configurator.set_context(None).unwrap();
        let error = configurator
            .resolve(Path::new("."), &["Unknown/Group".parse().unwrap()])
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Property preservation cannot be combined")
        );
    }

    #[test]
    fn static_resolve_include_envelope_allows_runtime_binding() {
        let mut config = document(json!([]));
        config["parameters"] = json!({"text":{"type":"string","defaultValue":"[envvar('PATH')]"}});
        config["variables"] = json!({"text":"[envvar('PATH')]"});
        let mut configurator =
            Configurator::new_for_include(&config.to_string(), "3.4.0".parse().unwrap()).unwrap();
        configurator.set_context(None).unwrap();
        assert_eq!(
            configurator.context.parameters["text"].0,
            std::env::var("PATH").unwrap()
        );
        assert_eq!(
            *configurator.context.variable("text").unwrap(),
            std::env::var("PATH").unwrap()
        );
        assert!(configurator.resolve(Path::new("."), &[]).is_err());
        assert!(
            resolve(&config, None)
                .unwrap_err()
                .to_string()
                .contains("requires runtime information")
        );
    }

    #[test]
    fn static_resolve_consumes_saved_copy_context_without_leaking_it() {
        let mut config = document(json!([{
            "type":"Unknown/Resource","name":"[[literal]",
            "metadata":{"Microsoft.DSC":{"copyLoops":{"items":4}},"custom":"retained"},
            "properties":{"index":"[copyIndex()]","named":"[copyIndex('items',2)]"}
        }]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"][0]["properties"]["index"], 4);
        assert_eq!(result["resources"][0]["properties"]["named"], 6);
        assert_eq!(result["resources"][0]["metadata"]["custom"], "retained");
        assert!(
            result["resources"][0]["metadata"]["Microsoft.DSC"]
                .get("copyLoops")
                .is_none()
        );
        assert_eq!(result, resolve(&result, None).unwrap());

        config["resources"].as_array_mut().unwrap().push(json!({
            "type":"Unknown/Resource","name":"Outside",
            "properties":{"index":"[copyIndex()]"}
        }));
        assert!(resolve(&config, None).is_err());
    }

    #[test]
    fn static_resolve_active_copy_overrides_saved_iteration() {
        let config = document(json!([{
            "type":"Unknown/Resource","name":"[format('Item-{0}',copyIndex())]",
            "copy":{"name":"items","count":2},
            "metadata":{"Microsoft.DSC":{"copyLoops":{"items":9}}},
            "properties":{"index":"[copyIndex()]"}
        }]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"][0]["properties"]["index"], 0);
        assert_eq!(result["resources"][1]["properties"]["index"], 1);
        assert_eq!(result, resolve(&result, None).unwrap());
    }

    #[test]
    fn static_resolve_rejects_preserving_saved_copy_context() {
        let config = document(json!([{
            "type":"Unknown/Group","name":"Saved",
            "metadata":{"Microsoft.DSC":{"copyLoops":{"items":4}}},
            "properties":{"index":"[copyIndex()]"}
        }]));
        let mut configurator =
            Configurator::new_for_resolve(&config.to_string(), "3.4.0".parse().unwrap()).unwrap();
        configurator.set_context(None).unwrap();
        assert!(
            configurator
                .resolve(Path::new("."), &["Unknown/Group".parse().unwrap()])
                .is_err()
        );
    }

    #[test]
    fn static_resolve_embeds_scoped_includes_and_rewrites_dependencies() {
        let mut child = document(json!([{
            "type":"Unknown/Resource", "name":"Child", "properties":{"value":"[[parameters('text')]"}
        }]));
        child["parameters"] = json!({"text":{"type":"string"}});
        let mut config = document(json!([
            {"type":"Unknown/Resource", "name":"Last", "dependsOn":["[resourceId('Microsoft.DSC/Include','First')]"]},
            {"type":"microsoft.dsc/INCLUDE", "name":"First", "properties":{
                "configuration":child, "parameters":{"text":"[parameters('parent')]"}
            }},
            {"type":INCLUDE, "name":"Other", "properties":{
                "configuration":child, "parameters":{"text":"other"}
            }}
        ]));
        config["parameters"] = json!({"parent":{"type":"string","defaultValue":"parent"}});
        let result = resolve(&config, None).unwrap();
        let resources = &result["resources"];
        assert_eq!(resources[0]["type"], GROUP);
        assert_eq!(
            resources[0]["properties"]["resources"][0]["properties"]["value"],
            "parent"
        );
        assert_eq!(resources[1]["name"], "Last");
        assert_eq!(
            resources[1]["dependsOn"][0],
            "[resourceId('Microsoft.DSC/Group','First')]"
        );
        assert_eq!(
            resources[2]["properties"]["resources"][0]["properties"]["value"],
            "other"
        );
        assert_eq!(result, resolve(&result, None).unwrap());
    }

    #[test]
    fn static_resolve_orders_transitive_dependencies_and_rejects_cycles() {
        let mut config = document(json!([
            {"type":"Unknown/Resource","name":"Last","dependsOn":["[resourceId('Unknown/Resource','Middle')]"]},
            {"type":"Unknown/Resource","name":"Middle","dependsOn":["[resourceId('Unknown/Resource','First')]"]},
            {"type":"Unknown/Resource","name":"First"}
        ]));
        let result = resolve(&config, None).unwrap();
        let names: Vec<_> = result["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["First", "Middle", "Last"]);
        config["resources"][2]["dependsOn"] = json!(["[resourceId('Unknown/Resource','Last')]"]);
        let error = resolve(&config, None).unwrap_err().to_string();
        assert!(error.to_lowercase().contains("circular"), "{error}");
        config["resources"][2]["dependsOn"] = json!(["[resourceId('Unknown/Resource','Missing')]"]);
        assert!(resolve(&config, None).is_err());
    }

    #[test]
    fn static_resolve_resource_identities_follow_type_case_rules() {
        let mut config = document(json!([
            {"type":"Unknown/Resource","name":"Last","dependsOn":["[resourceId('unknown/RESOURCE','First')]"]},
            {"type":"UNKNOWN/resource","name":"First"},
            {"type":"Unknown/Resource","name":"first"}
        ]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"][0]["name"], "First");
        assert_eq!(result["resources"][1]["name"], "Last");
        assert_eq!(result["resources"][2]["name"], "first");
        assert_eq!(result, resolve(&result, None).unwrap());

        config["resources"][2]["name"] = json!("First");
        assert!(resolve(&config, None).is_err());
    }

    #[test]
    fn static_resolve_copy_conditions_and_group_collision() {
        let config = document(json!([{
            "type":"Unknown/Resource", "name":"[format('Item{0}',copyIndex())]",
            "copy":{"name":"items","count":"[add(1,2)]"},
            "condition":"[less(copyIndex(),2)]", "properties":{"index":"[copyIndex()]"}
        }]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"].as_array().unwrap().len(), 2);
        assert_eq!(result["resources"][1]["name"], "Item1");
        assert_eq!(result["resources"][1]["properties"]["index"], 1);
        assert!(result["resources"][1].get("copy").is_none());

        let config = document(json!([
            {"type":INCLUDE,"name":"Same","properties":{"configuration":document(json!([]))}},
            {"type":GROUP,"name":"Same","properties":document(json!([]))}
        ]));
        assert!(resolve(&config, None).is_err());
    }

    #[test]
    fn static_resolve_preserves_order_through_excluded_dependencies() {
        let config = document(json!([
            {"type":"Unknown/Resource","name":"Last","dependsOn":["[resourceId('unknown/resource','Skipped')]"]},
            {"type":"Unknown/Resource","name":"Skipped","condition":"[false()]",
                "dependsOn":["[resourceId('Unknown/Resource','First')]"],
                "properties":{"unreachable":"[envvar('PATH')]"}},
            {"type":"Unknown/Resource","name":"First"}
        ]));
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["resources"].as_array().unwrap().len(), 2);
        assert_eq!(result["resources"][0]["name"], "First");
        assert_eq!(result["resources"][1]["name"], "Last");
        assert_eq!(result["resources"][1]["dependsOn"], json!([]));
        assert_eq!(result, resolve(&result, None).unwrap());
    }

    #[test]
    fn static_resolve_dynamic_copy_dependencies_and_punctuation() {
        let config = document(json!([
            {"type":"Unknown/Resource","name":"[format('Second-{0}',copyIndex())]",
                "copy":{"name":"seconds","count":2},
                "dependsOn":["[resourceId('Unknown/Resource',format('First-{0}',copyIndex()))]"]},
            {"type":"Unknown/Resource","name":"[format('First-{0}',copyIndex())]",
                "copy":{"name":"firsts","count":2}}
        ]));
        let result = resolve(&config, None).unwrap();
        let names: Vec<_> = result["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["First-0", "Second-0", "First-1", "Second-1"]);
        assert_eq!(result, resolve(&result, None).unwrap());
    }

    #[test]
    fn static_resolve_outputs_are_typed_constants() {
        let mut config = document(json!([]));
        config["outputs"] = json!({
            "number":{"type":"int","condition":null,"value":"[add(1,2)]"},
            "text":{"type":"string","condition":null,"value":"[[literal]"},
            "secureText":{"type":"secureString","value":"example-only"},
            "secureObject":{"type":"secureObject","value":"[json('{\"example\":1}')]"},
        });
        let result = resolve(&config, None).unwrap();
        assert_eq!(result["outputs"]["secureText"]["type"], "secureString");
        assert_eq!(result["outputs"]["secureObject"]["type"], "secureObject");
        assert_eq!(result, resolve(&result, None).unwrap());
        config["outputs"]["number"]["value"] = json!("[envvar('PATH')]");
        assert!(resolve(&config, None).is_err());
    }

    #[test]
    fn static_resolve_validates_schema_and_parameters_without_discovery() {
        assert!(resolve(&json!({"resources":[]}), None).is_err());
        let mut config = document(json!([]));
        config["parameters"] = json!({"required":{"type":"int","minValue":3}});
        assert!(resolve(&config, None).is_err());
        assert!(resolve(&config, Some(&json!({"parameters":{"required":2}}))).is_err());
        assert!(resolve(&config, Some(&json!({"parameters":{"required":3}}))).is_ok());
    }
}
