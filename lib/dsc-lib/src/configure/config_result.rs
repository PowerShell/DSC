// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::resources::invoke_result::{GetResult, SetResult, TestResult};
use crate::configure::config_doc::{Configuration, ExecutionInformation, Metadata};
use crate::schemas::{dsc_repo::DscRepoSchema, transforms::idiomaticize_string_enum};
use crate::types::FullyQualifiedTypeName;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(inline, transform = idiomaticize_string_enum)]
pub enum MessageLevel {
    Error,
    Warning,
    Information,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "message", folder_path = "definitions")]
#[schemars(
    transform = ResourceMessage::transform_export_schema_uris,
    transform = ResourceMessage::transform_schema_docs
)]
pub struct ResourceMessage {
    pub name: String,
    #[serde(rename="type")]
    pub resource_type: FullyQualifiedTypeName,
    pub message: String,
    pub level: MessageLevel,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "get.full", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceGetResult::transform_export_schema_uris,
    transform = ResourceGetResult::transform_schema_docs
)]
pub struct ResourceGetResult {
    #[serde(rename = "executionInformation", skip_serializing_if = "Option::is_none")]
    pub execution_information: Option<ExecutionInformation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
    pub name: String,
    #[serde(rename="type")]
    pub resource_type: FullyQualifiedTypeName,
    pub result: GetResult,
}

impl From<ResourceTestResult> for ResourceGetResult {
    fn from(test_result: ResourceTestResult) -> Self {
        Self {
            execution_information: None,
            metadata: None,
            name: test_result.name,
            resource_type: test_result.resource_type,
            result: test_result.result.into(),
        }
    }
}

impl From<ResourceSetResult> for ResourceGetResult {
    /// Convert to the state before the set.
    fn from(set_result: ResourceSetResult) -> Self {
        // The get of an importer returns a group, while its set returns the nested results as its state
        let result = match (set_result.is_importer_result(), set_result.result) {
            (true, SetResult::Resource(response)) => match serde_json::from_value(response.before_state.clone()) {
                Ok(group) => GetResult::Group(group),
                Err(_) => SetResult::Resource(response).into(),
            },
            (_, result) => result.into(),
        };
        Self {
            execution_information: None,
            metadata: None,
            name: set_result.name,
            resource_type: set_result.resource_type,
            result,
        }
    }
}

impl ResourceSetResult {
    /// Check whether the result is from an importer resource, like `Microsoft.DSC/Include`.
    ///
    /// The result doesn't have the kind of the resource. An importer returns a list of nested results
    /// as its state, but any resource or action can return an array. DSC only sets
    /// `executionInformation.stateChanged` for configuration and importer resources, and the state of a
    /// configuration resource is an object.
    fn is_importer_result(&self) -> bool {
        self.execution_information.as_ref().is_some_and(|info| info.state_changed.is_some())
            && matches!(&self.result, SetResult::Resource(response) if response.after_state.is_array())
    }

    /// Get the results of the resources that an importer resource included.
    ///
    /// # Returns
    ///
    /// `None` if the result isn't from an importer resource.
    #[must_use]
    pub fn included_results(&self) -> Option<Vec<ResourceSetResult>> {
        let SetResult::Resource(response) = &self.result else {
            return None;
        };
        if !self.is_importer_result() {
            return None;
        }
        serde_json::from_value(response.after_state.clone()).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "get", folder_path = "outputs/config")]
#[schemars(
    transform = ConfigurationGetResult::transform_export_schema_uris,
    transform = ConfigurationGetResult::transform_schema_docs
)]
pub struct ConfigurationGetResult {
    pub execution_information: Option<ExecutionInformation>,
    pub metadata: Option<Metadata>,
    pub results: Vec<ResourceGetResult>,
    pub messages: Vec<ResourceMessage>,
    pub had_errors: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Map<String, Value>>,
}

impl ConfigurationGetResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            execution_information: None,
            metadata: None,
            results: Vec::new(),
            messages: Vec::new(),
            had_errors: false,
            outputs: None,
        }
    }
}

impl Default for ConfigurationGetResult {
    fn default() -> Self {
        Self::new()
    }
}

impl From<ConfigurationTestResult> for ConfigurationGetResult {
    fn from(test_result: ConfigurationTestResult) -> Self {
        let mut results = Vec::<ResourceGetResult>::new();
        for result in test_result.results {
            results.push(result.into());
        }
        Self {
            execution_information: None,
            metadata: None,
            results,
            messages: test_result.messages,
            had_errors: test_result.had_errors,
            outputs: test_result.outputs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "set.full", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceSetResult::transform_export_schema_uris,
    transform = ResourceSetResult::transform_schema_docs
)]
pub struct ResourceSetResult {
    #[serde(rename = "executionInformation", skip_serializing_if = "Option::is_none")]
    pub execution_information: Option<ExecutionInformation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
    pub name: String,
    #[serde(rename="type")]
    pub resource_type: FullyQualifiedTypeName,
    pub result: SetResult,
}

impl From<ResourceTestResult> for ResourceSetResult {
    fn from(test_result: ResourceTestResult) -> Self {
        Self {
            execution_information: test_result.execution_information,
            metadata: test_result.metadata,
            name: test_result.name,
            resource_type: test_result.resource_type,
            result: test_result.result.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct GroupResourceSetResult {
    pub results: Vec<ResourceSetResult>,
}

impl GroupResourceSetResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            results: Vec::new(),
        }
    }
}

impl Default for GroupResourceSetResult {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "set", folder_path = "outputs/config")]
#[schemars(
    transform = ConfigurationSetResult::transform_export_schema_uris,
    transform = ConfigurationSetResult::transform_schema_docs
)]
pub struct ConfigurationSetResult {
    pub execution_information: Option<ExecutionInformation>,
    pub metadata: Option<Metadata>,
    pub results: Vec<ResourceSetResult>,
    pub messages: Vec<ResourceMessage>,
    pub had_errors: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Map<String, Value>>,
}

impl ConfigurationSetResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            execution_information: None,
            metadata: None,
            results: Vec::new(),
            messages: Vec::new(),
            had_errors: false,
            outputs: None,
        }
    }
}

impl Default for ConfigurationSetResult {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "test.full", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceTestResult::transform_export_schema_uris,
    transform = ResourceTestResult::transform_schema_docs
)]
pub struct ResourceTestResult {
    #[serde(rename = "executionInformation", skip_serializing_if = "Option::is_none")]
    pub execution_information: Option<ExecutionInformation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
    pub name: String,
    #[serde(rename="type")]
    pub resource_type: FullyQualifiedTypeName,
    pub result: TestResult,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct GroupResourceTestResult {
    pub results: Vec<ResourceTestResult>,
}

impl GroupResourceTestResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            results: Vec::new(),
        }
    }
}

impl Default for GroupResourceTestResult {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "test", folder_path = "outputs/config")]
#[schemars(
    transform = ConfigurationTestResult::transform_export_schema_uris,
    transform = ConfigurationTestResult::transform_schema_docs
)]
pub struct ConfigurationTestResult {
    pub execution_information: Option<ExecutionInformation>,
    pub metadata: Option<Metadata>,
    pub results: Vec<ResourceTestResult>,
    pub messages: Vec<ResourceMessage>,
    pub had_errors: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Map<String, Value>>,
}

impl ConfigurationTestResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            execution_information: None,
            metadata: None,
            results: Vec::new(),
            messages: Vec::new(),
            had_errors: false,
            outputs: None,
        }
    }
}

impl Default for ConfigurationTestResult {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[dsc_repo_schema(base_name = "export", folder_path = "outputs/config")]
#[schemars(
    transform = ConfigurationExportResult::transform_export_schema_uris,
    transform = ConfigurationExportResult::transform_schema_docs
)]
pub struct ConfigurationExportResult {
    pub execution_information: Option<ExecutionInformation>,
    pub metadata: Option<Metadata>,
    pub result: Option<Configuration>,
    pub messages: Vec<ResourceMessage>,
    pub had_errors: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Map<String, Value>>,
}

impl ConfigurationExportResult {
    #[must_use]
    pub fn new() -> Self {
        Self {
            execution_information: None,
            metadata: None,
            result: None,
            messages: Vec::new(),
            had_errors: false,
            outputs: None,
        }
    }
}

impl Default for ConfigurationExportResult {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_resource_pretest_group_conversion_preserves_restart_metadata() {
        let restarts = json!([{"system": "pretest"}]);
        let mut result = json!({
            "name": "leaf",
            "type": "Test/RestartRequired",
            "executionInformation": {"restartRequired": restarts},
            "metadata": {"Microsoft.DSC": {"restartRequired": restarts}},
            "result": {
                "desiredState": {},
                "actualState": {},
                "inDesiredState": true,
                "differingProperties": [],
            },
        });
        for name in ["inner", "outer"] {
            result = json!({
                "name": name,
                "type": "Test/Group",
                "executionInformation": {"restartRequired": restarts},
                "metadata": {"Microsoft.DSC": {"restartRequired": restarts}},
                "result": [result],
            });
        }
        let original: ResourceTestResult = serde_json::from_value(result).unwrap();
        let mut converted: ResourceSetResult = original.into();
        loop {
            let information = serde_json::to_value(&converted.execution_information).unwrap();
            let metadata = serde_json::to_value(&converted.metadata).unwrap();
            assert_eq!(information["restartRequired"], restarts);
            assert_eq!(metadata["Microsoft.DSC"]["restartRequired"], restarts);
            match converted.result {
                SetResult::Group(mut children) => converted = children.remove(0),
                SetResult::Resource(response) => {
                    assert!(response.changed_properties.is_none());
                    break;
                },
            }
        }
    }
}
