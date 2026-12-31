// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::configure::config_doc::{ExecutionInformation, ResourceDirective};
use crate::configure::context::{Context, ProcessMode};
use crate::configure::parameters::{SecureObject, SecureString, import_parameters};
use crate::configure::{config_doc::{ExecutionKind, IntOrExpression, Metadata, Parameter, Resource, ResourceDiscoveryMode, RestartRequired, ValueOrCopy}};
use crate::discovery::discovery_trait::DiscoveryFilter;
use crate::dscerror::DscError;
use crate::dscresources::dscresource::ResourceCapability;
use crate::dscresources::{
    dscresource::{get_diff_with_diagnostics, validate_properties, get_adapter_input_kind, redact, redact_expression_inputs, redact_with_schema, validate_json_with_diagnostics},
    config_resource::ConfigResource,
    resource_manifest::{AdapterInputKind, ExportSchemaKind, ExportSchemaOrFiltering, Kind, SchemaKind},
};
use crate::discovery::{Discovery, ResourceKind};
use crate::parser::{Statement, evaluate_with_redacted_diagnostics};
use crate::progress::{Failure, ProgressBar, ProgressFormat};
use crate::schemas::dsc_repo::DscRepoSchema;
use crate::resources::{
    invoke_result::{DeleteResult, DeleteResultKind, GetResult, SetResult, TestResult, ExportResult, ResourceSetResponse, get_in_desired_state},
    resource_invoke::ResourceInvoke,
};
use crate::types::{FullyQualifiedTypeName, SemanticVersion};
use crate::util::{resource_id, is_secure_value};
use self::config_doc::{Configuration, DataType, MicrosoftDscMetadata, Operation, SecurityContextKind};
use self::depends_on::get_resource_invocation_order;
use self::config_result::{ConfigurationExportResult, ConfigurationGetResult, ConfigurationSetResult, ConfigurationTestResult};
use self::constraints::{check_length, check_number_limits_redacted, check_allowed_values};
use dsc_lib_security_context::{SecurityContext, get_security_context};
use rust_i18n::t;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use time::{OffsetDateTime, macros::format_description};
use tracing::{debug, info, trace, warn};

pub mod context;
pub mod config_doc;
pub mod config_result;
pub mod constraints;
pub mod depends_on;
pub mod parameters;
pub mod include;
pub mod resolve;
mod export_filter;
pub(crate) mod schema_cache;

pub(crate) fn has_unclassified_input_envelope(resource: &dyn ResourceInvoke) -> bool {
    resource.is_group() || resource.as_dsc_resource()
        .is_some_and(|resource| matches!(resource.kind, Kind::Adapter | Kind::Importer))
}

pub(crate) fn input_diagnostic_schema(resource: &dyn ResourceInvoke) -> Option<Value> {
    if has_unclassified_input_envelope(resource) {
        return None;
    }
    if let Some(schema) = resource.schema_as_map() {
        return Some(Value::Object(schema));
    }
    let resource = resource.as_dsc_resource()?;
    if let Some(SchemaKind::Embedded(schema)) = resource.manifest.as_ref().and_then(|manifest| manifest.schema.as_ref()) {
        return Some(schema.clone());
    }
    schema_cache::get_resource_schema(resource, resource)
}

fn export_input_adds_sensitivity(resource: &dyn ResourceInvoke, properties: &Map<String, Value>) -> bool {
    if properties.is_empty() {
        return false;
    }
    let Some(resource) = resource.as_dsc_resource() else { return true; };
    if resource.require_adapter.is_some() {
        return true;
    }
    let manifest = resource.manifest.as_ref();
    match manifest.and_then(|manifest| manifest.export.as_ref())
        .and_then(|export| export.schema_or_filtering.as_ref()) {
        Some(ExportSchemaOrFiltering::Schema(ExportSchemaKind::Embedded(schema))) => {
            let input = Value::Object(properties.clone());
            redact_expression_inputs(&input, schema) != input
        },
        Some(ExportSchemaOrFiltering::Schema(ExportSchemaKind::Command(_))) => true,
        _ => manifest.is_some_and(|manifest| manifest.export.is_some() && manifest.validate.is_some()),
    }
}

fn diagnostic_state(resource: &dyn ResourceInvoke, state: &str, context: &Context) -> Value {
    if context.has_sensitive_evaluated_inputs() {
        return Value::String(parameters::SECURE_VALUE_REDACTED.to_string());
    }
    match (input_diagnostic_schema(resource), serde_json::from_str::<Value>(state)) {
        (Some(schema), Ok(value)) => redact_expression_inputs(&value, &schema),
        _ => Value::String(parameters::SECURE_VALUE_REDACTED.to_string()),
    }
}

fn store_reference(context: &mut Context, resource: &dyn ResourceInvoke, id: String, value: Value) {
    context.refresh_property_sensitivity(resource);
    let sensitive = context.sensitive_invocation_arguments.load(Ordering::Relaxed)
        || context.has_sensitive_expression_inputs() || reference_output_is_sensitive(context, resource, &value);
    context.insert_reference(id, value, sensitive);
}

fn reference_output_is_sensitive(context: &Context, resource: &dyn ResourceInvoke, value: &Value) -> bool {
    // Configuration resources report output sensitivity explicitly. A missing manifest schema
    // does not make their projected state unclassified.
    if resource.as_dsc_resource().is_some_and(|resource| matches!(resource.as_config_resource(), Ok(Some(_)))) {
        return false;
    }
    let is_sensitive = |schema: &Value| {
        let redacts = |state: &Value| redact_with_schema(state, schema) != *state;
        redacts(value) || value.as_array().is_some_and(|states| states.iter().any(redacts))
    };
    let Some(schema) = input_diagnostic_schema(resource) else { return true; };
    if is_sensitive(&schema) {
        return true;
    }
    if let Some(output) = resource.as_action().and_then(|action| action.output_schema.as_ref()) {
        return is_sensitive(&Value::Object(output.clone()));
    }
    resource.as_dsc_resource().is_some_and(|resource| resource.require_adapter.is_some())
        && schema.get("x-dsc-outputSchema").is_some()
        && context.schema_validators.get_or_compile(schema.to_string(), schema_cache::SchemaVariant::AdapterOutput)
            .map_or(true, |compiled| is_sensitive(&compiled.schema))
}

/// Validate the original configuration document without exposing unclassified inputs.
///
/// # Errors
///
/// Returns an error if the schema cannot be compiled or the configuration is invalid.
#[cfg(test)]
fn validate_configuration_document(schema: &Value, value: &Value) -> Result<(), DscError> {
    validate_configuration_document_with_diagnostics(schema, value, false)
}

/// Hide the entire document from diagnostics when it contains inherited sensitive inputs.
///
/// # Errors
///
/// Returns an error if the schema cannot be compiled or the configuration is invalid.
pub fn validate_configuration_document_with_diagnostics(schema: &Value, value: &Value, hide_document: bool) -> Result<(), DscError> {
    fn redact_resource_inputs(value: &mut Value, hidden: &Value) {
        if let Some(resources) = value.as_array_mut() {
            for resource in resources {
                let Some(fields) = resource.as_object_mut() else {
                    *resource = hidden.clone();
                    continue;
                };
                for (key, value) in fields {
                    if key.eq_ignore_ascii_case("properties")
                        || (key == "name" && value.as_str().is_some_and(value_is_expression)) {
                        *value = hidden.clone();
                    } else if key.eq_ignore_ascii_case("resources") {
                        redact_resource_inputs(value, hidden);
                    } else if !matches!(key.as_str(), "name" | "type" | "requireVersion" | "apiVersion"
                        | "directives" | "executionInformation") {
                        *value = hidden.clone();
                    }
                }
            }
        } else {
            *value = hidden.clone();
        }
    }

    fn redact_declaration(declaration: &mut Value, hidden: &Value) {
        match declaration.get("type").and_then(|kind| DataType::deserialize(kind).ok()) {
            Some(DataType::SecureString | DataType::SecureObject) => {
                if let Some(declaration) = declaration.as_object_mut() {
                    for (key, value) in declaration {
                        let numeric_constraint = matches!(key.as_str(), "minValue" | "maxValue" | "minLength" | "maxLength");
                        if !(matches!(key.as_str(), "type" | "description" | "metadata")
                            || (numeric_constraint && value.is_i64())) {
                            *value = hidden.clone();
                        }
                    }
                }
            },
            None => *declaration = hidden.clone(),
            _ => {
                if let Some(declaration) = declaration.as_object_mut() {
                    for (key, value) in declaration {
                        if matches!(key.as_str(), "defaultValue" | "value") {
                            *value = hidden.clone();
                        }
                    }
                }
            },
        }
    }

    fn redact_declarations(value: &mut Value, hidden: &Value) {
        if let Some(declarations) = value.as_object_mut() {
            for declaration in declarations.values_mut() {
                redact_declaration(declaration, hidden);
            }
        } else {
            *value = hidden.clone();
        }
    }

    fn redact_functions(value: &mut Value, hidden: &Value) {
        let Some(functions) = value.as_array_mut() else {
            *value = hidden.clone();
            return;
        };
        for function in functions {
            let Some(members) = function.get_mut("members").and_then(Value::as_object_mut) else {
                *function = hidden.clone();
                continue;
            };
            for member in members.values_mut() {
                if let Some(fields) = member.as_object_mut() {
                    for (key, value) in fields {
                        if !matches!(key.as_str(), "parameters" | "output") {
                            *value = hidden.clone();
                        }
                    }
                }
                if let Some(parameters) = member.get_mut("parameters") {
                    if let Some(parameters) = parameters.as_array_mut() {
                        for parameter in parameters {
                            redact_declaration(parameter, hidden);
                        }
                    } else {
                        *parameters = hidden.clone();
                    }
                }
                if let Some(output) = member.get_mut("output") {
                    redact_declaration(output, hidden);
                } else {
                    *member = hidden.clone();
                }
            }
        }
    }

    validate_json_with_diagnostics("Configuration", schema, value, |value| {
        let hidden = Value::String(parameters::SECURE_VALUE_REDACTED.to_string());
        if hide_document {
            return hidden;
        }
        let mut diagnostic = redact_with_schema(value, schema);
        let Some(fields) = diagnostic.as_object_mut() else { return hidden; };
        for (key, value) in fields {
            match key.as_str() {
                "parameters" => redact_declarations(value, &hidden),
                "outputs" | "variables" => *value = hidden.clone(),
                "functions" => redact_functions(value, &hidden),
                "resources" => redact_resource_inputs(value, &hidden),
                "$schema" | "contentVersion" | "directives" | "executionInformation" | "metadata" => {},
                _ => *value = hidden.clone(),
            }
        }
        diagnostic
    })
}

fn local_now() -> OffsetDateTime {
    OffsetDateTime::now_local().unwrap_or_else(|err| {
        warn!("{}", t!("configure.mod.localTimeUnavailable", error = err));
        OffsetDateTime::now_utc()
    })
}

fn format_datetime(datetime: OffsetDateTime) -> String {
    // Keep the existing 0/3/6/9 fractional digits and explicit UTC offset.
    let format = match datetime.nanosecond() {
        0 => format_description!("[year]-[month]-[day]T[hour]:[minute]:[second][offset_hour sign:mandatory]:[offset_minute]"),
        nanos if nanos % 1_000_000 == 0 => format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3][offset_hour sign:mandatory]:[offset_minute]"),
        nanos if nanos % 1_000 == 0 => format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6][offset_hour sign:mandatory]:[offset_minute]"),
        _ => format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9][offset_hour sign:mandatory]:[offset_minute]"),
    };
    datetime.format(format).expect("datetime supports all format components")
}

pub struct Configurator {
    json: String,
    config: Configuration,
    pub context: Context,
    discovery: Discovery,
    statement_parser: Statement,
    progress_format: ProgressFormat,
}

/// Invokes the [`Discovery::find_resource`] method to retrieve a specific resource or raise a
/// [`DscError::ResourceNotFound`] if the resource cannot be found.
///
/// # Arguments
///
/// * `variable` - The variable to bind the found resource to.
/// * `discovery` - The discovery instance to use for finding the resource.
/// * `resource` - The resource for which to construct the discovery filter.
/// * `adapter` - An optional adapter requirement to include in the discovery filter.
///
/// # Examples
///
/// The following snippet shows how the `find_resource_or_error!` macro can be used within a method
/// of the `Configurator` struct to find a resource and return an error if it's not found:
///
/// ```ignore
/// find_resource_or_error!(dsc_resource, discovery, resource, adapter);
/// ```
///
/// Which expands to:
///
/// ```ignore
/// let Some(dsc_resource) = discovery.find_resource(
///     &DiscoveryFilter::new(
///         &resource.resource_type,
///         resource.require_version.clone(),
///         adapter
///     )
/// )? else {
///     return Err(DscError::ResourceNotFound(
///         resource.resource_type.to_string(),
///         resource.require_version.as_ref().map(|r| r.to_string()).unwrap_or("".to_string())
///     ));
/// };
/// ```
macro_rules! find_resource_or_error {
    ($variable:ident, $discovery: ident, $resource:ident, $adapter:ident) => {
        let Some($variable) = $discovery.find_resource(
            &DiscoveryFilter::new(
                &$resource.resource_type,
                $resource.require_version.clone(),
                $adapter
            )
        )? else {
            return Err(DscError::ResourceNotFound(
                $resource.resource_type.to_string(),
                $resource.require_version.as_ref().map(|r| r.to_string()).unwrap_or("".to_string())
            ));
        };
    };
}

/// A resource instance that `Configurator::invoke_delete` has checked and is going to remove.
struct PendingRemoval {
    /// The instance as declared in the configuration.
    resource: Resource,
    /// The evaluated name of the instance.
    name: String,
    /// The discovered resource that removes the instance.
    invoker: Box<dyn ResourceInvoke>,
    /// The evaluated properties, with `_exist` set to `false`.
    properties: Map<String, Value>,
    property_sensitivity: (bool, bool),
    /// Whether the instance existed before the removal.
    existed: bool,
}

/// Add the results of an export operation to a configuration.
///
/// A resource declares whether it filters its own export through the `supportsFiltering` field on
/// its manifest's `export` method. When filtering is native (the default, or `supportsFiltering:
/// true`), any input is passed through to the resource unchanged. When the manifest declares
/// `supportsFiltering: false`, the engine instead interprets the input as a filter, exports all
/// instances, and filters them itself. There is no separate export filter directive.
///
/// # Arguments
///
/// * `resource` - The resource to export.
/// * `conf` - The configuration to add the results to.
/// * `input` - The input to the export operation.
///
/// # Errors
///
/// This function will return an error if the underlying resource fails.
pub fn add_resource_export_results_to_configuration(
    resource: &dyn ResourceInvoke,
    conf: &mut Configuration,
    input: &str,
    context: &Context
) -> Result<ExportResult, DscError> {
    let mut resource_input = input;
    let mut input_filters: Option<Vec<Map<String, Value>>> = None;
    let mut context = context.clone();
    if !input.is_empty() && !resource_supports_export_filtering(resource) {
        input_filters = Some(parse_export_filter_input(input)?);
        resource_input = "";
        context.set_properties(None, false);
        info!("{}", t!("configure.mod.engineExportFiltering", resource = resource.type_name()));
    }

    let start_datetime = local_now();
    let mut export_result = resource.export(resource_input, &context)?;
    let end_datetime = local_now();

    if let Some(filters) = input_filters.as_deref() {
        export_filter::apply_export_filter(&mut export_result.actual_state, filters);
    }

    if resource.kind() == ResourceKind::Exporter {
        for instance in &export_result.actual_state {
            let mut resource = serde_json::from_value::<Resource>(instance.clone())?;
            let execution_information = ExecutionInformation::new_with_duration(&start_datetime, &end_datetime);
            resource.execution_information = Some(execution_information);
            conf.resources.push(resource);
        }
    } else {
        for (i, instance) in export_result.actual_state.iter().enumerate() {
            let mut r: Resource = config_doc::Resource::new();
            r.resource_type.clone_from(&resource.type_name());
            let mut props: Map<String, Value> = serde_json::from_value(instance.clone())?;
            r.name = if let Some(name) = props.remove("_name") {
                name.as_str()
                    .map(std::string::ToString::to_string)
                    .ok_or_else(|| DscError::Parser(t!("configure.mod.propertyNotString", name = "_name").to_string()))?
            } else {
                let resource_type_short = if let Some(pos) = resource.type_name().find('/') {
                    &resource.type_name()[pos + 1..]
                } else {
                    &resource.type_name()
                };
                format!("{resource_type_short}-{i}")
            };
            let mut metadata = Metadata {
                microsoft: None,
                other: Map::new(),
            };
            if let Some(security_context) = props.remove("_securityContext") {
                let security_context: SecurityContextKind = serde_json::from_value(security_context)?;
                metadata.microsoft = Some(
                        MicrosoftDscMetadata {
                            security_context: Some(security_context),
                            ..Default::default()
                        }
                );
            }
            r.properties = escape_property_values(&props)?;
            let mut properties = serde_json::to_value(&r.properties)?;
            let mut execution_information = ExecutionInformation::new_with_duration(&start_datetime, &end_datetime);
            get_metadata_from_result(None, &mut properties, &mut metadata, &mut execution_information)?;
            r.properties = Some(properties.as_object().cloned().unwrap_or_default());
            r.metadata = if metadata.microsoft.is_some() || !metadata.other.is_empty() {
                Some(metadata)
            } else {
                None
            };
            r.execution_information = Some(execution_information);

            conf.resources.push(r);
        }
    }

    Ok(export_result)
}

/// A resource supports native export filtering unless its manifest export method explicitly
/// declares `supportsFiltering: false`.
fn resource_supports_export_filtering(resource: &dyn ResourceInvoke) -> bool {
    if let Some(manifest_kind) = resource.manifest() && let Ok(manifest) = manifest_kind.as_resource_manifest() {
        !matches!(
            manifest.export.as_ref().and_then(|e| e.schema_or_filtering.as_ref()),
            Some(ExportSchemaOrFiltering::SupportsFiltering(false))
        )
    } else {
        true
    }
}

/// Parse export input into engine filters: a JSON object is a single filter while a JSON array
/// of objects is a set of logically OR'd filters.
fn parse_export_filter_input(input: &str) -> Result<Vec<Map<String, Value>>, DscError> {
    let value: Value = serde_json::from_str(input)
        .map_err(|e| DscError::Parser(t!("configure.mod.invalidExportFilterInput", error = e).to_string()))?;
    let mut filters = match value {
        Value::Object(map) => vec![map],
        Value::Array(items) => items.into_iter().map(|item| {
            if let Value::Object(map) = item {
                Ok(map)
            } else {
                Err(DscError::Parser(t!("configure.mod.exportFilterNotObject").to_string()))
            }
        }).collect::<Result<Vec<_>, _>>()?,
        _ => return Err(DscError::Parser(t!("configure.mod.exportFilterNotObject").to_string())),
    };
    // `_metadata` is injected by `add_metadata()` and is not a property to filter on
    for filter in &mut filters {
        filter.remove("_metadata");
    }
    Ok(filters)
}

// for values returned by resources, they may look like expressions, so we make sure to escape them in case
// they are re-used to apply configuration
fn escape_property_values(properties: &Map<String, Value>) -> Result<Option<Map<String, Value>>, DscError> {
    let mut result: Map<String, Value> = Map::new();
    for (name, value) in properties {
        match value {
            Value::Object(object) => {
                let value = escape_property_values(&object.clone())?;
                result.insert(name.clone(), serde_json::to_value(value)?);
            },
            Value::Array(array) => {
                let mut result_array: Vec<Value> = Vec::new();
                for element in array {
                    match element {
                        Value::Object(object) => {
                            let value = escape_property_values(&object.clone())?;
                            result_array.push(serde_json::to_value(value)?);
                        },
                        Value::Array(_) => {
                            return Err(DscError::Parser(t!("configure.mod.nestedArraysNotSupported").to_string()));
                        },
                        Value::String(_) => {
                            // use as_str() so that the enclosing quotes are not included for strings
                            let Some(statement) = element.as_str() else {
                                return Err(DscError::Parser(t!("configure.mod.arrayElementCouldNotTransformAsString").to_string()));
                            };
                            if statement.starts_with('[') && statement.ends_with(']') {
                                result_array.push(Value::String(format!("[{statement}")));
                            } else {
                                result_array.push(element.clone());
                            }
                        }
                        _ => {
                            result_array.push(element.clone());
                        }
                    }
                }
                result.insert(name.clone(), serde_json::to_value(result_array)?);
            },
            Value::String(_) => {
                // use as_str() so that the enclosing quotes are not included for strings
                let Some(statement) = value.as_str() else {
                    return Err(DscError::Parser(t!("configure.mod.valueCouldNotBeTransformedAsString", value = value).to_string()));
                };
                if statement.starts_with('[') && statement.ends_with(']') {
                    result.insert(name.clone(), Value::String(format!("[{statement}")));
                } else {
                    result.insert(name.clone(), value.clone());
                }
            },
            _ => {
                result.insert(name.clone(), value.clone());
            },
        }
    }
    Ok(Some(result))
}

/// `properties` is optional for an instance, but `set` and `test` parse their input as JSON, so
/// send an empty object when there is none. Actions keep taking no input.
fn default_to_empty_object(dsc_resource: &dyn ResourceInvoke, input: String) -> String {
    if input.is_empty() && dsc_resource.kind() != ResourceKind::Action {
        String::from("{}")
    } else {
        input
    }
}

fn add_metadata(dsc_resource: &dyn ResourceInvoke, mut properties: Option<Map<String, Value>>, resource_metadata: Option<Metadata>, context: &Context) -> Result<String, DscError> {
    if dsc_resource.kind() == ResourceKind::Adapter && get_adapter_input_kind(dsc_resource)? == AdapterInputKind::Full {
        // add metadata to the properties so the adapter knows this is a config
        let mut metadata: Map<String, Value> = Map::new();
        if let Some(resource_metadata) = resource_metadata
            && !resource_metadata.other.is_empty() {
                metadata.extend(resource_metadata.other);
            }

        let mut dsc_value = Map::new();
        dsc_value.insert("context".to_string(), Value::String("configuration".to_string()));
        metadata.insert("Microsoft.DSC".to_string(), Value::Object(dsc_value));
        if let Some(mut properties) = properties {
            properties.insert("metadata".to_string(), Value::Object(metadata));
            return Ok(serde_json::to_string(&properties)?);
        }
        properties = Some(metadata);
        return Ok(serde_json::to_string(&properties)?);
    }

    if dsc_resource.kind() == ResourceKind::Action && dsc_resource.schema_as_map().is_none() {
        // actions without an input schema take no input, so metadata stays engine-side
        return match properties {
            Some(properties) => Ok(serde_json::to_string(&properties)?),
            None => Ok(String::new()),
        };
    }

    if let Some(resource_metadata) = resource_metadata {
        let other_metadata = resource_metadata.other;
        let mut props = if let Some(props) = properties {
            props
        } else {
            Map::new()
        };
        props.insert("_metadata".to_string(), Value::Object(other_metadata));
        let modified_props = Value::from(props.clone());
        match validate_properties(dsc_resource, &modified_props, context) {
            Ok(()) => {},
            Err(DscError::Validation(_)) => {
                info!("{}", t!("configure.mod.schemaExcludesMetadata"));
                props.remove("_metadata");
            },
            Err(err) => return Err(err),
        }
        return Ok(serde_json::to_string(&props)?);
    }

    match properties {
        Some(properties) => {
            Ok(serde_json::to_string(&properties)?)
        },
        _ => {
            Ok(String::new())
        }
    }
}

fn get_require_adapter_from_directive(resource_directives: &Option<ResourceDirective>) -> Option<FullyQualifiedTypeName> {
    if let Some(directives) = resource_directives
        && let Some(require_adapter) = &directives.require_adapter {
            return Some(require_adapter.clone());
        }

    None
}

fn check_security_context(metadata: Option<&Metadata>, directive_security_context: Option<&SecurityContextKind>) -> Result<(), DscError> {
    if metadata.is_none() && directive_security_context.is_none() {
        return Ok(());
    }

    let mut security_context_required: Option<&SecurityContextKind> = None;
    if let Some(metadata) = &metadata
        && let Some(microsoft_dsc) = &metadata.microsoft
        && let Some(required_security_context) = &microsoft_dsc.security_context {
            warn!("{}", t!("configure.mod.securityContextInMetadataDeprecated"));
            security_context_required = Some(required_security_context);
        }

    if let Some(directive_security_context) = directive_security_context {
        if let Some(security_context_required) = security_context_required
            && security_context_required != directive_security_context {
                return Err(DscError::SecurityContext(t!(
                    "configure.mod.conflictingSecurityContext",
                    metadata = security_context_required,
                    directive = directive_security_context
                ).to_string()));
            }
        security_context_required = Some(directive_security_context);
    }

    match security_context_required {
        Some(SecurityContextKind::Elevated) => {
            if get_security_context() != SecurityContext::Admin {
                return Err(DscError::SecurityContext(t!("configure.mod.elevationRequired").to_string()));
            }
        },
        Some(SecurityContextKind::Restricted) => {
            if get_security_context() != SecurityContext::User {
                return Err(DscError::SecurityContext(t!("configure.mod.restrictedRequired").to_string()));
            }
        },
        None | Some(SecurityContextKind::Current) => {
            // no check needed
        },
    }

    Ok(())
}

fn get_metadata_from_result(mut context: Option<&mut Context>, properties: &mut Value, metadata: &mut Metadata, execution_information: &mut ExecutionInformation) -> Result<(), DscError> {
    if let Some(restart_required) = properties.get("_restartRequired") {
        if let Ok(restart_required) = serde_json::from_value::<Vec<RestartRequired>>(restart_required.clone()) {
            execution_information.restart_required = Some(restart_required.clone());
            if let Some(ref mut context) = context {
                context.restart_required.get_or_insert_with(Vec::new).extend(restart_required);
            }
        } else {
            warn!("{}", t!("configure.mod.propertyRestartRequiredInvalid"));
        }
    }
    if let Some(metadata_value) = properties.get("_metadata") {
        if let Some(metadata_map) = metadata_value.as_object() {
            for (key, value) in metadata_map {
                if key.starts_with("Microsoft.DSC") {
                    warn!("{}", t!("configure.mod.metadataMicrosoftDscIgnored", key = key));
                    continue;
                }
                if key == "_refreshEnv" && value.as_bool() == Some(true) {
                    if let Some(ref context) = context {
                        if let Some(operation) = &context.operation {
                            if *operation != Operation::Set {
                                info!("{}", t!("configure.mod.metadataRefreshEnvOnlyAffectsSet", operation = operation));
                                continue;
                            }
                            if context.execution_type != ExecutionKind::Actual {
                                info!("{}", t!("configure.mod.metadataRefreshEnvIgnoredInWhatIf"));
                                continue;
                            }
                        } else {
                            debug!("{}", t!("configure.mod.metadataRefreshEnvNoOperationContext"));
                            continue;
                        }
                    } else {
                        debug!("{}", t!("configure.mod.metadataRefreshEnvNoContext"));
                        continue;
                    }
                    #[cfg(not(windows))]
                    {
                        info!("{}", t!("configure.mod.metadataRefreshEnvIgnored"));
                        continue;
                    }
                    #[cfg(windows)]
                    {
                        info!("{}", t!("configure.mod.metadataRefreshEnvFound"));
                        // rebuild the environment variables from Windows registry
                        // read the environment variables from HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment
                        // overlay with HKCU\Environment for user level variables except for PATH which is prefixed instead of overlayed
                        let mut env_vars = read_windows_registry("HKLM", r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")?;
                        let user_env_vars = read_windows_registry("HKCU", r"Environment")?;
                        for (key, value) in user_env_vars {
                            if key == "PATH" {
                                if let Some(system_path) = env_vars.get(&key) {
                                    trace!("{}", t!("configure.mod.prefixUserPath", value = value, system_path = system_path));
                                    env_vars.insert(key, format!("{};{}", value, system_path));
                                } else {
                                    trace!("{}", t!("configure.mod.systemPathNotFound", value = value));
                                    env_vars.insert(key, value.to_string());
                                }
                            } else {
                                env_vars.insert(key, value.to_string());
                            }
                        }
                        // set the current process env vars to the new values
                        for (key, value) in env_vars {
                            unsafe {
                                std::env::set_var(&key, &value);
                            }
                        }
                        // Persistent children retain their original environment, so retire them before reuse.
                        if let Some(context) = context.as_ref() {
                            context.complete_resource_operation(Ok(()))?;
                        }
                    }
                }
                metadata.other.insert(key.clone(), value.clone());
            }
        } else {
            return Err(DscError::Parser(t!("configure.mod.metadataNotObject", value = metadata_value).to_string()));
        }
        if let Some(value_map) = properties.as_object_mut() {
            value_map.remove("_metadata");
        }
    }
    Ok(())
}

fn take_config_resource_outcome(context: &mut Context, execution_information: &mut ExecutionInformation) -> Option<bool> {
    let outcome = context.config_resource_outcome.lock().unwrap().take()?;
    if let Some(restarts) = outcome.restart_required {
        context.restart_required.get_or_insert_with(Vec::new).extend(restarts.clone());
        execution_information.restart_required = Some(restarts);
    }
    Some(outcome.changed)
}

/// Get the results of the resources that an importer resource included.
///
/// An importer returns the results of the included resources as its state. That state is an array, so
/// it has no changed properties or metadata of its own. Whether the set changed anything, and which
/// restarts it requires, come from the included results.
///
/// # Arguments
///
/// * `resource` - The resource that ran the set.
/// * `set_result` - The result of the set.
///
/// # Returns
///
/// `None` if the resource isn't an importer, or if its state isn't a list of set results.
fn get_included_set_results(resource: &dyn ResourceInvoke, set_result: &SetResult) -> Option<Vec<config_result::ResourceSetResult>> {
    if resource.as_dsc_resource()?.kind != Kind::Importer {
        return None;
    }
    let SetResult::Resource(response) = set_result else {
        return None;
    };
    serde_json::from_value(response.after_state.clone()).ok()
}

fn inherit_group_restarts<'a>(
    context: &mut Context,
    execution_information: &mut ExecutionInformation,
    children: impl Iterator<Item = Option<&'a ExecutionInformation>>,
) {
    for restart in children.flatten().filter_map(|info| info.restart_required.as_ref()).flatten() {
        let restarts = context.restart_required.get_or_insert_with(Vec::new);
        if !restarts.contains(restart) {
            restarts.push(restart.clone());
        }
        let restarts = execution_information.restart_required.get_or_insert_with(Vec::new);
        if !restarts.contains(restart) {
            restarts.push(restart.clone());
        }
    }
}

#[cfg(windows)]
fn read_windows_registry(hive: &str, path: &str) -> Result<HashMap<String, String>, DscError> {
    use registry::Hive;
    let hive = match hive {
        "HKLM" => Hive::LocalMachine,
        "HKCU" => Hive::CurrentUser,
        _ => return Err(DscError::Parser(t!("configure.mod.invalidRegistryHive", hive = hive).to_string())),
    };
    let reg_key = hive.open(path, registry::Security::Read)?;
    let mut result: HashMap<String, String> = HashMap::new();
    for value in reg_key.values() {
        let value = value?;
        // env vars on Windows aren't case-sensitive, so we use uppercase to keep them consistent
        let name = value.name().to_string()?.to_uppercase();
        let data = match value.data() {
            // for env var we only need to handle string and expand string types, other types will be ignored
            registry::Data::String(s) => s.to_string()?,
            registry::Data::ExpandString(s) => s.to_string()?,
            _ => continue,
        };
        result.insert(name, data);
    }
    Ok(result)
}

impl Configurator {
    /// Create a new `Configurator` instance.
    ///
    /// # Arguments
    ///
    /// * `config` - The configuration to use in JSON.
    ///
    /// # Errors
    ///
    /// This function will return an error if the configuration is invalid or the underlying discovery fails.
    pub fn new(json: &str, progress_format: ProgressFormat) -> Result<Configurator, DscError> {
        Self::new_with_context(json, progress_format, Context::new())
    }

    /// Create a new `Configurator` instance for a specific version of DSC.
    ///
    /// The version is used to validate the `version` directive of the configuration and is
    /// reported in the result metadata. Use this constructor when the host, like the `dsc` CLI,
    /// knows its own version. [`Configurator::new`] uses the version of the `dsc-lib` crate instead.
    ///
    /// # Arguments
    ///
    /// * `json` - The configuration to use in JSON.
    /// * `progress_format` - The format to report progress in.
    /// * `dsc_version` - The semantic version of DSC that is processing the configuration.
    ///
    /// # Errors
    ///
    /// This function will return an error if the configuration is invalid or the underlying discovery fails.
    pub fn new_with_dsc_version(json: &str, progress_format: ProgressFormat, dsc_version: SemanticVersion) -> Result<Configurator, DscError> {
        let mut context = Context::new();
        context.dsc_version = dsc_version;
        Self::new_with_context(json, progress_format, context)
    }

    /// Create a new `Configurator` instance with a prepared context.
    ///
    /// Validates the configuration and discovers resources immediately using the supplied
    /// context, then registers discovered extensions on it. Prepare caller-specific values
    /// before construction; changing them afterward cannot undo discovery side effects.
    ///
    /// # Arguments
    ///
    /// * `json` - The configuration to use in JSON.
    /// * `progress_format` - The format to report progress in.
    /// * `context` - The context to process the configuration with. Set `dsc_version` to the
    ///   host's DSC version for version requirements, and `execution_type` to `WhatIf` for a
    ///   preview, before calling this constructor: validation and resource discovery run here.
    ///   Other values may retain `Context::new()` defaults unless the caller needs inherited
    ///   configuration roots, reuse restrictions, or resource execution context.
    ///
    /// # Errors
    ///
    /// This function will return an error if the configuration is invalid or the underlying discovery fails.
    pub fn new_with_context(json: &str, progress_format: ProgressFormat, mut context: Context) -> Result<Configurator, DscError> {
        let value: Value = serde_json::from_str(json)?;
        let json = if matches!(value.get("$schema"), Some(Value::String(schema)) if ConfigResource::is_recognized_schema_uri(schema)) {
            // Running the file as a configuration doesn't require a symmetric resource contract.
            let mut document = serde_json::from_value::<ConfigResource>(value)?.configuration;
            document.schema = Configuration::default_schema_id_uri();
            serde_json::to_string(&document)?
        } else {
            json.to_owned()
        };
        let document: Configuration = serde_json::from_str(&json)?;
        context.reuse_resources &= document.directives.as_ref().and_then(|directives| directives.reuse_resources).unwrap_or(true);
        let mut discovery = Discovery::new();
        discovery.execution_type = context.execution_type.clone();
        let mut config = Configurator {
            json,
            config: Configuration::new(),
            context,
            discovery: discovery.clone(),
            statement_parser: Statement::new()?,
            progress_format,
        };
        config.validate_config()?;
        for extension in discovery.extensions.values() {
            config.context.extensions.push(extension.clone());
        }
        Ok(config)
    }

    /// Get the configuration.
    ///
    /// # Returns
    ///
    /// * `&Configuration` - The configuration.
    #[must_use]
    pub fn get_config(&self) -> &Configuration {
        &self.config
    }

    /// Get the discovery.
    ///
    /// # Returns
    ///
    /// * `&Discovery` - The discovery.
    pub fn discovery(&mut self) -> &mut Discovery {
        &mut self.discovery
    }

    fn get_properties(&mut self, resource: &Resource, dsc_resource: &dyn ResourceInvoke, operation: Operation) -> Result<Option<Map<String, Value>>, DscError> {
        self.context.sensitive_invocation_arguments = Default::default();
        // Restore copy loop context from resource metadata under Microsoft.DSC/copyLoops if present
        if let Some(metadata) = &resource.metadata
            && let Some(microsoft) = &metadata.microsoft
            && let Some(copy_loops) = &microsoft.copy_loops {
                self.context.restore_copy_loops(copy_loops);
        }

        let config_resource = dsc_resource.as_dsc_resource().map(|resource| resource.as_config_resource())
            .transpose()?.flatten();
        let schema = if let Some(config_resource) = &config_resource {
            Some(config_resource.resource_schema()?)
        } else {
            input_diagnostic_schema(dsc_resource)
        };
        let export_adds_sensitivity = |properties| matches!(operation, Operation::Export)
            && config_resource.is_none() && export_input_adds_sensitivity(dsc_resource, properties);
        let export_hidden = resource.properties.as_ref().is_some_and(export_adds_sensitivity);
        let may_derive_sensitive = resource.properties.as_ref().is_some_and(|properties| {
            properties.values().any(|value| {
                value_contains_expression(value)
                    && (export_hidden || schema.is_none()
                        || self.statement_parser.value_may_use_sensitive_inputs(value, &self.context))
            })
        });
        let result = if dsc_resource.is_group() {
            // if Group resource, we leave it to the resource to handle expressions
            resource.properties.clone()
        } else if let Some(config_resource) = &config_resource {
            config_resource.evaluate_properties(&mut self.statement_parser, &self.context, resource.properties.as_ref())?
        } else {
            invoke_resource_property_expressions(
                &mut self.statement_parser, &self.context, resource.properties.as_ref(),
                if export_hidden { None } else { schema.as_ref() }, Some(&resource.resource_type),
            )?
        };

        let sensitive = result.as_ref().is_some_and(|properties| {
            let value = Value::Object(properties.clone());
            export_hidden || export_adds_sensitivity(properties)
                || schema.as_ref().is_none_or(|schema| redact_expression_inputs(&value, schema) != value)
        });
        self.context.set_evaluated_properties(result.clone(), sensitive, may_derive_sensitive);
        self.context.properties_awaiting_schema = schema.is_none() && !export_hidden && !may_derive_sensitive
            && result.as_ref().is_some_and(|properties| !export_adds_sensitivity(properties)
                && !self.statement_parser.value_may_produce_sensitive_value(&Value::Object(properties.clone())));

        // Clear copy loop context after processing resource
        self.context.copy.clear();
        self.context.copy_current_loop_name.clear();

        Ok(result)
    }

    /// Invoke the get operation on a resource.
    ///
    /// # Returns
    ///
    /// * `ConfigurationGetResult` - The result of the get operation.
    ///
    /// # Errors
    ///
    /// This function will return an error if the underlying resource fails.
    pub fn invoke_get(&mut self) -> Result<ConfigurationGetResult, DscError> {
        let result = self.invoke_get_inner();
        self.context.resource_progress = None;
        self.context.complete_resource_operation(result)
    }

    fn invoke_get_inner(&mut self) -> Result<ConfigurationGetResult, DscError> {
        let mut result = ConfigurationGetResult::new();
        self.context.operation = Some(Operation::Get);
        let resources = get_resource_invocation_order(&self.config, &mut self.statement_parser, &mut self.context)?;
        let mut progress = ProgressBar::new(resources.len() as u64, self.progress_format)?;
        let discovery = &mut self.discovery.clone();
        for resource in resources {
            let evaluated_name = self.evaluate_resource_name(&resource.name)?;

            let display_name = self.context.diagnostic_name(&evaluated_name);
            progress.set_resource(display_name, &resource.resource_type);
            progress.write_activity(format!("Get '{display_name}'").as_str());
            self.context.resource_progress = Some(progress.clone());
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            if self.skip_resource(&resource)? {
                progress.write_increment(1);
                continue;
            }
            let directive_security_context = resource.directives.as_ref().and_then(|d| d.security_context.as_ref());
            check_security_context(resource.metadata.as_ref(), directive_security_context)?;
            let adapter = get_require_adapter_from_directive(&resource.directives);
            find_resource_or_error!(dsc_resource, discovery, resource, adapter);
            let properties = self.get_properties(&resource, &*dsc_resource, Operation::Get)?;
            let start_datetime = local_now();
            let filter = add_metadata(&*dsc_resource, properties, resource.metadata.clone(), &self.context)?;
            let mut get_result = match dsc_resource.get(&filter, &self.context) {
                Ok(result) => result,
                Err(e) => {
                    progress.set_failure(get_failure_from_error(&e));
                    progress.write_increment(1);
                    return Err(e);
                },
            };
            let end_datetime = local_now();
            let mut execution_information = ExecutionInformation::new_with_duration(&start_datetime, &end_datetime);
            let mut metadata = Metadata {
                microsoft: Some(
                    MicrosoftDscMetadata::new_with_duration(&start_datetime, &end_datetime)
                ),
                other: Map::new(),
            };

            match get_result {
                GetResult::Resource(ref mut resource_result) => {
                    store_reference(&mut self.context, &*dsc_resource, resource_id(&resource.resource_type, &evaluated_name), serde_json::to_value(&resource_result.actual_state)?);
                    get_metadata_from_result(Some(&mut self.context), &mut resource_result.actual_state, &mut metadata, &mut execution_information)?;
                },
                GetResult::Group(ref group) => {
                    inherit_group_restarts(&mut self.context, &mut execution_information,
                        group.iter().map(|child| child.execution_information.as_ref()));
                    let mut results = Vec::<Value>::new();
                    for result in group {
                        results.push(serde_json::to_value(&result.result)?);
                    }
                    self.context.insert_reference(resource_id(&resource.resource_type, &evaluated_name), Value::Array(results), true);
                },
            }

            take_config_resource_outcome(&mut self.context, &mut execution_information);
            let resource_result = config_result::ResourceGetResult {
                execution_information: Some(execution_information),
                metadata: Some(metadata),
                name: evaluated_name,
                resource_type: resource.resource_type.clone(),
                result: get_result.clone(),
            };
            result.results.push(resource_result);
            if progress.format() == ProgressFormat::Json {
                progress.set_result(&serde_json::to_value(get_result)?);
            }
            progress.write_increment(1);
        }

        result.metadata = Some(
            self.get_result_metadata(Operation::Get)
        );
        let mut execution_information = ExecutionInformation::new();
        self.get_execution_information(Operation::Get, &mut execution_information);
        result.execution_information = Some(execution_information);
        self.process_output()?;
        if !self.context.outputs.is_empty() {
            result.outputs = Some(self.context.outputs.clone());
        }
        Ok(result)
    }

    /// Invoke the set operation on a resource.
    ///
    /// # Arguments
    ///
    /// * `skip_test` - Whether to skip the test operation.
    ///
    /// # Returns
    ///
    /// * `ConfigurationSetResult` - The result of the set operation.
    ///
    /// # Errors
    ///
    /// This function will return an error if the underlying resource fails.
    #[allow(clippy::too_many_lines)]
    pub fn invoke_set(&mut self, skip_test: bool) -> Result<ConfigurationSetResult, DscError> {
        let result = self.invoke_set_inner(skip_test);
        self.context.resource_progress = None;
        self.context.complete_resource_operation(result)
    }

    #[allow(clippy::too_many_lines)]
    fn invoke_set_inner(&mut self, skip_test: bool) -> Result<ConfigurationSetResult, DscError> {
        let mut result = ConfigurationSetResult::new();
        self.context.operation = Some(Operation::Set);
        let resources = get_resource_invocation_order(&self.config, &mut self.statement_parser, &mut self.context)?;
        let mut progress = ProgressBar::new(resources.len() as u64, self.progress_format)?;
        let discovery = &mut self.discovery.clone();
        for resource in resources {
            let evaluated_name = self.evaluate_resource_name(&resource.name)?;

            let display_name = self.context.diagnostic_name(&evaluated_name);
            progress.set_resource(display_name, &resource.resource_type);
            progress.write_activity(format!("Set '{display_name}'").as_str());
            self.context.resource_progress = Some(progress.clone());
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            if self.skip_resource(&resource)? {
                progress.write_increment(1);
                continue;
            }
            let directive_security_context = resource.directives.as_ref().and_then(|d| d.security_context.as_ref());
            check_security_context(resource.metadata.as_ref(), directive_security_context)?;
            let adapter = get_require_adapter_from_directive(&resource.directives);
            find_resource_or_error!(dsc_resource, discovery, resource, adapter);
            let properties = self.get_properties(&resource, &*dsc_resource, Operation::Set)?;
            debug!("{}", t!("configure.mod.resourceType", resource_type = &resource.resource_type));
            let start_datetime = local_now();
            // see if the properties contains `_exist` and is false
            let exist = match &properties {
                Some(property_map) => {
                    if let Some(exist) = property_map.get("_exist") {
                        !matches!(exist, Value::Bool(false))
                    } else {
                        true
                    }
                },
                _ => {
                    true
                }
            };

            let desired = add_metadata(&*dsc_resource, properties, resource.metadata.clone(), &self.context)?;
            let desired = default_to_empty_object(&*dsc_resource, desired);
            trace!("{}", t!("configure.mod.desired", state =
                diagnostic_state(&*dsc_resource, &desired, &self.context) : {:?}));

            let end_datetime;
            let mut set_result;
            let mut delete_what_if_metadata: Option<DeleteResult> = None;
            // Whether a what-if of this instance is simulated from its test. The transport or the
            // adapter that runs the set reports it, because the capabilities don't say which one ran.
            let simulated;
            if exist || dsc_resource.has_resource_capability(&ResourceCapability::SetHandlesExist) || dsc_resource.kind() == ResourceKind::Action {
                debug!("{}", t!("configure.mod.handlesExist"));
                self.context.synthetic_what_if.store(false, Ordering::Relaxed);
                set_result = match dsc_resource.set(&desired, skip_test, &self.context) {
                    Ok(result) => result,
                    Err(e) => {
                        progress.set_failure(get_failure_from_error(&e));
                        progress.write_increment(1);
                        return Err(e);
                    },
                };
                simulated = self.context.synthetic_what_if.swap(false, Ordering::Relaxed);
                end_datetime = local_now();
            } else if dsc_resource.has_resource_capability(&ResourceCapability::Delete) {
                debug!("{}", t!("configure.mod.implementsDelete"));

                let before_result = match dsc_resource.get(&desired, &self.context) {
                    Ok(result) => result,
                    Err(e) => {
                        progress.set_failure(get_failure_from_error(&e));
                        progress.write_increment(1);
                        return Err(e);
                    },
                };

                let delete_result = match dsc_resource.delete(&desired, &self.context) {
                    Ok(result) => result,
                    Err(e) => {
                        progress.set_failure(get_failure_from_error(&e));
                        progress.write_increment(1);
                        return Err(e);
                    },
                };

                simulated = matches!(delete_result, DeleteResultKind::SyntheticWhatIf(_));
                match delete_result {
                    DeleteResultKind::SyntheticWhatIf(test_result) => {
                        end_datetime = local_now();
                        set_result = test_result.into();
                    },
                    _ => {
                        if let DeleteResultKind::ResourceWhatIf(delete_res) = delete_result {
                            delete_what_if_metadata = Some(delete_res);
                        }

                        let after_result = match dsc_resource.get(&desired, &self.context) {
                            Ok(result) => result,
                            Err(e) => {
                                progress.set_failure(get_failure_from_error(&e));
                                progress.write_increment(1);
                                return Err(e);
                            },
                        };
                        end_datetime = local_now();

                        set_result = match before_result {
                            GetResult::Resource(before_response) => {
                                let GetResult::Resource(after_result) = after_result else {
                                    return Err(DscError::NotSupported(t!("configure.mod.groupNotSupportedForDelete").to_string()))
                                };
                                let diff = get_diff_with_diagnostics(&before_response.actual_state, &after_result.actual_state, None, &self.context);
                                let mut before: Map<String, Value> = serde_json::from_value(before_response.actual_state)?;
                                if before.contains_key("result") && !before.contains_key("resources") {
                                    before.insert("resources".to_string(), before["result"].clone());
                                    before.remove("result");
                                }
                                let before_value = serde_json::to_value(&before)?;
                                SetResult::Resource(ResourceSetResponse {
                                    before_state: before_value.clone(),
                                    after_state: after_result.actual_state,
                                    changed_properties: Some(diff),
                                })
                            },
                            GetResult::Group(_) => {
                                return Err(DscError::NotSupported(t!("configure.mod.groupNotSupportedForDelete").to_string()))
                            },
                        };
                    },
                }
            } else {
                return Err(DscError::NotImplemented(t!("configure.mod.deleteNotSupported", resource = resource.resource_type).to_string()));
            }

            if simulated && self.context.execution_type == ExecutionKind::WhatIf {
                self.context.simulated_sets.insert(resource_id(&resource.resource_type, &evaluated_name));
            }

            // Process metadata - only add whatIf if we have ResourceWhatIf variant
            let mut execution_information = ExecutionInformation::new_with_duration(&start_datetime, &end_datetime);
            let mut other_metadata = Map::new();
            if self.context.execution_type == ExecutionKind::WhatIf
                && let Some(delete_res) = delete_what_if_metadata
                && let Some(metadata) = delete_res.metadata
                && let Some(what_if) = metadata.what_if {
                    execution_information.what_if = Some(what_if.clone());
                    other_metadata.insert("whatIf".to_string(), what_if);
                }

            let mut metadata = Metadata {
                microsoft: Some(
                    MicrosoftDscMetadata::new_with_duration(&start_datetime, &end_datetime)
                ),
                other: other_metadata,
            };
            match &mut set_result {
                SetResult::Resource(resource_result) => {
                    store_reference(&mut self.context, &*dsc_resource, resource_id(&resource.resource_type, &evaluated_name), serde_json::to_value(&resource_result.after_state)?);
                    get_metadata_from_result(Some(&mut self.context), &mut resource_result.after_state, &mut metadata, &mut execution_information)?;
                },
                SetResult::Group(group) => {
                    inherit_group_restarts(&mut self.context, &mut execution_information,
                        group.iter().map(|child| child.execution_information.as_ref()));
                    let mut results = Vec::<Value>::new();
                    for result in group.iter() {
                        results.push(serde_json::to_value(&result.result)?);
                    }
                    self.context.insert_reference(resource_id(&resource.resource_type, &evaluated_name), Value::Array(results), true);
                },
            }

            let included = get_included_set_results(&*dsc_resource, &set_result);
            if let Some(included) = &included {
                inherit_group_restarts(&mut self.context, &mut execution_information,
                    included.iter().map(|child| child.execution_information.as_ref()));
            }
            let nested_state_changed = take_config_resource_outcome(&mut self.context, &mut execution_information)
                .or_else(|| included.map(|included| SetResult::Group(included).is_changed()));
            execution_information.state_changed = nested_state_changed;
            let resource_result = config_result::ResourceSetResult {
                execution_information: Some(execution_information),
                metadata: Some(metadata),
                name: evaluated_name.clone(),
                resource_type: resource.resource_type.clone(),
                result: set_result.clone(),
            };
            result.results.push(resource_result);
            self.context.state_changed.insert(resource_id(&resource.resource_type, &evaluated_name), nested_state_changed.unwrap_or_else(|| set_result.is_changed()));
            if progress.format() == ProgressFormat::Json {
                progress.set_result(&serde_json::to_value(set_result)?);
            }
            progress.write_increment(1);
        }

        result.metadata = Some(
            self.get_result_metadata(Operation::Set)
        );
        let mut execution_information = ExecutionInformation::new();
        self.get_execution_information(Operation::Set, &mut execution_information);
        result.execution_information = Some(execution_information);
        self.process_output()?;
        if !self.context.outputs.is_empty() {
            result.outputs = Some(self.context.outputs.clone());
        }
        Ok(result)
    }

    /// Invoke the test operation on a resource.
    ///
    /// # Returns
    ///
    /// * `ConfigurationTestResult` - The result of the test operation.
    ///
    /// # Errors
    ///
    /// This function will return an error if the underlying resource fails.
    pub fn invoke_test(&mut self) -> Result<ConfigurationTestResult, DscError> {
        let result = self.invoke_test_inner();
        self.context.resource_progress = None;
        self.context.complete_resource_operation(result)
    }

    fn invoke_test_inner(&mut self) -> Result<ConfigurationTestResult, DscError> {
        let mut result = ConfigurationTestResult::new();
        self.context.operation = Some(Operation::Test);
        let resources = get_resource_invocation_order(&self.config, &mut self.statement_parser, &mut self.context)?;
        let mut progress = ProgressBar::new(resources.len() as u64, self.progress_format)?;
        let discovery = &mut self.discovery.clone();
        for resource in resources {
            let evaluated_name = self.evaluate_resource_name(&resource.name)?;

            let display_name = self.context.diagnostic_name(&evaluated_name);
            progress.set_resource(display_name, &resource.resource_type);
            progress.write_activity(format!("Test '{display_name}'").as_str());
            self.context.resource_progress = Some(progress.clone());
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            if self.skip_resource(&resource)? {
                progress.write_increment(1);
                continue;
            }
            let directive_security_context = resource.directives.as_ref().and_then(|d| d.security_context.as_ref());
            check_security_context(resource.metadata.as_ref(), directive_security_context)?;
            let adapter = get_require_adapter_from_directive(&resource.directives);
            find_resource_or_error!(dsc_resource, discovery, resource, adapter);
            let properties = self.get_properties(&resource, &*dsc_resource, Operation::Test)?;
            debug!("{}", t!("configure.mod.resourceType", resource_type = &resource.resource_type));

            let start_datetime = local_now();
            let expected = add_metadata(&*dsc_resource, properties, resource.metadata.clone(), &self.context)?;
            let expected = default_to_empty_object(&*dsc_resource, expected);
            trace!("{}", t!("configure.mod.expectedState", state =
                diagnostic_state(&*dsc_resource, &expected, &self.context) : {:?}));
            let mut test_result = match dsc_resource.test(&expected, &self.context) {
                Ok(result) => result,
                Err(e) => {
                    progress.set_failure(get_failure_from_error(&e));
                    progress.write_increment(1);
                    return Err(e);
                },
            };
            let end_datetime = local_now();
            let mut execution_information = ExecutionInformation::new_with_duration(&start_datetime, &end_datetime);
            let mut metadata = Metadata {
                microsoft: Some(
                    MicrosoftDscMetadata::new_with_duration(&start_datetime, &end_datetime)
                ),
                other: Map::new(),
            };
            match &mut test_result {
                TestResult::Resource(resource_test_result) => {
                    store_reference(&mut self.context, &*dsc_resource, resource_id(&resource.resource_type, &evaluated_name), serde_json::to_value(&resource_test_result.actual_state)?);
                    get_metadata_from_result(Some(&mut self.context), &mut resource_test_result.actual_state, &mut metadata, &mut execution_information)?;
                },
                TestResult::Group(group) => {
                    inherit_group_restarts(&mut self.context, &mut execution_information,
                        group.iter().map(|child| child.execution_information.as_ref()));
                    let mut results = Vec::<Value>::new();
                    for result in group.iter() {
                        results.push(serde_json::to_value(&result.result)?);
                    }
                    self.context.insert_reference(resource_id(&resource.resource_type, &evaluated_name), Value::Array(results), true);
                },
            }

            take_config_resource_outcome(&mut self.context, &mut execution_information);
            let resource_result = config_result::ResourceTestResult {
                execution_information: Some(execution_information),
                metadata: Some(metadata),
                name: evaluated_name,
                resource_type: resource.resource_type.clone(),
                result: test_result.clone(),
            };
            result.results.push(resource_result);
            if progress.format() == ProgressFormat::Json {
                progress.set_result(&serde_json::to_value(test_result)?);
            }
            progress.write_increment(1);
        }

        result.metadata = Some(
            self.get_result_metadata(Operation::Test)
        );
        let mut execution_information = ExecutionInformation::new();
        self.get_execution_information(Operation::Test, &mut execution_information);
        result.execution_information = Some(execution_information);
        self.process_output()?;
        if !self.context.outputs.is_empty() {
            result.outputs = Some(self.context.outputs.clone());
        }
        Ok(result)
    }

    /// Invoke the export operation on a configuration.
    ///
    /// # Returns
    ///
    /// * `ConfigurationExportResult` - The result of the export operation.
    ///
    /// # Errors
    ///
    /// This function will return an error if the underlying resource fails.
    pub fn invoke_export(&mut self) -> Result<ConfigurationExportResult, DscError> {
        let result = self.invoke_export_inner();
        self.context.resource_progress = None;
        self.context.complete_resource_operation(result)
    }

    fn invoke_export_inner(&mut self) -> Result<ConfigurationExportResult, DscError> {
        let mut result = ConfigurationExportResult::new();
        self.context.operation = Some(Operation::Export);
        let mut conf = config_doc::Configuration::new();
        conf.metadata.clone_from(&self.config.metadata);

        let mut progress = ProgressBar::new(self.config.resources.len() as u64, self.progress_format)?;
        let resources = self.config.resources.clone();
        let discovery = &mut self.discovery.clone();
        for resource in &resources {
            let evaluated_name = self.evaluate_resource_name(&resource.name)?;

            let display_name = self.context.diagnostic_name(&evaluated_name);
            progress.set_resource(display_name, &resource.resource_type);
            progress.write_activity(format!("Export '{display_name}'").as_str());
            self.context.resource_progress = Some(progress.clone());
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            if self.skip_resource(resource)? {
                progress.write_increment(1);
                continue;
            }
            let directive_security_context = resource.directives.as_ref().and_then(|d| d.security_context.as_ref());
            check_security_context(resource.metadata.as_ref(), directive_security_context)?;
            let adapter = get_require_adapter_from_directive(&resource.directives);
            find_resource_or_error!(dsc_resource, discovery, resource, adapter);
            let properties = self.get_properties(resource, &*dsc_resource, Operation::Export)?;
            debug!("{}", t!("configure.mod.resourceType", resource_type = &resource.resource_type));
            let input = add_metadata(&*dsc_resource, properties, resource.metadata.clone(), &self.context)?;
            let export_result = match add_resource_export_results_to_configuration(
                &*dsc_resource,
                &mut conf,
                &input,
                &self.context
            ) {
                Ok(result) => result,
                Err(e) => {
                    progress.set_failure(get_failure_from_error(&e));
                    progress.write_increment(1);
                    return Err(e);
                },
            };
            store_reference(&mut self.context, &*dsc_resource, resource_id(&resource.resource_type, &evaluated_name), serde_json::to_value(&export_result.actual_state)?);
            if progress.format() == ProgressFormat::Json {
                progress.set_result(&serde_json::to_value(export_result)?);
            }
            progress.write_increment(1);
        }

        let export_metadata = self.get_result_metadata(Operation::Export);
        match conf.metadata {
            Some(mut metadata) => {
                metadata.microsoft = export_metadata.microsoft;
                conf.metadata = Some(metadata);
            },
            _ => {
                conf.metadata = Some(export_metadata);
            },
        }

        let mut execution_information = ExecutionInformation::new();
        self.get_execution_information(Operation::Export, &mut execution_information);
        conf.execution_information = Some(execution_information);
        result.result = Some(conf);
        self.process_output()?;
        if !self.context.outputs.is_empty() {
            result.outputs = Some(self.context.outputs.clone());
        }
        Ok(result)
    }

    /// Remove every resource instance in the configuration, in reverse invocation order.
    ///
    /// A configuration resource that declares the `delete` operation uses this to tear down its
    /// children. The first pass walks the resources in invocation order. It checks that each
    /// resource can be removed, evaluates its properties, and retrieves its state so that later
    /// resources can reference it. Nothing is removed until every resource has passed that check.
    /// The second pass removes the resources in reverse order, so dependents go before the
    /// resources they depend on.
    ///
    /// # Returns
    ///
    /// The what-if messages for the removed resources, which are empty for an actual execution, and
    /// whether any resource was, or in what-if would be, removed.
    ///
    /// # Errors
    ///
    /// This function will return an error if a resource can't be removed or the underlying
    /// resource fails.
    pub(crate) fn invoke_delete(&mut self) -> Result<(Vec<Value>, bool), DscError> {
        let result = self.invoke_delete_inner();
        self.context.resource_progress = None;
        self.context.complete_resource_operation(result)
    }

    fn invoke_delete_inner(&mut self) -> Result<(Vec<Value>, bool), DscError> {
        self.context.operation = Some(Operation::Delete);
        let resources = get_resource_invocation_order(&self.config, &mut self.statement_parser, &mut self.context)?;
        let discovery = &mut self.discovery.clone();
        let mut removals: Vec<PendingRemoval> = Vec::new();
        for resource in resources {
            let evaluated_name = self.evaluate_resource_name(&resource.name)?;
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            if self.skip_resource(&resource)? {
                continue;
            }
            let directive_security_context = resource.directives.as_ref().and_then(|d| d.security_context.as_ref());
            check_security_context(resource.metadata.as_ref(), directive_security_context)?;
            let adapter = get_require_adapter_from_directive(&resource.directives);
            find_resource_or_error!(dsc_resource, discovery, resource, adapter);
            if !dsc_resource.has_resource_capability(&ResourceCapability::SetHandlesExist)
                && !dsc_resource.has_resource_capability(&ResourceCapability::Delete) {
                return Err(DscError::NotImplemented(t!("configure.mod.deleteNotSupported", resource = resource.resource_type).to_string()));
            }
            let mut properties = self.get_properties(&resource, &*dsc_resource, Operation::Delete)?.unwrap_or_default();
            properties.insert("_exist".to_string(), Value::Bool(false));
            let filter = add_metadata(&*dsc_resource, Some(properties.clone()), resource.metadata.clone(), &self.context)?;
            let GetResult::Resource(current) = dsc_resource.get(&filter, &self.context)? else {
                return Err(DscError::NotSupported(t!("configure.mod.groupNotSupportedForDelete").to_string()));
            };
            take_config_resource_outcome(&mut self.context, &mut ExecutionInformation::new());
            let existed = current.actual_state.get("_exist") != Some(&Value::Bool(false));
            store_reference(&mut self.context, &*dsc_resource, resource_id(&resource.resource_type, &evaluated_name), current.actual_state);
            removals.push(PendingRemoval { resource, name: evaluated_name, invoker: dsc_resource, properties, property_sensitivity: self.context.property_sensitivity(), existed });
        }

        let what_if = self.context.execution_type == ExecutionKind::WhatIf;
        let mut messages = Vec::new();
        let mut changed = false;
        for PendingRemoval { resource, name: evaluated_name, invoker: dsc_resource, properties, property_sensitivity, existed } in removals.into_iter().rev() {
            debug!("{}", t!("configure.mod.resourceType", resource_type = &resource.resource_type));
            self.context.reuse_resource = resource.directives.as_ref().and_then(|directives| directives.reuse_resource).unwrap_or(true);
            self.context.set_evaluated_properties(Some(properties.clone()), property_sensitivity.0, property_sensitivity.1);
            let desired = add_metadata(&*dsc_resource, Some(properties), resource.metadata.clone(), &self.context)?;
            let (reported, would_remove) = if dsc_resource.has_resource_capability(&ResourceCapability::SetHandlesExist) {
                debug!("{}", t!("configure.mod.handlesExist"));
                let mut result = dsc_resource.set(&desired, false, &self.context)?;
                // A nested configuration resource knows whether its own children changed, which its
                // state doesn't always show.
                let changed = take_config_resource_outcome(&mut self.context, &mut ExecutionInformation::new())
                    .unwrap_or_else(|| result.is_changed());
                // A simulated set compares every desired property, so it also reports a change for
                // an instance that is already gone.
                let would_remove = changed && (existed || !what_if);
                let reported = match &mut result {
                    SetResult::Resource(response) => {
                        // The restart requirements and what-if messages arrive with the state.
                        let mut metadata = Metadata { microsoft: None, other: Map::new() };
                        get_metadata_from_result(Some(&mut self.context), &mut response.after_state, &mut metadata, &mut ExecutionInformation::new())?;
                        metadata.other.remove("whatIf")
                    },
                    SetResult::Group(_) => None,
                };
                (reported, would_remove)
            } else {
                debug!("{}", t!("configure.mod.implementsDelete"));
                let (reported, would_remove) = match dsc_resource.delete(&desired, &self.context)? {
                    DeleteResultKind::ResourceWhatIf(result) => (result.metadata.and_then(|metadata| metadata.what_if), existed),
                    // The simulated delete has the same blind spot as the simulated set above.
                    DeleteResultKind::SyntheticWhatIf(result) => (None, existed && !get_in_desired_state(&result)),
                    DeleteResultKind::ResourceActual => (None, existed),
                };
                // A nested configuration resource applies the same guard to its own children.
                (reported, take_config_resource_outcome(&mut self.context, &mut ExecutionInformation::new())
                    .unwrap_or(would_remove))
            };
            changed |= would_remove;
            if !what_if {
                continue;
            }
            match reported {
                Some(Value::Array(reported)) => messages.extend(reported),
                Some(reported) => messages.push(reported),
                // The resource only simulated the removal through a test, so describe it here.
                None if would_remove => messages.push(Value::String(
                    t!("configure.mod.whatIfRemoveResource", name = evaluated_name, resource_type = resource.resource_type).to_string())),
                None => {},
            }
        }
        Ok((messages, changed))
    }

    fn skip_resource(&mut self, resource: &Resource) -> Result<bool, DscError> {
        if let Some(condition) = &resource.condition {
            let (condition_result, redact) = self.statement_parser.parse_and_execute_with_redaction(condition, &self.context);
            let condition_result = condition_result?;
            if condition_result != Value::Bool(true) {
                let name = if self.statement_parser.redacts_expression_diagnostics(&resource.name, &self.context)
                    && value_is_expression(&resource.name) {
                    parameters::SECURE_VALUE_REDACTED
                } else {
                    self.context.diagnostic_name(&resource.name)
                };
                if redact {
                    let hidden = parameters::SECURE_VALUE_REDACTED;
                    info!("{}", t!("configure.config_doc.skippingResource", name = name, condition = hidden, result = hidden));
                } else {
                    info!("{}", t!("configure.config_doc.skippingResource", name = name, condition = condition, result = condition_result));
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Process the outputs defined in the configuration.
    ///
    /// # Errors
    ///
    /// This function will return an error if the output processing fails.
    pub fn process_output(&mut self) -> Result<(), DscError> {
        self.process_output_filtered(false, false)
    }

    /// Process the outputs that share their name with a parameter, even during what-if execution.
    ///
    /// A configuration resource reads its desired state from them when it tests an instance, and
    /// a test can run while a what-if is in progress.
    ///
    /// # Errors
    ///
    /// This function will return an error if the output processing fails.
    pub(crate) fn process_parameter_outputs(&mut self) -> Result<(), DscError> {
        self.process_output_filtered(true, true)
    }

    /// Process the outputs even during what-if execution.
    ///
    /// A configuration resource reports its outputs as its state, so it needs them projected from
    /// the simulated state of its children. An ordinary configuration skips outputs in what-if.
    ///
    /// # Errors
    ///
    /// This function will return an error if the output processing fails.
    pub(crate) fn project_outputs(&mut self) -> Result<(), DscError> {
        self.process_output_filtered(false, true)
    }

    /// Evaluate the configuration outputs into the context.
    ///
    /// # Arguments
    ///
    /// * `parameters_only` - Only evaluate outputs that share their name with a parameter.
    /// * `include_what_if` - Evaluate outputs even when the execution type is what-if.
    ///
    /// # Errors
    ///
    /// This function will return an error if an output expression fails or returns the wrong type.
    fn process_output_filtered(&mut self, parameters_only: bool, include_what_if: bool) -> Result<(), DscError> {
        if self.config.outputs.is_none() || (!include_what_if && self.context.execution_type == ExecutionKind::WhatIf) {
            return Ok(());
        }
        if let Some(outputs) = &self.config.outputs {
            for (name, output) in outputs {
                if parameters_only && !self.context.parameters().contains_key(name) {
                    continue;
                }
                if matches!(output.r#type, DataType::SecureString | DataType::SecureObject) {
                    warn!("{}", t!("configure.mod.secureOutputSkipped", name = name));
                    continue;
                }
                if let Some(condition) = &output.condition {
                    let condition_result = self.statement_parser.parse_and_execute(condition, &self.context)?;
                    if condition_result != Value::Bool(true) {
                        info!("{}", t!("configure.mod.skippingOutput", name = name));
                        continue;
                    }
                }

                if let ValueOrCopy::Value(value) = &output.value_or_copy {
                    let (value_result, sensitive) = self.statement_parser.parse_and_execute_with_redaction(value, &self.context);
                    let value_result = value_result?;
                    // TODO: handle nullable when supported
                    if value_result.is_string() && output.r#type != DataType::String ||
                        value_result.is_i64() && output.r#type != DataType::Int ||
                        value_result.is_boolean() && output.r#type != DataType::Bool ||
                        value_result.is_array() && output.r#type != DataType::Array ||
                        value_result.is_object() && output.r#type != DataType::Object {
                            return Err(DscError::Validation(t!("configure.mod.outputTypeNotMatch", name = name, expected_type = output.r#type).to_string()));
                    }
                    self.context.insert_output(name.clone(), value_result, sensitive);
                } else {
                    warn!("{}", t!("configure.mod.copyNotSupported", name = name));
                }
            }
        }
        Ok(())
    }

    /// Set the mounted path for the configuration.
    ///
    /// # Arguments
    ///
    /// * `system_root` - The system root to set.
    pub fn set_system_root(&mut self, system_root: &str) {
        self.context.system_root = PathBuf::from(system_root);
    }

    /// Set the parameters and variables context for the configuration.
    ///
    /// # Arguments
    ///
    /// * `parameters_input` - The parameters to set.
    ///
    /// # Errors
    ///
    /// This function will return an error if the parameters are invalid.
    pub fn set_context(&mut self, parameters_input: Option<&Value>) -> Result<(), DscError> {
        if self.context.inherited_sensitive_inputs {
            return evaluate_with_redacted_diagnostics(|| self.bind_context(parameters_input), || {
                t!("configure.resolve.childInputBindingFailed").to_string()
            });
        }
        self.bind_context(parameters_input)
    }

    fn bind_context(&mut self, parameters_input: Option<&Value>) -> Result<(), DscError> {
        let config = serde_json::from_str::<Configuration>(self.json.as_str())?;

        self.context.classify_configuration_inputs(&config);
        self.context.extensions = self.discovery.extensions.values().cloned().collect();
        if self.context.process_mode.is_static_resolution() {
            self.set_user_functions(&config)?;
        }
        self.set_parameters(parameters_input, &config)?;
        self.set_variables(&config)?;
        if !self.context.process_mode.is_static_resolution() {
            self.set_user_functions(&config)?;
        }
        Ok(())
    }

    fn set_parameters(&mut self, parameters_input: Option<&Value>, config: &Configuration) -> Result<(), DscError> {
        let Some(parameters) = &config.parameters else {
            if parameters_input.is_none() {
                info!("{}", t!("configure.mod.noParameters"));
                return Ok(());
            }
            return Err(DscError::Validation(t!("configure.mod.noParametersDefined").to_string()));
        };

        // process input parameters first
        if let Some(parameters_input) = parameters_input {
            let input_parameters: HashMap<String, Value> = import_parameters(parameters_input)?;
            for (name, value) in input_parameters {
                if let Some(constraint) = parameters.get(&name) {
                    debug!("{}", t!("configure.mod.validatingParameter", name = name));
                    check_length(&name, &value, constraint)?;
                    check_allowed_values(&name, &value, constraint)?;
                    check_number_limits_redacted(&name, &value, constraint)?;
                    // TODO: additional array constraints
                    // TODO: object constraints

                    let value = match &constraint.parameter_type {
                        DataType::SecureString => {
                            if let Some(string_value) = value.as_str() {
                                let secure_string = SecureString {
                                    secure_string: string_value.to_string(),
                                };
                                serde_json::to_value(secure_string)?
                            } else {
                                return Err(DscError::Validation(t!("configure.mod.secureStringMustBeString", name = name).to_string()));
                            }
                        },
                        DataType::SecureObject => {
                            if let Some(object_value) = value.as_object() {
                                let secure_object = SecureObject {
                                    secure_object: serde_json::to_value(object_value)?,
                                };
                                serde_json::to_value(secure_object)?
                            } else {
                                return Err(DscError::Validation(t!("configure.mod.secureObjectMustBeObject", name = name).to_string()));
                            }
                        },
                        _ => value.clone(),
                    };
                    validate_parameter_type(&name, &value, &constraint.parameter_type)?;
                    info!("{}", t!("configure.mod.boundParameter", name = name));

                    self.context.bind_parameter(name.clone(), value.clone(), constraint.parameter_type.clone(), false);
                    if let Some(parameters) = &mut self.config.parameters
                        && let Some(parameter) = parameters.get_mut(&name) {
                            parameter.default_value = Some(value);
                        }
                }
                else {
                    return Err(DscError::Validation(t!("configure.mod.parameterNotDefined", name = name).to_string()));
                }
            }
        }

        // Now process default values for parameters that weren't provided in input
        let mut unresolved_parameters: HashMap<String, &Parameter> = parameters
            .iter()
            .filter(|(name, _)| !self.context.parameters().contains_key(*name))
            .map(|(k, v)| (k.clone(), v))
            .collect();

        while !unresolved_parameters.is_empty() {
            let mut resolved_in_this_pass = Vec::new();

            for (name, parameter) in &unresolved_parameters {
                debug!("{}", t!("configure.mod.processingParameter", name = name));
                if let Some(default_value) = &parameter.default_value {
                    debug!("{}", t!("configure.mod.setDefaultParameter", name = name));
                    let secure_type = matches!(parameter.parameter_type, DataType::SecureString | DataType::SecureObject);
                    let sensitive_source = secure_type
                        || self.statement_parser.value_may_use_sensitive_inputs(default_value, &self.context);
                    self.context.process_mode.set(ProcessMode::ParametersDefault);
                    let evaluate_default = || {
                        if self.context.process_mode.is_static_resolution() {
                            resolve::evaluate_value(&mut self.statement_parser, &self.context, default_value)
                        } else if let Some(value) = default_value.as_str() {
                            self.statement_parser.parse_and_execute(value, &self.context)
                        } else {
                            Ok(default_value.clone())
                        }
                    };
                    // Defaults are still plaintext until secure parameter wrapping below.
                    let result = if secure_type {
                        crate::parser::without_input_tracing(evaluate_default)
                            .map_err(|error| match error {
                                DscError::ExpressionSyntax { .. } => error,
                                _ => DscError::Validation(t!("configure.mod.secureDefaultEvaluationFailed", name = name).to_string()),
                            })
                    } else {
                        evaluate_with_redacted_diagnostics(evaluate_default, || t!("configure.mod.defaultEvaluationFailed", name = name).to_string())
                    };
                    self.context.process_mode.set(ProcessMode::Normal);
                    let mut value = result?;

                    let constraint_value = if is_secure_value(&value) {
                        match parameter.parameter_type {
                            DataType::SecureString => value.get("secureString").unwrap_or(&value),
                            DataType::SecureObject => value.get("secureObject").unwrap_or(&value),
                            _ => &value,
                        }
                    } else {
                        &value
                    };
                    let check_constraints = || {
                        check_length(name, constraint_value, parameter)?;
                        check_allowed_values(name, constraint_value, parameter)?;
                        check_number_limits_redacted(name, constraint_value, parameter)
                    };
                    check_constraints().map_err(|error| {
                        if sensitive_source || crate::util::contains_secure_value(&value) {
                            DscError::Validation(t!("configure.mod.sensitiveDefaultConstraintFailed", name = name).to_string())
                        } else {
                            error
                        }
                    })?;

                    if parameter.parameter_type == DataType::SecureString && value.is_string() && !is_secure_value(&value){
                        let secure_string = SecureString {
                            secure_string: value.as_str().unwrap().to_string(),
                        };
                        value = serde_json::to_value(secure_string)?;
                    } else if parameter.parameter_type == DataType::SecureObject && value.is_object() && !is_secure_value(&value) {
                        let secure_object = SecureObject {
                            secure_object: value.clone(),
                        };
                        value = serde_json::to_value(secure_object)?;
                    }

                    validate_parameter_type(name, &value, &parameter.parameter_type)?;
                    self.context.bind_parameter(name.to_string(), value, parameter.parameter_type.clone(), sensitive_source);
                    resolved_in_this_pass.push(name.clone());
                } else {
                    if self.context.process_mode.is_static_resolution() {
                        return Err(DscError::Validation(t!("configure.resolve.requiredParameter", name = name).to_string()));
                    }
                    resolved_in_this_pass.push(name.clone());
                }
            }

            if resolved_in_this_pass.is_empty() {
                let unresolved_names: Vec<_> = unresolved_parameters.keys().map(std::string::String::as_str).collect();
                return Err(DscError::Validation(t!("configure.mod.circularDependency", parameters = unresolved_names.join(", ")).to_string()));
            }

            for name in &resolved_in_this_pass {
                unresolved_parameters.remove(name);
            }
        }

        Ok(())
    }

    fn set_variables(&mut self, config: &Configuration) -> Result<(), DscError> {
        let Some(variables) = &config.variables else {
            debug!("{}", t!("configure.mod.noVariables"));
            return Ok(());
        };

        for (name, value) in variables {
            let sensitive = self.statement_parser.value_may_use_sensitive_inputs(value, &self.context);
            let new_value = evaluate_with_redacted_diagnostics(|| {
                if self.context.process_mode.is_static_resolution() {
                    resolve::evaluate_value(&mut self.statement_parser, &self.context, value)
                } else if let Some(string) = value.as_str() {
                    self.statement_parser.parse_and_execute(string, &self.context)
                } else {
                    Ok(value.clone())
                }
            }, || t!("configure.mod.variableEvaluationFailed", name = name).to_string())?;
            info!("{}", t!("configure.mod.boundVariable", name = name));
            self.context.insert_variable(name.to_string(), new_value, sensitive);
        }
        Ok(())
    }

    fn set_user_functions(&mut self, config: &Configuration) -> Result<(), DscError> {
        let Some(functions) = &config.functions else {
            return Ok(());
        };

        for user_function in functions {
            for (function_name, function_definition) in &user_function.members {
                if self.context.user_functions.contains_key(&format!("{}.{}", user_function.namespace, function_name)) {
                    return Err(DscError::Validation(t!("configure.mod.userFunctionAlreadyDefined", name = function_name, namespace = user_function.namespace).to_string()));
                }
                debug!("{}", t!("configure.mod.addingUserFunction", name = format!("{}.{}", user_function.namespace, function_name)));
                self.context.user_functions.insert(format!("{}.{}", user_function.namespace, function_name), function_definition.clone());
            }
        }
        Ok(())
    }

    fn get_result_metadata(&self, operation: Operation) -> Metadata {
        let end_datetime = local_now();
        Metadata {
            microsoft: Some(
                MicrosoftDscMetadata {
                    duration: Some(config_doc::format_duration(end_datetime - self.context.start_datetime)),
                    end_datetime: Some(format_datetime(end_datetime)),
                    execution_type: Some(self.context.execution_type.clone()),
                    operation: Some(operation),
                    restart_required: self.context.restart_required.clone(),
                    security_context: Some(self.context.security_context.clone()),
                    start_datetime: Some(format_datetime(self.context.start_datetime)),
                    version: Some(self.context.dsc_version.to_string()),
                    copy_loops: None,
                }
            ),
            other: Map::new(),
        }
    }

    fn get_execution_information(&self, operation: Operation, execution_information: &mut ExecutionInformation) {
        let end_datetime = local_now();
        execution_information.duration = Some(config_doc::format_duration(end_datetime - self.context.start_datetime));
        execution_information.end_datetime = Some(format_datetime(end_datetime));
        execution_information.start_datetime = Some(format_datetime(self.context.start_datetime));
        execution_information.version = Some(self.context.dsc_version.to_string());
        execution_information.execution_type = Some(self.context.execution_type.clone());
        execution_information.operation = Some(operation);
        execution_information.restart_required = self.context.restart_required.clone();
        execution_information.security_context = Some(self.context.security_context.clone());
    }

    fn validate_config(&mut self) -> Result<(), DscError> {
        let config: Configuration = serde_json::from_str(self.json.as_str())?;
        let config_security_context = if let Some(directives) = &config.directives {
            directives.security_context.clone()
        } else {
            None
        };
        check_security_context(config.metadata.as_ref(), config_security_context.as_ref())?;

        if let Some(directives) = &config.directives
            && let Some(version_req) = &directives.version
            && !version_req.matches(&self.context.dsc_version) {
                return Err(DscError::Validation(t!("configure.mod.versionNotSatisfied", required_version = version_req, current_version = self.context.dsc_version).to_string()));
            }

        let mut resource_discovery_mode = ResourceDiscoveryMode::PreDeployment;
        if let Some(directives) = &config.directives
            && let Some(resource_discovery_directive) = &directives.resource_discovery {
                resource_discovery_mode = resource_discovery_directive.clone();
            }

        if resource_discovery_mode == ResourceDiscoveryMode::DuringDeployment {
            debug!("{}", t!("configure.mod.skippingResourceDiscovery"));
            self.discovery.refresh_cache = true;
        } else {
            // Perform discovery of resources used in config
            // create an array of DiscoveryFilter using the resource types and requireVersion from the config
            let mut discovery_filter: Vec<DiscoveryFilter> = Vec::new();
            let config_copy = config.clone();
            for resource in config_copy.resources {
                let adapter = get_require_adapter_from_directive(&resource.directives);
                let filter = DiscoveryFilter::new(
                    &resource.resource_type,
                    resource.require_version.clone(),
                    adapter
                );
                if !discovery_filter.contains(&filter) {
                    discovery_filter.push(filter);
                }
                // defer actual unrolling until parameters are available
                if let Some(copy) = &resource.copy {
                    debug!("{}", t!("configure.mod.validateCopy", name = self.context.diagnostic_name(&copy.name), count = diagnostic_copy_count(&copy.count)));
                    if copy.mode.is_some() {
                        return Err(DscError::Validation(t!("configure.mod.copyModeNotSupported").to_string()));
                    }
                    if copy.batch_size.is_some() {
                        return Err(DscError::Validation(t!("configure.mod.copyBatchSizeNotSupported").to_string()));
                    }
                }
            }
            self.discovery.execution_type = self.context.execution_type.clone();
            self.discovery.find_resources(&discovery_filter, self.progress_format)?;

            // now check that each resource in the config was found
            for resource in config.resources.iter() {
                let adapter = get_require_adapter_from_directive(&resource.directives);
                let Some(_dsc_resource) = self.discovery.find_resource(&DiscoveryFilter::new(&resource.resource_type, resource.require_version.clone(), adapter))? else {
                    return Err(DscError::ResourceNotFound(
                        resource.resource_type.to_string(),
                        resource.require_version.as_ref().map(|r| r.to_string()).unwrap_or("".to_string())
                    ));
                };
            }
        }

        self.config = config;
        Ok(())
    }

    /// Evaluate resource name expression and return the resolved name.
    ///
    /// This method evaluates DSC expressions in a resource name, handling both
    /// expressions and literals appropriately.
    ///
    /// # Arguments
    /// * `name` - The resource name that should be evaluated
    ///
    /// # Returns
    /// * `String` - The evaluated resource name
    ///
    /// # Errors
    ///
    /// This function will return an error if:
    /// - Resource name expression evaluation fails
    /// - Expression does not result in a string value
    /// - Statement parser encounters invalid syntax
    fn evaluate_resource_name(&mut self, name: &str) -> Result<String, DscError> {
        if self.context.process_mode.is(ProcessMode::Copy) {
            return Ok(name.to_string());
        }

        // evaluate the resource name (handles both expressions and literals)
        let (evaluated_name, redact) = self.statement_parser.parse_and_execute_with_redaction(name, &self.context);
        let Value::String(evaluated_name) = evaluated_name? else {
            return Err(DscError::Parser(t!("configure.mod.nameResultNotString").to_string()))
        };

        if redact && value_is_expression(name) {
            self.context.mark_sensitive_name(evaluated_name.clone());
        }
        Ok(evaluated_name)
    }
}

pub(crate) fn invoke_resource_property_expressions(
    parser: &mut Statement, context: &Context, properties: Option<&Map<String, Value>>, schema: Option<&Value>,
    resource_type: Option<&FullyQualifiedTypeName>,
) -> Result<Option<Map<String, Value>>, DscError> {
    let Some(properties) = properties else { return Ok(None); };
    let diagnostics = schema.filter(|_| !context.inherited_sensitive_inputs)
        .map(|schema| redact_expression_inputs(&Value::Object(properties.clone()), schema));
    if diagnostics.as_ref().and_then(Value::as_object).is_none() {
        return evaluate_with_redacted_diagnostics(|| {
            evaluate_property_map(parser, context, properties, None).map(Some)
        }, || resource_type.map_or_else(|| t!("configure.mod.sensitivePropertiesEvaluationFailed").to_string(),
            |kind| t!("configure.mod.resourceInputEvaluationFailed", resource_type = kind).to_string()));
    }
    evaluate_property_map(parser, context, properties, diagnostics.as_ref().and_then(Value::as_object))
        .map(Some)
}

/// Evaluate unclassified properties without exposing their values in diagnostics.
///
/// # Errors
///
/// Returns an error if a property expression fails to parse or evaluate.
pub fn invoke_property_expressions(parser: &mut Statement, context: &Context, properties: Option<&Map<String, Value>>) -> Result<Option<Map<String, Value>>, DscError> {
    invoke_resource_property_expressions(parser, context, properties, None, None)
}

fn evaluate_property_map(
    parser: &mut Statement, context: &Context, properties: &Map<String, Value>, diagnostics: Option<&Map<String, Value>>,
) -> Result<Map<String, Value>, DscError> {
    debug!("{}", t!("configure.mod.invokePropertyExpressions"));
    let mut result: Map<String, Value> = Map::new();
    for (name, value) in properties {
        let diagnostic = diagnostics.and_then(|values| values.get(name));
        let hide_values = context.has_sensitive_ambient_inputs() || parser.value_may_use_sensitive_inputs(value, context);
        if let Some(diagnostic) = diagnostic && !hide_values {
            trace!("{}", t!("configure.mod.invokeExpression", name = name, value = diagnostic));
        } else {
            trace!("{}", t!("configure.mod.invokeExpression", name = name, value = parameters::SECURE_VALUE_REDACTED));
        }
        let mut evaluate = || evaluate_property_value(parser, context, value);
        let evaluated = if diagnostic == Some(value) && !hide_values {
            evaluate()?
        } else {
            evaluate_with_redacted_diagnostics(evaluate, || {
                t!("configure.mod.sensitivePropertyEvaluationFailed", name = name).to_string()
            })?
        };
        result.insert(name.clone(), evaluated);
    }
    Ok(result)
}

pub(crate) fn value_is_expression(value: &str) -> bool {
    let value = value.trim_start();
    value.starts_with('[') && !value.starts_with("[[")
}

fn diagnostic_copy_count(count: &IntOrExpression) -> String {
    match count {
        IntOrExpression::Int(count) => count.to_string(),
        IntOrExpression::Expression(_) => parameters::SECURE_VALUE_REDACTED.to_string(),
    }
}

fn value_contains_expression(value: &Value) -> bool {
    match value {
        Value::String(value) => value_is_expression(value),
        Value::Array(values) => values.iter().any(value_contains_expression),
        Value::Object(values) => values.values().any(value_contains_expression),
        _ => false,
    }
}

fn evaluate_property_value(parser: &mut Statement, context: &Context, value: &Value) -> Result<Value, DscError> {
    match value {
        Value::Object(_) if is_secure_value(value) => Ok(value.clone()),
        Value::Object(object) => {
            let diagnostics = redact(value);
            evaluate_property_map(parser, context, object, diagnostics.as_object()).map(Value::Object)
        },
        Value::Array(elements) => elements.iter().map(|element| match element {
            Value::Array(_) => Err(DscError::Parser(t!("configure.mod.nestedArraysNotSupported").to_string())),
            Value::String(statement) => {
                let result = parser.parse_and_execute(statement, context)?;
                if !result.is_string() {
                    return Err(DscError::Parser(t!("configure.mod.arrayElementCouldNotTransformAsString").to_string()));
                }
                Ok(result)
            },
            _ => evaluate_property_value(parser, context, element),
        }).collect(),
        Value::String(statement) => parser.parse_and_execute(statement, context),
        _ => Ok(value.clone()),
    }
}


/// Validate that a parameter value matches the expected type.
///
/// # Arguments
/// * `name` - The name of the parameter.
/// * `value` - The value of the parameter.
/// * `parameter_type` - The expected type of the parameter.
///
/// # Returns
/// * `Result<(), DscError>` - Ok if the value matches the expected type, Err otherwise.
///
/// # Errors
/// This function will return an error if the value does not match the expected type.
///
pub fn validate_parameter_type(name: &str, value: &Value, parameter_type: &DataType) -> Result<(), DscError> {
    match parameter_type {
        DataType::SecureString => {
            if serde_json::from_value::<SecureString>(value.clone()).is_err() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotSecureString", name = name).to_string()));
            }
        }
        DataType::String => {
            if !value.is_string() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotString", name = name).to_string()));
            }
        },
        DataType::Int => {
            if !value.is_i64() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotInteger", name = name).to_string()));
            }
        },
        DataType::Bool => {
            if !value.is_boolean() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotBoolean", name = name).to_string()));
            }
        },
        DataType::Array => {
            if !value.is_array() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotArray", name = name).to_string()));
            }
        },
        DataType::SecureObject => {
            if serde_json::from_value::<SecureObject>(value.clone()).is_err() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotSecureObject", name = name).to_string()));
            }
        },
        DataType::Object => {
            if !value.is_object() {
                return Err(DscError::Validation(t!("configure.mod.parameterNotObject", name = name).to_string()));
            }
        },
    }

    Ok(())
}

fn get_failure_from_error(err: &DscError) -> Option<Failure> {
    Some(Failure::from_error(err, 2))
}

#[cfg(test)]
mod tests {
    use crate::dscresources::dscresource::DscResource;
    use crate::schemas::dsc_repo::DscRepoSchema;
    use super::*;
    use serde_json::json;

    fn included(changed_properties: Value, execution_information: Value) -> Value {
        json!([{
            "executionInformation": execution_information, "name": "child", "type": "Test/Child",
            "result": {"beforeState": {}, "afterState": {}, "changedProperties": changed_properties}
        }])
    }

    #[test_case::test_case(Kind::Importer, included(json!(["value"]), json!({})), Some(true); "changed child")]
    #[test_case::test_case(Kind::Importer, included(json!([]), json!({})), Some(false); "unchanged child")]
    #[test_case::test_case(Kind::Importer, included(json!([]), json!({"stateChanged": true})), Some(true); "nested importer with a changed child")]
    #[test_case::test_case(Kind::Importer, json!([]), Some(false); "no children")]
    #[test_case::test_case(Kind::Importer, json!({"value": 1}), None; "state is not a list of results")]
    #[test_case::test_case(Kind::Resource, included(json!(["value"]), json!({})), None; "not an importer")]
    fn importer_state_changed(kind: Kind, after_state: Value, expected: Option<bool>) {
        let mut resource = DscResource::new();
        resource.kind = kind;
        let set_result = SetResult::Resource(ResourceSetResponse {
            before_state: json!([]), after_state, changed_properties: Some(Vec::new()),
        });
        let changed = get_included_set_results(&resource, &set_result).map(|included| SetResult::Group(included).is_changed());
        assert_eq!(changed, expected);
    }

    #[test]
    fn importer_inherits_restarts_of_included_resources() {
        let restart = json!([{"system": "included"}]);
        let mut resource = DscResource::new();
        resource.kind = Kind::Importer;
        let set_result = SetResult::Resource(ResourceSetResponse {
            before_state: json!([]),
            after_state: included(json!([]), json!({"restartRequired": restart})),
            changed_properties: Some(Vec::new()),
        });
        let included = get_included_set_results(&resource, &set_result).unwrap();
        let mut context = Context::new();
        let mut execution_information = ExecutionInformation::new();
        inherit_group_restarts(&mut context, &mut execution_information,
            included.iter().map(|child| child.execution_information.as_ref()));
        assert_eq!(serde_json::to_value(&execution_information.restart_required).unwrap(), restart);
        assert_eq!(serde_json::to_value(&context.restart_required).unwrap(), restart);
    }

    #[test]
    fn resource_expression_diagnostics_account_for_nested_schema_and_missing_schema() {
        let schema = json!({
            "$defs": {"secret": {"writeOnly": true}},
            "properties": {
                "account": {"items": {"properties": {"token": {"$ref": "#/$defs/secret"}}}},
                "public": {"type": "string"}
            }
        });
        let mut properties = json!({"account": [{"token": "[concat('private-canary',)]"}]});
        let mut parser = Statement::new().unwrap();
        let context = Context::new();
        for schema in [Some(&schema), None] {
            let error = invoke_resource_property_expressions(&mut parser, &context, properties.as_object(), schema, None)
                .unwrap_err().to_string();
            assert!(error.contains("Expression syntax error at line 1, column"), "{error}");
            assert!(!error.contains("account"), "{error}");
            assert!(!error.contains("private-canary"), "{error}");
        }

        properties["account"] = json!("[createArray(createObject('token', 'private-canary'))]");
        properties["public"] = json!("[concat('public','-value')]");
        let diagnostics = redact_expression_inputs(&properties, &schema);
        assert_eq!(diagnostics["account"], parameters::SECURE_VALUE_REDACTED);
        assert_eq!(diagnostics["public"], properties["public"]);
        let result = invoke_resource_property_expressions(&mut parser, &context, properties.as_object(), Some(&schema), None)
            .unwrap().unwrap();
        assert_eq!(result["account"], json!([{"token": "private-canary"}]));
        assert_eq!(result["public"], "public-value");
    }

    #[test]
    fn inherited_property_errors_hide_keys_even_with_a_schema() {
        let mut context = Context::new();
        context.mark_inherited_inputs_sensitive();
        let mut parser = Statement::new().unwrap();
        let schema = json!({"type": "object"});
        let properties = json!({"private-inherited-key": "[int('not a number')]"});
        let error = invoke_resource_property_expressions(
            &mut parser, &context, properties.as_object(), Some(&schema), None,
        ).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("private-inherited-key"), "{error}");
    }

    #[test]
    fn configuration_sensitive_expression_errors_keep_known_property_locations() {
        let mut parser = Statement::new().unwrap();
        let mut context = Context::new();
        context.set_unclassified_properties(json!({"token": "private-canary"}).as_object().cloned());
        let properties = json!({"public": "[int(properties().token)]"});
        let schema = json!({"properties": {"public": {"type": "integer"}}});
        let error = invoke_resource_property_expressions(
            &mut parser, &context, properties.as_object(), Some(&schema), None,
        ).unwrap_err().to_string();
        assert!(error.contains("Failed to evaluate property 'public'"), "{error}");
        assert!(!error.contains("private-canary"), "{error}");
    }

    #[test]
    fn configuration_schema_errors_do_not_echo_sensitive_inputs() {
        let schema = json!({"properties": {"parameters": {"properties": {"credential": {
            "properties": {"defaultValue": {"type": "integer"}}
        }}}}});
        let document = json!({"parameters": {"credential": {"type": "secureObject", "defaultValue": {
            "token": "default-error-canary"
        }}}});
        let error = validate_configuration_document(&schema, &document).unwrap_err().to_string();
        assert!(error.contains("/parameters/credential/defaultValue"), "{error}");
        assert!(!error.contains("default-error-canary"), "{error}");
        for (field, input) in [
            ("parameters", json!([{"type": "secureString", "defaultValue": "private-canary"}])),
            ("parameters", json!({"token": {"type": "securestring", "defaultValue": "private-canary"}})),
            ("parameters", json!({"token": {"type": "secureString", "allowedValues": ["private-canary"]}})),
            ("parameters", json!({"token": {"type": "secureString", "DefaultValue": "private-canary"}})),
            ("parameters", json!({"token": {"type": "secureString", "default_value": "private-canary"}})),
            ("parameters", json!({"token": {"type": "string", "defaultValue": "private-canary"}})),
            ("Parameters", json!({"token": {"type": "secureString", "defaultValue": "private-canary"}})),
            ("resources", json!({"properties": {"password": "private-canary"}})),
            ("resources", json!([[{"properties": {"password": "private-canary"}}]])),
            ("resources", json!([{"Properties": {"password": "private-canary"}}])),
            ("resources", json!([{"property": {"password": "private-canary"}}])),
            ("functions", json!([{"members": {"secret": [{"output": {"type": "secureString", "value": "private-canary"}}]}}])),
            ("functions", json!([{"members": {"secret": {
                "Parameters": [{"name": "token", "type": "secureString", "defaultValue": "private-canary"}],
                "output": {"type": "string", "value": "private-canary"}
            }}}])),
            ("outputs", json!({"token": {"type": "secureString", "value": "private-canary"}})),
            ("outputs", json!({"token": {"type": "secureString", "condition": "private-canary"}})),
            ("outputs", json!({"token": {"type": "secureString", "copy": {"count": "private-canary"}}})),
        ] {
            let document = json!({(field): input});
            let schema = json!({"properties": {(field): {"type": "string"}}});
            let error = validate_configuration_document(&schema, &document).unwrap_err().to_string();
            assert!(error.contains(&format!("/{field}")), "{error}");
            assert!(!error.contains("private-canary"), "{error}");
        }
        let document = json!([{"parameters": {"secret": {"type": "secureString", "defaultValue": "private-canary"}}}]);
        let error = validate_configuration_document(&json!({"type": "object"}), &document).unwrap_err().to_string();
        assert!(!error.contains("private-canary"), "{error}");
    }

    #[test]
    fn configuration_root_write_only_masks_property_names() {
        let mut parser = Statement::new().unwrap();
        let properties = json!({"private-key-canary": "[int('invalid')]"});
        let error = invoke_resource_property_expressions(&mut parser, &Context::new(), properties.as_object(),
            Some(&json!({"writeOnly": true})), None).unwrap_err().to_string();
        assert!(error.contains("expression details are redacted"), "{error}");
        assert!(!error.contains("private-key-canary"), "{error}");
    }

    #[test]
    fn configuration_references_classify_action_and_adapter_output_schemas() {
        let private = json!({"observed": "private-output"});
        let public = json!({"name": "public-output"});
        let mut action = crate::actions::dscaction::DscAction::new();
        action.input_schema = json!({"type": "object"}).as_object().cloned();
        action.output_schema = json!({"properties": {"observed": {"writeOnly": true}}}).as_object().cloned();
        let mut adapted = crate::dscresources::dscresource::DscResource::new();
        adapted.require_adapter = Some("Test/Adapter".parse().unwrap());
        adapted.schema = json!({
            "$defs": {"secret": {"writeOnly": true}},
            "x-dsc-outputSchema": {"properties": {"observed": {"$ref": "#/$defs/secret"}}}
        }).as_object().cloned();
        for resource in [&action as &dyn ResourceInvoke, &adapted] {
            let mut context = Context::new();
            store_reference(&mut context, resource, "instance".to_string(), public.clone());
            assert!(!context.is_sensitive_reference("instance"));
            store_reference(&mut context, resource, "instance".to_string(), private.clone());
            assert!(context.is_sensitive_reference("instance"));
            assert_eq!(context.reference("instance"), Some(&private));
        }
    }

    #[test]
    fn reference_inherits_sensitive_invocation_arguments() {
        let mut action = crate::actions::dscaction::DscAction::new();
        action.input_schema = json!({"type": "object"}).as_object().cloned();
        let mut context = Context::new();
        context.insert_reference("Test/Resource:source".to_string(), "private-argument".into(), true);
        let transport_context = context.clone();
        assert!(crate::resources::resource_invoke::expression_args_are_sensitive(
            std::iter::once("[reference(resourceId('Test/Resource', 'source'))]"),
            &transport_context,
        ));
        let output = json!({"observed": "private-argument"});
        store_reference(&mut context, &action, "instance".to_string(), output.clone());
        assert!(context.is_sensitive_reference("instance"));
        assert_eq!(context.reference("instance"), Some(&output));
    }

    #[test]
    fn diagnostic_schema_uses_raw_adapted_resource_schema() {
        let schema = json!({"embedded": {}, "properties": {"token": {"writeOnly": true}}});
        let mut resource = crate::dscresources::dscresource::DscResource::new();
        resource.adapted_manifest = Some(serde_json::from_value(json!({
            "$schema": crate::dscresources::adapted_resource_manifest::AdaptedDscResourceManifest::default_schema_id_uri(),
            "type": "Test/Target",
            "kind": "resource",
            "version": "1.0.0",
            "capabilities": [],
            "path": "target",
            "requireAdapter": "Test/Adapter",
            "schema": schema,
        })).unwrap());
        resource.schema = Some(resource.adapted_manifest.as_ref().unwrap().schema.clone());
        assert_eq!(input_diagnostic_schema(&resource), Some(schema));
    }

    #[test]
    fn configuration_reference_rechecks_inputs_only_when_the_schema_was_missing() {
        let mut resource = crate::actions::dscaction::DscAction::new();
        resource.input_schema = json!({"properties": {"secret": {"writeOnly": true}}}).as_object().cloned();
        for (input, awaiting_schema, derived, sensitive) in [
            (json!({"name": "public"}), true, false, false),
            (json!({"secret": "private"}), true, false, true),
            (json!({"name": "derived"}), false, true, true),
        ] {
            let mut context = Context::new();
            context.set_evaluated_properties(input.as_object().cloned(), true, derived);
            context.properties_awaiting_schema = awaiting_schema;
            let output = json!({"name": "result"});
            store_reference(&mut context, &resource, "instance".to_string(), output.clone());
            assert_eq!(context.properties(), input.as_object());
            assert_eq!(context.has_sensitive_expression_inputs(), sensitive);
            context.set_evaluated_properties(None, false, false);
            assert_eq!(context.is_sensitive_reference("instance"), sensitive);
            assert_eq!(context.reference("instance"), Some(&output));
        }
    }

    #[test]
    fn configuration_references_propagate_only_to_dependent_results() {
        let document = json!({"$schema": Configuration::default_schema_id_uri(), "resources": []});
        let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
        let mut target = crate::dscresources::dscresource::DscResource::new();
        target.schema = json!({"type": "object"}).as_object().cloned();
        configurator.context.insert_reference("Test/Resource:source".to_string(), "private-reference-value".into(), true);

        for (name, expression, expected, sensitive) in [
            ("derived", "[reference('Test/Resource:source')]", "private-reference-value", true),
            ("properties", "[properties().output]", "private-reference-value", true),
            ("public", "[concat('public', '-value')]", "public-value", false),
        ] {
            let resource = serde_json::from_value(json!({
                "type": "Test/Resource", "name": name, "properties": {"output": expression},
            })).unwrap();
            let result = configurator.get_properties(&resource, &target, Operation::Get).unwrap().unwrap();
            assert_eq!(result["output"], expected);
            let id = resource_id("Test/Resource", name);
            store_reference(&mut configurator.context, &target, id.clone(), Value::Object(result));
            assert_eq!(configurator.context.is_sensitive_reference(&id), sensitive);
        }

        let error = configurator.statement_parser.parse_and_execute(
            "[restartRequired(reference('Test/Resource:derived').output)]", &configurator.context,
        ).unwrap_err().to_string();
        assert!(error.contains("expression details are redacted"), "{error}");
        assert!(!error.contains("private-reference-value"), "{error}");
        let error = configurator.statement_parser.parse_and_execute(
            "[restartRequired(reference('Test/Resource:public').output)]", &configurator.context,
        ).unwrap_err().to_string();
        assert!(error.contains("public-value"), "{error}");
    }

    #[test]
    fn configuration_classifies_host_functions_before_binding_defaults() {
        let document = json!({
            "$schema": Configuration::default_schema_id_uri(),
            "parameters": {"count": {"type": "int", "minValue": 60000, "defaultValue": "[example.count()]"}},
            "resources": [],
        });
        let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
        configurator.context.user_functions.insert("example.count".to_string(), serde_json::from_value(json!({
            "output": {"type": "int", "value": r#"[int(json('{"secureString":"54321"}').secureString)]"#},
        })).unwrap());
        let error = configurator.set_context(None).unwrap_err().to_string();
        assert!(error.contains("constraint details are redacted"), "{error}");
        assert!(!error.contains("54321"), "{error}");
    }

    #[test]
    fn configuration_classifies_properties_derived_from_live_function_bodies() {
        let document = json!({"$schema": Configuration::default_schema_id_uri(), "resources": []});
        let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
        configurator.context.user_functions.insert("example.token".to_string(), serde_json::from_value(json!({
            "output": {"type": "string", "value": r#"[json('{"secureString":"private-live-value"}').secureString]"#},
        })).unwrap());
        let mut target = crate::dscresources::dscresource::DscResource::new();
        target.schema = json!({"type": "object"}).as_object().cloned();
        let resource = serde_json::from_value(json!({
            "type": "Test/Resource", "name": "Example", "properties": {"nested": {"token": "[example.token()]"}},
        })).unwrap();
        let result = configurator.get_properties(&resource, &target, Operation::Get).unwrap().unwrap();
        assert_eq!(result["nested"]["token"], "private-live-value");
        assert_eq!(configurator.context.property_sensitivity(), (false, true));
    }

    #[test]
    fn configuration_adapter_transfer_keeps_derived_input_sensitivity() {
        let mut context = Context::new();
        let inputs = json!({"public": "private-derived"}).as_object().unwrap().clone();
        context.set_evaluated_properties(Some(inputs.clone()), false, true);
        context.transfer_adapter_properties(inputs.clone());
        assert!(context.has_sensitive_evaluated_inputs());
        assert_eq!(context.properties(), Some(&inputs));
    }

    #[test]
    fn configuration_adapter_transfer_does_not_inherit_a_public_classification_for_new_inputs() {
        let inputs = json!({"name": "replacement"}).as_object().unwrap().clone();
        for prior in [None, Some(json!({"name": "original"}).as_object().unwrap().clone())] {
            let mut context = Context::new();
            context.set_properties(prior, false);
            context.transfer_adapter_properties(inputs.clone());
            assert!(context.has_sensitive_expression_inputs());
            assert_eq!(context.properties(), Some(&inputs));
        }
    }

    #[test]
    fn configuration_generic_adapter_schema_does_not_classify_nested_inputs() {
        let mut resource = crate::dscresources::dscresource::DscResource::new();
        resource.kind = Kind::Adapter;
        resource.schema = json!({"type": "object"}).as_object().cloned();
        let input = r#"{"resources":[{"properties":{"token":"private-canary"}}]}"#;
        assert_eq!(diagnostic_state(&resource, input, &Context::new()), parameters::SECURE_VALUE_REDACTED);
    }

    #[test]
    fn configuration_schema_errors_keep_public_details_alongside_redacted_inputs() {
        let schema = json!({"properties": {"resources": {"items": {"properties": {"type": {"type": "string"}}}}}});
        let document = json!({"resources": [{"type": 42, "properties": {"token": "private-canary"}}]});
        let error = validate_configuration_document(&schema, &document).unwrap_err().to_string();
        assert!(error.contains("42 is not of type"), "{error}");
        assert!(!error.contains("private-canary"), "{error}");
    }

    #[test]
    fn configuration_schema_errors_hide_inherited_resource_names() {
        let schema = json!({"properties": {"resources": {"items": {"properties": {"name": {"maxLength": 1}}}}}});
        let document = json!({"resources": [{"name": "private-inherited-name"}]});
        let error = validate_configuration_document(&schema, &document).unwrap_err().to_string();
        assert!(error.contains("private-inherited-name"), "{error}");
        let error = validate_configuration_document_with_diagnostics(&schema, &document, true).unwrap_err().to_string();
        assert!(error.contains("/properties/resources/items/properties/name/maxLength"), "{error}");
        assert!(!error.contains("private-inherited-name"), "{error}");
    }

    #[test]
    fn configuration_schema_errors_hide_malformed_function_parameters() {
        for (parameters, path) in [
            (json!([{"name": "token", "type": "secureString", "defaultValue": "private-function-default"}]), "/0/defaultValue"),
            (json!("private-function-default"), ""),
        ] {
            let document = json!({"functions": [{"members": {"secret": {
                "parameters": parameters, "output": {"type": "string", "value": "public"}
            }}}]});
            let schema = json!({"properties": {"functions": {"items": {"properties": {"members": {
                "properties": {"secret": {"properties": {"parameters": {
                    "type": "array", "items": {"properties": {"defaultValue": {"type": "integer"}}}
                }}}}
            }}}}}});
            let error = validate_configuration_document(&schema, &document).unwrap_err().to_string();
            assert!(error.contains(&format!("/parameters{path}")), "{error}");
            assert!(!error.contains("private-function-default"), "{error}");
        }
    }

    #[test_case::test_case(time::macros::datetime!(2026-02-03 04:05:06 UTC), "2026-02-03T04:05:06+00:00"; "whole seconds")]
    #[test_case::test_case(time::macros::datetime!(2026-02-03 04:05:06.010 UTC), "2026-02-03T04:05:06.010+00:00"; "milliseconds")]
    #[test_case::test_case(time::macros::datetime!(2026-02-03 04:05:06.000010 UTC), "2026-02-03T04:05:06.000010+00:00"; "microseconds")]
    #[test_case::test_case(time::macros::datetime!(2026-02-03 04:05:06.000000010 -08:30), "2026-02-03T04:05:06.000000010-08:30"; "nanoseconds and local offset")]
    fn execution_timestamp(datetime: OffsetDateTime, expected: &str) {
        assert_eq!(format_datetime(datetime), expected);
    }

    #[test]
    fn config_resource_secure_default_constraints_match_explicit_inputs() {
        for (constraints, valid) in [
            (json!({"minLength": 1, "maxLength": 3}), true),
            (json!({"allowedValues": ["abc"]}), true),
            (json!({"minLength": 4}), false),
            (json!({"maxLength": 2}), false),
            (json!({"allowedValues": ["different"]}), false),
        ] {
            for default in [json!("abc"), json!({"secureString": "abc"})] {
                for supplied in [false, true] {
                    let mut parameter = constraints.as_object().unwrap().clone();
                    parameter.insert("type".to_string(), json!("secureString"));
                    parameter.insert("defaultValue".to_string(), default.clone());
                    let configuration = json!({
                        "$schema": Configuration::default_schema_id_uri(),
                        "parameters": {"secret": parameter},
                        "resources": [],
                    });
                    let mut configurator = Configurator::new(&configuration.to_string(), ProgressFormat::None).unwrap();
                    let input = supplied.then(|| json!({"parameters": {"secret": {"value": "abc"}}}));
                    let result = configurator.set_context(input.as_ref());
                    assert_eq!(result.is_ok(), valid, "{constraints}, {default}, supplied={supplied}: {result:?}");
                    if valid {
                        assert_eq!(configurator.context.parameters()["secret"].0, json!({"secureString": "abc"}));
                    }
                }
            }
        }
    }

    #[test]
    fn numeric_default_constraint_errors_omit_the_rejected_value() {
        for (default, sensitive) in [
            (json!(54321), false),
            (json!(r#"[int(json('{"secureString":"54321"}').secureString)]"#), true),
        ] {
            let document = json!({
                "$schema": Configuration::default_schema_id_uri(),
                "parameters": {"count": {"type": "int", "minValue": 60000, "defaultValue": default}},
                "resources": [],
            });
            let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
            let error = configurator.set_context(None).unwrap_err().to_string();
            assert!(!error.contains("54321") && !error.contains("60000"), "{error}");
            assert_eq!(error.contains("constraint details are redacted"), sensitive, "{error}");
        }
    }

    #[test]
    fn default_bound_from_unclassified_properties_stays_sensitive_after_properties_change() {
        let document = json!({
            "$schema": Configuration::default_schema_id_uri(),
            "parameters": {"text": {"type": "string", "defaultValue": "[properties().token]"}},
            "resources": [],
        });
        let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
        configurator.context.set_unclassified_properties(Some(
            json!({"token": "private-bound-default"}).as_object().unwrap().clone(),
        ));
        let config = configurator.config.clone();
        configurator.set_parameters(None, &config).unwrap();
        configurator.context.set_evaluated_properties(None, false, false);

        assert!(configurator.context.has_sensitive_evaluated_inputs());
        assert_eq!(
            Statement::new().unwrap().parse_and_execute("[parameters('text')]", &configurator.context).unwrap(),
            json!("private-bound-default"),
        );
    }

    #[test]
    fn public_property_evaluation_hides_unclassified_input_errors() {
        let properties = json!({"token": "[int('unclassified-private-canary')]"});
        let error = invoke_property_expressions(
            &mut Statement::new().unwrap(), &Context::new(), properties.as_object(),
        ).unwrap_err().to_string();
        assert!(error.contains("redacted"), "{error}");
        assert!(!error.contains("unclassified-private-canary"), "{error}");
    }

    #[test]
    fn config_resource_secure_wrappers_are_opaque_property_values() {
        let properties = json!({
            "direct": {"secureString": "[parameters('missing')]"},
            "array": [
                {"secureString": "[parameters('missing')]"},
                {"nested": {"secureObject": {"token": "[parameters('missing')]"}}},
            ],
            "plain": "[string(5)]",
        });
        let mut expected = properties.as_object().unwrap().clone();
        expected.insert("plain".to_string(), json!("5"));
        let result = invoke_property_expressions(
            &mut Statement::new().unwrap(), &Context::new(), properties.as_object(),
        ).unwrap().unwrap();
        assert_eq!(result, expected);
    }

    #[test]
    fn jsonrpc_concurrent_configurators_own_independent_pools() {
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2).map(|_| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let document = json!({
                    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
                    "resources": [
                        {"name": "first", "type": "Test/JsonRpc", "properties": {"delayMS": 100}},
                        {"name": "second", "type": "Test/JsonRpc", "properties": {"delayMS": 100}}
                    ]
                });
                barrier.wait();
                let mut configurator = Configurator::new(&document.to_string(), ProgressFormat::None).unwrap();
                let first = serde_json::to_value(configurator.invoke_get().unwrap()).unwrap();
                let first_pid = first["results"][0]["result"]["actualState"]["processId"].as_u64().unwrap();
                assert_eq!(first["results"][1]["result"]["actualState"]["processId"], first_pid);
                let second = serde_json::to_value(configurator.invoke_get().unwrap()).unwrap();
                let second_pid = second["results"][0]["result"]["actualState"]["processId"].as_u64().unwrap();
                assert_ne!(first_pid, second_pid);
                (first_pid, second_pid)
            })
        }).collect();
        let processes: Vec<_> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
        assert_ne!(processes[0].0, processes[1].0);
        assert_ne!(processes[0].1, processes[1].1);
    }

    fn resource_with_export(export: Value) -> DscResource {
        let mut resource = DscResource::new();
        resource.manifest = Some(serde_json::from_value(json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/Test",
            "version": "0.1.0",
            "export": export
        })).unwrap());
        resource
    }

    #[test]
    fn no_manifest_supports_filtering() {
        let resource = DscResource::new();
        assert!(resource_supports_export_filtering(&resource));
    }

    #[test]
    fn export_without_filtering_declaration_supports_filtering() {
        let resource = resource_with_export(json!({ "executable": "test" }));
        assert!(resource_supports_export_filtering(&resource));
    }

    #[test]
    fn export_with_schema_supports_filtering() {
        let resource = resource_with_export(json!({ "executable": "test", "schema": { "command": { "executable": "test" } } }));
        assert!(resource_supports_export_filtering(&resource));
    }

    #[test]
    fn export_with_supports_filtering_false_does_not_support_filtering() {
        let resource = resource_with_export(json!({ "executable": "test", "supportsFiltering": false }));
        assert!(!resource_supports_export_filtering(&resource));
    }

    #[test]
    fn export_with_supports_filtering_true_supports_filtering() {
        let resource = resource_with_export(json!({ "executable": "test", "supportsFiltering": true }));
        assert!(resource_supports_export_filtering(&resource));
    }

    #[test]
    fn filter_input_object_is_single_filter() {
        let filters = parse_export_filter_input(r#"{"name":"test"}"#).unwrap();
        assert_eq!(filters.len(), 1);
        assert_eq!(filters[0].get("name"), Some(&json!("test")));
    }

    #[test]
    fn filter_input_array_is_multiple_filters() {
        let filters = parse_export_filter_input(r#"[{"name":"one"},{"name":"two"}]"#).unwrap();
        assert_eq!(filters.len(), 2);
    }

    #[test]
    fn filter_input_strips_metadata() {
        let filters = parse_export_filter_input(r#"{"name":"test","_metadata":{"securityContext":"current"}}"#).unwrap();
        assert_eq!(filters.len(), 1);
        assert!(!filters[0].contains_key("_metadata"));
    }

    #[test]
    fn filter_input_scalar_is_error() {
        assert!(parse_export_filter_input(r#""test""#).is_err());
    }

    #[test]
    fn filter_input_array_with_non_object_is_error() {
        assert!(parse_export_filter_input(r#"[{"name":"one"},"two"]"#).is_err());
    }

    #[test]
    fn filter_input_invalid_json_is_error() {
        assert!(parse_export_filter_input("not json").is_err());
    }

    #[test]
    fn refresh_env_metadata_is_ignored_during_what_if() {
        let mut context = Context::new();
        context.operation = Some(Operation::Set);
        context.execution_type = ExecutionKind::WhatIf;
        let mut properties = json!({
            "value": "current",
            "_metadata": {
                "_refreshEnv": true,
                "custom": "kept"
            }
        });
        let mut metadata = Metadata {
            microsoft: None,
            other: Map::new(),
        };
        let mut execution_information = ExecutionInformation::default();

        get_metadata_from_result(Some(&mut context), &mut properties, &mut metadata, &mut execution_information).unwrap();

        assert!(!metadata.other.contains_key("_refreshEnv"));
        assert_eq!(metadata.other.get("custom"), Some(&json!("kept")));
    }
}
