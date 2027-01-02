// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use crate::configure::config_result::{ResourceGetResult, ResourceSetResult, ResourceTestResult};
use crate::dscresources::dscresource::redact;
use crate::schemas::dsc_repo::DscRepoSchema;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(untagged)]
#[dsc_repo_schema(base_name = "get", folder_path = "outputs/resource")]
#[schemars(
    transform = GetResult::transform_export_schema_uris,
    transform = GetResult::transform_schema_docs
)]
pub enum GetResult {
    Resource(ResourceGetResponse),
    Group(Vec<ResourceGetResult>),
}

impl From<TestResult> for GetResult {
    fn from(value: TestResult) -> Self {
        match value {
            TestResult::Group(group) => {
                let mut results = Vec::<ResourceGetResult>::new();
                for result in group {
                    results.push(result.into());
                }
                GetResult::Group(results)
            },
            TestResult::Resource(resource) => {
                GetResult::Resource(ResourceGetResponse {
                    actual_state: resource.actual_state
                })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "get.simple", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceGetResponse::transform_export_schema_uris,
    transform = ResourceGetResponse::transform_schema_docs
)]
pub struct ResourceGetResponse {
    /// The state of the resource as it was returned by the Get method.
    #[serde(rename = "actualState")]
    pub actual_state: Value,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(untagged)]
#[dsc_repo_schema(base_name = "set", folder_path = "outputs/resource")]
#[schemars(
    transform = SetResult::transform_export_schema_uris,
    transform = SetResult::transform_schema_docs
)]
pub enum SetResult {
    Resource(ResourceSetResponse),
    Group(Vec<ResourceSetResult>),
}

impl From<TestResult> for SetResult {
    fn from(value: TestResult) -> Self {
        match value {
            TestResult::Group(group) => {
                let mut results = Vec::<ResourceSetResult>::new();
                for result in group {
                    results.push(result.into());
                }
                SetResult::Group(results)
            },
            TestResult::Resource(mut resource) => {
                if let Some(actual) = resource.actual_state.as_object_mut() {
                    actual.remove("_inDesiredState");
                }
                SetResult::Resource(ResourceSetResponse {
                    before_state: resource.actual_state,
                    after_state: resource.desired_state,
                    changed_properties: if resource.diff_properties.is_empty() { None } else { Some(resource.diff_properties) },
                })
            }
        }
    }
}

impl SetResult {
    /// Convert the test that simulated a delete to the result of the set that it stands for.
    ///
    /// An instance that is already in the desired state keeps its observed state and reports no
    /// changed properties, like a set that its pretest skips.
    #[must_use]
    pub fn from_simulated_delete(test_result: TestResult) -> Self {
        let in_desired_state = get_in_desired_state(&test_result);
        let mut result: Self = test_result.into();
        if in_desired_state {
            result.preserve_noop_state();
        }
        result
    }

    /// Keep observed properties when a compliant pretest skips the actual set operation.
    pub(crate) fn preserve_noop_state(&mut self) {
        match self {
            Self::Resource(result) => {
                if let Some(before) = result.before_state.as_object_mut() {
                    before.remove("_inDesiredState");
                }
                result.after_state.clone_from(&result.before_state);
                result.before_state = redact(&result.before_state);
                result.changed_properties = None;
            },
            Self::Group(children) => children.iter_mut().for_each(|child| child.result.preserve_noop_state()),
        }
    }

    #[must_use]
    pub fn is_changed(&self) -> bool {
        match self {
            SetResult::Resource(resource_set_result) => {
                if let Some(changed_properties) = &resource_set_result.changed_properties {
                    !changed_properties.is_empty()
                } else {
                    false
                }
            },
            SetResult::Group(group_set_result) => {
                for result in group_set_result {
                    if result.execution_information.as_ref().and_then(|info| info.state_changed)
                        .unwrap_or_else(|| result.result.is_changed()) {
                        return true;
                    }
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "set.simple", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceSetResponse::transform_export_schema_uris,
    transform = ResourceSetResponse::transform_schema_docs
)]
pub struct ResourceSetResponse {
    /// The state of the resource as it was before the Set method was called.
    #[serde(rename = "beforeState")]
    pub before_state: Value,
    /// The state of the resource as it was after the Set method was called.
    #[serde(rename = "afterState")]
    pub after_state: Value,
    /// The properties that were changed by the Set method from the before state.
    #[serde(rename = "changedProperties")]
    pub changed_properties: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(untagged)]
#[dsc_repo_schema(base_name = "test", folder_path = "outputs/resource")]
#[schemars(
    transform = TestResult::transform_export_schema_uris,
    transform = TestResult::transform_schema_docs
)]
pub enum TestResult {
    Resource(ResourceTestResponse),
    Group(Vec<ResourceTestResult>),
}

#[must_use]
pub fn get_in_desired_state(test_result: &TestResult) -> bool {
    match test_result {
        TestResult::Resource(resource_test_result) => {
            resource_test_result.in_desired_state
        },
        TestResult::Group(group_test_result) => {
            for result in group_test_result {
                if !get_in_desired_state(&(result.result)) {
                    return false;
                }
            }
            true
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "test.simple", folder_path = "outputs/resource")]
#[schemars(
    transform = ResourceTestResponse::transform_export_schema_uris,
    transform = ResourceTestResponse::transform_schema_docs
)]
pub struct ResourceTestResponse {
    /// The state of the resource as it was expected to be.
    #[serde(rename = "desiredState")]
    pub desired_state: Value,
    /// The state of the resource as it was returned by the Get method.
    #[serde(rename = "actualState")]
    pub actual_state: Value,
    /// Whether the resource was in the desired state.
    #[serde(rename = "inDesiredState")]
    pub in_desired_state: bool,
    /// The properties that were different from the expected state.
    #[serde(rename = "differingProperties")]
    pub diff_properties: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "validate", folder_path = "outputs/resource")]
#[schemars(
    transform = ValidateResult::transform_export_schema_uris,
    transform = ValidateResult::transform_schema_docs
)]
pub struct ValidateResult {
    /// Whether the supplied configuration is valid.
    pub valid: bool,
    /// Reason for the validation result.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "export", folder_path = "outputs/resource")]
#[schemars(
    transform = ExportResult::transform_export_schema_uris,
    transform = ExportResult::transform_schema_docs
)]
pub struct ExportResult {
    /// The state of the resource as it was returned by the Export method.
    #[serde(rename = "actualState")]
    pub actual_state: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[serde(deny_unknown_fields)]
#[dsc_repo_schema(base_name = "resolve", folder_path = "outputs/resource")]
#[schemars(
    transform = ResolveResult::transform_export_schema_uris,
    transform = ResolveResult::transform_schema_docs
)]
pub struct ResolveResult {
    /// The resolved configuration.
    pub configuration: Value,
    /// The optional resolved parameters.
    pub parameters: Option<HashMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[dsc_repo_schema(base_name = "delete", folder_path = "outputs/resource")]
#[schemars(
    transform = DeleteResult::transform_export_schema_uris,
    transform = DeleteResult::transform_schema_docs
)]
pub struct DeleteResult {
    /// The return from the resource by the Delete method with what-if simulation.
    #[serde(rename = "_metadata", skip_serializing_if = "Option::is_none")]
    pub metadata: Option<DeleteWhatIfResult>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema, DscRepoSchema)]
#[dsc_repo_schema(base_name = "delete.whatIf", folder_path = "outputs/resource")]
#[schemars(
    transform = DeleteWhatIfResult::transform_export_schema_uris,
    transform = DeleteWhatIfResult::transform_schema_docs
)]
#[serde(deny_unknown_fields)]
pub struct DeleteWhatIfResult {
    #[serde(rename = "whatIf", skip_serializing_if = "Option::is_none")]
    pub what_if: Option<Value>
}

pub enum DeleteResultKind {
    /// Synthetic what-if created from test operation
    SyntheticWhatIf(TestResult),
    /// Native what-if result from resource
    ResourceWhatIf(DeleteResult),
    /// Actual delete from resource has no output
    ResourceActual
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserve_noop_state_strips_in_desired_state_marker() {
        let mut result = SetResult::Resource(ResourceSetResponse {
            before_state: json!({ "value": "observed", "extra": "kept", "_inDesiredState": true }),
            after_state: json!({ "value": "desired" }),
            changed_properties: Some(vec!["value".to_string()]),
        });

        result.preserve_noop_state();

        let SetResult::Resource(response) = result else {
            panic!("expected Resource SetResult");
        };
        assert_eq!(response.before_state, json!({ "value": "observed", "extra": "kept" }));
        assert_eq!(response.after_state, json!({ "value": "observed", "extra": "kept" }));
        assert_eq!(response.changed_properties, None);
    }

    #[test]
    fn from_simulated_delete_keeps_observed_state_when_in_desired_state() {
        let result = SetResult::from_simulated_delete(TestResult::Resource(ResourceTestResponse {
            desired_state: json!({ "name": "a", "extra": "desired", "_exist": false }),
            actual_state: json!({ "name": "a", "_exist": false, "_inDesiredState": true }),
            in_desired_state: true,
            diff_properties: vec!["extra".to_string()],
        }));

        let SetResult::Resource(response) = result else {
            panic!("expected Resource SetResult");
        };
        assert_eq!(response.before_state, json!({ "name": "a", "_exist": false }));
        assert_eq!(response.after_state, json!({ "name": "a", "_exist": false }));
        assert_eq!(response.changed_properties, None);
    }

    #[test]
    fn from_simulated_delete_reports_the_removal_when_not_in_desired_state() {
        let result = SetResult::from_simulated_delete(TestResult::Resource(ResourceTestResponse {
            desired_state: json!({ "name": "a", "_exist": false }),
            actual_state: json!({ "name": "a", "_exist": true }),
            in_desired_state: false,
            diff_properties: vec!["_exist".to_string()],
        }));

        let SetResult::Resource(response) = result else {
            panic!("expected Resource SetResult");
        };
        assert_eq!(response.before_state, json!({ "name": "a", "_exist": true }));
        assert_eq!(response.after_state, json!({ "name": "a", "_exist": false }));
        assert_eq!(response.changed_properties, Some(vec!["_exist".to_string()]));
    }

    #[test]
    fn from_test_result_strips_in_desired_state_marker_for_noncompliant_preview() {
        let result: SetResult = TestResult::Resource(ResourceTestResponse {
            desired_state: json!({ "value": "desired" }),
            actual_state: json!({ "value": "observed", "_inDesiredState": false }),
            in_desired_state: false,
            diff_properties: vec!["value".to_string()],
        }).into();

        let SetResult::Resource(response) = result else {
            panic!("expected Resource SetResult");
        };
        assert_eq!(response.before_state, json!({ "value": "observed" }));
        assert_eq!(response.after_state, json!({ "value": "desired" }));
        assert_eq!(response.changed_properties, Some(vec!["value".to_string()]));
    }
}
