// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use time::{Duration, OffsetDateTime};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::HashMap, fmt::Display};

use crate::{
    schemas::{
        dsc_repo::DscRepoSchema,
        transforms::{idiomaticize_externally_tagged_enum, idiomaticize_string_enum}
    },
    types::{FullyQualifiedTypeName, ResourceVersionReq, SemanticVersionReq}
};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = SecurityContextKind::transform_export_schema_uris,
    transform = SecurityContextKind::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "securityContext", folder_path = "executionInformation")]
pub enum SecurityContextKind {
    Current,
    Elevated,
    Restricted,
}

impl Display for SecurityContextKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let context_str = match self {
            SecurityContextKind::Current => "current",
            SecurityContextKind::Elevated => "elevated",
            SecurityContextKind::Restricted => "restricted",
        };
        write!(f, "{context_str}")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = Operation::transform_export_schema_uris,
    transform = Operation::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "operation", folder_path = "executionInformation")]
pub enum Operation {
    Get,
    Set,
    Delete,
    Test,
    Export,
    Invoke,
}

impl Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let operation_str = match self {
            Operation::Get => "get",
            Operation::Set => "set",
            Operation::Delete => "delete",
            Operation::Test => "test",
            Operation::Export => "export",
            Operation::Invoke => "invoke",
        };
        write!(f, "{operation_str}")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = ExecutionKind::transform_export_schema_uris,
    transform = ExecutionKind::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "executionType", folder_path = "executionInformation")]
pub enum ExecutionKind {
    Actual,
    WhatIf,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline)]
pub struct Process {
    pub name: String,
    pub id: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_externally_tagged_enum,
    transform = RestartRequired::transform_export_schema_uris,
    transform = RestartRequired::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "restartRequired", folder_path = "executionInformation")]
pub enum RestartRequired {
    System(String),
    Service(String),
    Process(Process),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = ResourceDiscoveryMode::transform_export_schema_uris,
    transform = ResourceDiscoveryMode::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "resourceDiscovery", folder_path = "directive")]
pub enum ResourceDiscoveryMode {
    PreDeployment,
    DuringDeployment,
}

impl Display for ResourceDiscoveryMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode_str = match self {
            ResourceDiscoveryMode::PreDeployment => "preDeployment",
            ResourceDiscoveryMode::DuringDeployment => "duringDeployment",
        };
        write!(f, "{mode_str}")
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline)]
pub struct MicrosoftDscMetadata {
    /// The duration of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    /// The end time of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_datetime: Option<String>,
    /// The type of execution
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_type: Option<ExecutionKind>,
    /// The operation being performed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<Operation>,
    /// Indicates what needs to be restarted after the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_required: Option<Vec<RestartRequired>>,
    /// Copy loop context for resources expanded from copy loops
    #[serde(rename = "copyLoops", skip_serializing_if = "Option::is_none")]
    pub copy_loops: Option<Map<String, Value>>,
    /// The security context of the configuration operation, can be specified to be required
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_context: Option<SecurityContextKind>,
    /// The start time of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_datetime: Option<String>,
    /// Version of DSC
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl MicrosoftDscMetadata {
    /// Creates a new instance of `MicrosoftDscMetadata` with the duration
    ///
    /// # Arguments
    ///
    /// * `start` - The start time of the configuration operation
    /// * `end` - The end time of the configuration operation
    ///
    /// # Returns
    ///
    /// A new instance of `MicrosoftDscMetadata` with the duration calculated from the start and end times.
    #[must_use]
    pub fn new_with_duration(start: &OffsetDateTime, end: &OffsetDateTime) -> Self {
        Self {
            duration: Some(format_duration(*end - *start)),
            ..Default::default()
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = ExecutionInformation::transform_export_schema_uris,
    transform = ExecutionInformation::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "executionInformation", folder_path = "config")]
pub struct ExecutionInformation {
    /// The duration of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    /// The end time of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_datetime: Option<String>,
    /// The type of execution
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_type: Option<ExecutionKind>,
    /// The operation being performed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<Operation>,
    /// Indicates what needs to be restarted after the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_required: Option<Vec<RestartRequired>>,
    /// Copy loop context for resources expanded from copy loops
    #[serde(rename = "copyLoops", skip_serializing_if = "Option::is_none")]
    pub copy_loops: Option<Map<String, Value>>,
    /// The security context used for the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_context: Option<SecurityContextKind>,
    /// Aggregate child changes, including changes hidden by document outputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_changed: Option<bool>,
    /// The start time of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_datetime: Option<String>,
    /// Version of DSC
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Information about what-if operations performed during this execution, if any
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what_if: Option<Value>,
}

impl ExecutionInformation {
    #[must_use]
    pub fn new() -> Self {
        Self {
            duration: None,
            end_datetime: None,
            execution_type: None,
            operation: None,
            restart_required: None,
            copy_loops: None,
            state_changed: None,
            security_context: None,
            start_datetime: None,
            version: None,
            what_if: None,
        }
    }

    pub fn new_with_duration(start: &OffsetDateTime, end: &OffsetDateTime) -> Self {
        Self {
            duration: Some(format_duration(*end - *start)),
            ..Self::new()
        }
    }
}

// Execution metadata uses ISO 8601 durations, not time::Duration's human-readable Display.
pub(super) fn format_duration(duration: Duration) -> String {
    if duration.is_zero() {
        return "P0D".to_string();
    }

    let sign = if duration.is_negative() { "-" } else { "" };
    let seconds = duration.whole_seconds().unsigned_abs();
    let nanos = duration.subsec_nanoseconds().unsigned_abs();
    if nanos == 0 {
        format!("{sign}PT{seconds}S")
    } else {
        let fraction = format!("{nanos:09}");
        format!("{sign}PT{seconds}.{}S", fraction.trim_end_matches('0'))
    }
}

#[cfg(test)]
mod duration_tests {
    use super::{ExecutionInformation, MicrosoftDscMetadata};
    use test_case::test_case;
    use time::{Duration, macros::datetime};

    #[test_case(Duration::ZERO, "P0D"; "zero")]
    #[test_case(Duration::seconds(2), "PT2S"; "whole seconds")]
    #[test_case(Duration::nanoseconds(1), "PT0.000000001S"; "nanoseconds")]
    #[test_case(Duration::milliseconds(1250), "PT1.25S"; "fractional seconds")]
    #[test_case(Duration::days(1), "PT86400S"; "long duration")]
    #[test_case(Duration::milliseconds(-1250), "-PT1.25S"; "negative duration")]
    #[test_case(Duration::nanoseconds(-1), "-PT0.000000001S"; "negative subsecond")]
    fn metadata_duration(duration: Duration, expected: &str) {
        let start = datetime!(2026-02-03 04:05:06 UTC);
        let end = start + duration;
        assert_eq!(
            ExecutionInformation::new_with_duration(&start, &end).duration.as_deref(),
            Some(expected),
        );
        assert_eq!(
            MicrosoftDscMetadata::new_with_duration(&start, &end).duration.as_deref(),
            Some(expected),
        );
    }

    #[test]
    fn duration_compares_instants_with_different_offsets() {
        let start = datetime!(2026-02-03 04:05:06 +02:00);
        let end = datetime!(2026-02-03 03:05:07 +01:00);
        assert_eq!(
            ExecutionInformation::new_with_duration(&start, &end).duration.as_deref(),
            Some("PT1S"),
        );
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = ConfigDirective::transform_export_schema_uris,
    transform = ConfigDirective::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "directive", folder_path = "config")]
pub struct ConfigDirective {
    /// Allow persistent resource processes for this document and nested runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reuse_resources: Option<bool>,
    /// Indicates if resources are discovered pre-deployment or during deployment
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_discovery: Option<ResourceDiscoveryMode>,
    /// The required security context of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_context: Option<SecurityContextKind>,
    /// Required version of DSC
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<SemanticVersionReq>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(
    transform = ResourceDirective::transform_export_schema_uris,
    transform = ResourceDirective::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "directive", folder_path = "resource")]
pub struct ResourceDirective {
    /// Allow persistent resource processes for this instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reuse_resource: Option<bool>,
    /// Specify specific adapter type used for implicit operations
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_adapter: Option<FullyQualifiedTypeName>,
    /// The required security context of the configuration operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_context: Option<SecurityContextKind>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = Metadata::transform_export_schema_uris,
    transform = Metadata::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "document.metadata", folder_path = "config")]
pub struct Metadata {
    #[serde(rename = "Microsoft.DSC", skip_serializing_if = "Option::is_none")]
    pub microsoft: Option<MicrosoftDscMetadata>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = UserFunction::transform_export_schema_uris,
    transform = UserFunction::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "document.function", folder_path = "config")]
pub struct UserFunction {
    pub namespace: String,
    pub members: HashMap<String, UserFunctionDefinition>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = UserFunctionDefinition::transform_export_schema_uris,
    transform = UserFunctionDefinition::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "definition", folder_path = "definitions/functions/user")]
pub struct UserFunctionDefinition {
    pub parameters: Option<Vec<UserFunctionParameter>>,
    pub output: UserFunctionOutput,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = UserFunctionParameter::transform_export_schema_uris,
    transform = UserFunctionParameter::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "parameter", folder_path = "definitions/functions/user")]
pub struct UserFunctionParameter {
    pub name: String,
    pub r#type: DataType,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = UserFunctionOutput::transform_export_schema_uris,
    transform = UserFunctionOutput::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "output", folder_path = "definitions/functions/user")]
pub struct UserFunctionOutput {
    pub r#type: DataType,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline)]
pub enum ValueOrCopy {
    Value(String),
    Copy(Copy),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    transform = Output::transform_export_schema_uris,
    transform = Output::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "document.output", folder_path = "config")]
pub struct Output {
    pub condition: Option<String>,
    pub r#type: DataType,
    #[serde(flatten)]
    pub value_or_copy: ValueOrCopy,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(
    transform = Configuration::transform_export_schema_uris,
    transform = Configuration::transform_schema_docs
)]
#[dsc_repo_schema(
    base_name = "document",
    folder_path = "config",
    should_bundle = true,
    schema_field(
        name = schema,
        title = t!("configure.config_doc.configurationDocumentSchemaTitle"),
        description = t!("configure.config_doc.configurationDocumentSchemaDescription"),
    )
)]
pub struct Configuration {
    #[serde(rename = "$schema")]
    #[schemars(schema_with = "Configuration::recognized_schema_uris_subschema")]
    pub schema: String,
    pub content_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directives: Option<ConfigDirective>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_information: Option<ExecutionInformation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions: Option<Vec<UserFunction>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<HashMap<String, Output>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<HashMap<String, Parameter>>,
    pub resources: Vec<Resource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    transform = Parameter::transform_export_schema_uris,
    transform = Parameter::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "document.parameter", folder_path = "config")]
pub struct Parameter {
    #[serde(rename = "type")]
    pub parameter_type: DataType,
    #[serde(rename = "defaultValue", skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(rename = "allowedValues", skip_serializing_if = "Option::is_none")]
    pub allowed_values: Option<Vec<Value>>,
    #[serde(rename = "minValue", skip_serializing_if = "Option::is_none")]
    pub min_value: Option<i64>,
    #[serde(rename = "maxValue", skip_serializing_if = "Option::is_none")]
    pub max_value: Option<i64>,
    #[serde(rename = "minLength", skip_serializing_if = "Option::is_none")]
    pub min_length: Option<i64>,
    #[serde(rename = "maxLength", skip_serializing_if = "Option::is_none")]
    pub max_length: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[schemars(
    transform = idiomaticize_string_enum,
    transform = DataType::transform_export_schema_uris,
    transform = DataType::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "dataTypes", folder_path = "definitions/parameters")]
pub enum DataType {
    #[serde(rename = "string")]
    String,
    #[serde(rename = "secureString")]
    SecureString,
    #[serde(rename = "int")]
    Int,
    #[serde(rename = "bool")]
    Bool,
    #[serde(rename = "object")]
    Object,
    #[serde(rename = "secureObject")]
    SecureObject,
    #[serde(rename = "array")]
    Array,
}

impl Display for DataType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let type_str = match self {
            DataType::String => "string",
            DataType::SecureString => "secureString",
            DataType::Int => "int",
            DataType::Bool => "bool",
            DataType::Object => "object",
            DataType::SecureObject => "secureObject",
            DataType::Array => "array",
        };
        write!(f, "{type_str}")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[schemars(transform = idiomaticize_string_enum)]
#[schemars(inline)]
pub enum CopyMode {
    #[serde(rename = "serial")]
    Serial,
    #[serde(rename = "parallel")]
    Parallel,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
pub enum IntOrExpression {
    Int(i64),
    Expression(String),
}

impl Display for IntOrExpression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IntOrExpression::Int(i) => write!(f, "{i}"),
            IntOrExpression::Expression(s) => write!(f, "{s}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct Copy {
    pub name: String,
    pub count: IntOrExpression,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<CopyMode>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "batchSize")]
    pub batch_size: Option<IntOrExpression>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(
    transform = Resource::transform_export_schema_uris,
    transform = Resource::transform_schema_docs
)]
#[dsc_repo_schema(base_name = "document.resource", folder_path = "config")]
pub struct Resource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The fully qualified name of the resource type
    #[serde(rename = "type")]
    pub resource_type: FullyQualifiedTypeName,
    #[serde(skip_serializing_if = "Option::is_none", alias = "apiVersion")]
    pub require_version: Option<ResourceVersionReq>,
    /// A friendly name for the resource instance
    #[serde(default)]
    pub name: String, // friendly unique instance name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directives: Option<ResourceDirective>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_information: Option<ExecutionInformation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^\[resourceId\(\s*'[a-zA-Z0-9\.]+/[a-zA-Z0-9]+'\s*,\s*'[a-zA-Z0-9 ]+'\s*\)]$"))]
    pub depends_on: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<Copy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Vec<Resource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self::new()
    }
}

impl Configuration {
    #[must_use]
    pub fn new() -> Self {
        Self {
            schema: Self::default_schema_id_uri(),
            content_version: Some("1.0.0".to_string()),
            directives: None,
            execution_information: None,
            metadata: None,
            parameters: None,
            resources: Vec::new(),
            functions: None,
            variables: None,
            outputs: None,
        }
    }
}

impl Resource {
    #[must_use]
    pub fn new() -> Self {
        Self {
            resource_type: FullyQualifiedTypeName::default(),
            name: String::new(),
            depends_on: None,
            directives: None,
            execution_information: None,
            properties: None,
            metadata: None,
            condition: None,
            copy: None,
            resources: None,
            require_version: None,
        }
    }
}

impl Default for Resource {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod test {
    use crate::schemas::dsc_repo::{DscRepoSchema, UnrecognizedSchemaUriError};

    use crate::configure::config_doc::Configuration;

    #[test]
    fn test_validate_schema_uri_with_invalid_uri() {
        let invalid_uri = "https://invalid.schema.uri".to_string();

        let manifest = Configuration{
            schema: invalid_uri.clone(),
            ..Default::default()
        };

        let ref result = manifest.validate_schema_uri();

        assert!(result.as_ref().is_err());

        match result.as_ref().unwrap_err() {
            UnrecognizedSchemaUriError(actual, recognized) => {
                assert_eq!(actual, &invalid_uri);
                assert_eq!(recognized, &Configuration::recognized_schema_uris())
            },
        }
    }

    #[test]
    fn test_validate_schema_uri_with_valid_uri() {
        let manifest = Configuration{
            schema: Configuration::default_schema_id_uri(),
            ..Default::default()
        };

        let result = manifest.validate_schema_uri();

        assert!(result.is_ok());
    }

    #[test]
    fn test_invalid_resource_field_in_array() {
        let config_json = r#"{
            "resources": [
                {
                    "invalidField": "someValue"
                }
            ]
        }"#;

        let result: Result<Configuration, _> = serde_json::from_str(config_json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.starts_with("unknown field `invalidField`, expected one of `condition`, `type`,"));
    }

    #[test]
    fn test_invalid_resource_type_in_array() {
        let config_json = r#"{
            "resources": [
                "invalidType"
            ]
        }"#;

        let result: Result<Configuration, _> = serde_json::from_str(config_json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("expected struct Resource"));
    }

    #[test]
    fn test_resources_as_array() {
        let config_json = r#"{
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
            "resources": [
                {
                    "type": "Microsoft.DSC.Debug/Echo",
                    "name": "echoResource",
                    "requireVersion": "=1.0.0"
                },
                {
                    "type": "Test/Export",
                    "name": "exportResource",
                    "requireVersion": "=0.1.0"
                }
            ]
        }"#;

        let config: Configuration = serde_json::from_str(config_json).unwrap();

        assert_eq!(config.resources.len(), 2);
        assert_eq!(config.resources[0].name, "echoResource");
        assert_eq!(config.resources[0].resource_type, "Microsoft.DSC.Debug/Echo");
        assert_eq!(config.resources[0].require_version.as_ref().map(|r| r.to_string()), Some("=1.0.0".to_string()));

        assert_eq!(config.resources[1].name, "exportResource");
        assert_eq!(config.resources[1].resource_type, "Test/Export");
        assert_eq!(config.resources[1].require_version.as_ref().map(|r| r.to_string()), Some("=0.1.0".to_string()));
    }

}
