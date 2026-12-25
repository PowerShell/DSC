// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::dism::DismSession;
use crate::feature_on_demand::{self, types::FeatureOnDemandList};
use crate::optional_feature::{self, types::OptionalFeatureList};
use crate::windows_feature::{self, types::WindowsFeatureList};

#[derive(Clone, Copy, Debug, PartialEq)]
enum ResourceKind {
    OptionalFeature,
    FeatureOnDemand,
    WindowsFeature,
}

impl ResourceKind {
    fn from_type_name(type_name: &str) -> Option<Self> {
        // DSC resource type names are case-insensitive.
        match type_name.to_ascii_lowercase().as_str() {
            "microsoft.windows/optionalfeaturelist" => Some(Self::OptionalFeature),
            "microsoft.windows/featureondemandlist" => Some(Self::FeatureOnDemand),
            "microsoft.windows/windowsfeaturelist" => Some(Self::WindowsFeature),
            _ => None,
        }
    }

    fn list_property(self) -> &'static str {
        match self {
            Self::FeatureOnDemand => "capabilities",
            Self::OptionalFeature | Self::WindowsFeature => "features",
        }
    }

    fn name_property(self) -> &'static str {
        match self {
            Self::FeatureOnDemand => "identity",
            Self::OptionalFeature | Self::WindowsFeature => "featureName",
        }
    }

    fn set_states(self) -> &'static [&'static str] {
        match self {
            Self::FeatureOnDemand => &["Installed", "NotPresent"],
            Self::OptionalFeature | Self::WindowsFeature => &["Installed", "NotPresent", "Removed"],
        }
    }

    /// Rejects incomplete get/set entries before any entry is applied.
    fn validate_entries(self, entries: &[Value], operation: Operation) -> Result<(), RpcError> {
        let fod = self == Self::FeatureOnDemand;
        let set = operation == Operation::Set;
        for entry in entries {
            if !entry[self.name_property()].is_string() {
                let message = match (fod, set) {
                    (true, true) => t!("fod_set.identityRequired"),
                    (true, false) => t!("fod_get.identityRequired"),
                    (false, true) => t!("set.featureNameRequired"),
                    (false, false) => t!("get.featureNameRequired"),
                };
                return Err(RpcError::invalid_params(message));
            }
            if !set {
                continue;
            }
            let Some(state) = entry["state"].as_str() else {
                let key = if fod {
                    "fod_set.stateRequired"
                } else {
                    "set.stateRequired"
                };
                return Err(RpcError::invalid_params(t!(key)));
            };
            if !self.set_states().contains(&state) {
                let message = if fod {
                    t!("fod_set.unsupportedDesiredState", state = state)
                } else {
                    t!("set.unsupportedDesiredState", state = state)
                };
                return Err(RpcError::invalid_params(message));
            }
        }
        Ok(())
    }

    fn validate(self, properties: &Value) -> Result<(), RpcError> {
        fn parse<T: DeserializeOwned>(properties: &Value) -> Result<(), RpcError> {
            T::deserialize(properties)
                .map(|_| ())
                .map_err(RpcError::invalid_params)
        }
        match self {
            Self::OptionalFeature => parse::<OptionalFeatureList>(properties),
            Self::FeatureOnDemand => parse::<FeatureOnDemandList>(properties),
            Self::WindowsFeature => parse::<WindowsFeatureList>(properties),
        }
    }
}

/// Runs DISM resource operations for JSON-RPC requests, reusing one DISM session.
#[derive(Default)]
pub struct Invoker {
    session: DismSession,
}

impl Invoker {
    pub fn invoke(&mut self, params: InvokeParams) -> Result<Value, RpcError> {
        let kind = ResourceKind::from_type_name(&params.resource_type).ok_or_else(|| {
            RpcError::invalid_params(t!(
                "jsonrpc.unsupportedResource",
                resource = params.resource_type
            ))
        })?;
        let operation = params.operation;
        if !matches!(
            operation,
            Operation::Get | Operation::Set | Operation::Export
        ) {
            return Err(RpcError::invalid_params(t!(
                "jsonrpc.unsupportedOperation",
                operation = operation.as_str()
            )));
        }
        let what_if = params.execution_type == ExecutionType::WhatIf;
        if what_if && !(operation == Operation::Set && kind == ResourceKind::WindowsFeature) {
            return Err(RpcError::invalid_params(t!(
                "jsonrpc.unsupportedWhatIf",
                resource = params.resource_type,
                operation = operation.as_str()
            )));
        }

        let input = match params.properties.map(Value::Object) {
            Some(properties) => {
                kind.validate(&properties)?;
                if operation != Operation::Export {
                    let entries = properties[kind.list_property()]
                        .as_array()
                        .filter(|entries| !entries.is_empty())
                        .ok_or_else(|| {
                            RpcError::invalid_params(t!(
                                "jsonrpc.emptyList",
                                property = kind.list_property(),
                                operation = operation.as_str()
                            ))
                        })?;
                    kind.validate_entries(entries, operation)?;
                }
                properties.to_string()
            }
            None if operation == Operation::Export => String::new(),
            None => return Err(RpcError::invalid_params(t!("jsonrpc.invalidParams"))),
        };

        let session = &mut self.session;
        let output = match (kind, operation) {
            (ResourceKind::OptionalFeature, Operation::Get) => {
                optional_feature::handle_get(session, &input)
            }
            (ResourceKind::OptionalFeature, Operation::Set) => {
                optional_feature::handle_set(session, &input)
            }
            (ResourceKind::OptionalFeature, _) => optional_feature::handle_export(session, &input),
            (ResourceKind::FeatureOnDemand, Operation::Get) => {
                feature_on_demand::handle_get(session, &input)
            }
            (ResourceKind::FeatureOnDemand, Operation::Set) => {
                feature_on_demand::handle_set(session, &input)
            }
            (ResourceKind::FeatureOnDemand, _) => feature_on_demand::handle_export(session, &input),
            (ResourceKind::WindowsFeature, Operation::Get) => {
                windows_feature::handle_get(session, &input)
            }
            (ResourceKind::WindowsFeature, Operation::Set) => {
                windows_feature::handle_set(session, &input, what_if)
            }
            (ResourceKind::WindowsFeature, _) => windows_feature::handle_export(session, &input),
        }
        .map_err(RpcError::resource)?;

        let result: Value = serde_json::from_str(&output).map_err(RpcError::internal)?;
        // Export returns the list resource as a single exported instance.
        Ok(if operation == Operation::Export {
            Value::Array(vec![result])
        } else {
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn invoke(params: Value) -> Option<i32> {
        // Envelope errors are rejected by dsc_lib_jsonrpc::serve before the handler runs.
        match serde_json::from_value::<InvokeParams>(params) {
            Ok(params) => Invoker::default().invoke(params).err().map(|err| err.code),
            Err(_) => Some(-32602),
        }
    }

    #[test]
    fn matches_resource_types_case_insensitively() {
        for (type_name, kind) in [
            (
                "microsoft.windows/optionalfeaturelist",
                ResourceKind::OptionalFeature,
            ),
            (
                "MICROSOFT.WINDOWS/FEATUREONDEMANDLIST",
                ResourceKind::FeatureOnDemand,
            ),
            (
                "Microsoft.Windows/WindowsFeatureList",
                ResourceKind::WindowsFeature,
            ),
        ] {
            assert_eq!(
                ResourceKind::from_type_name(type_name),
                Some(kind),
                "{type_name}"
            );
        }
        assert_eq!(
            ResourceKind::from_type_name("Microsoft.Windows/Registry"),
            None
        );
    }

    #[test]
    fn rejects_invalid_invocations_before_opening_dism() {
        let valid = json!({"operation": "get", "executionType": "actual",
            "resourceType": "Microsoft.Windows/OptionalFeatureList",
            "properties": {"features": [{"featureName": "TelnetClient"}]}});
        for (field, value) in [
            ("operation", json!("test")),
            ("operation", json!("delete")),
            ("executionType", json!("whatIf")),
            ("executionType", json!("invalid")),
            ("resourceType", json!("Microsoft.Windows/Registry")),
            ("properties", Value::Null),
            ("properties", json!([])),
            ("properties", json!({})),
            ("properties", json!({"features": []})),
            ("properties", json!({"features": {}})),
            ("properties", json!({"features": [{}]})),
        ] {
            let mut params = valid.clone();
            params[field] = value;
            assert_eq!(invoke(params), Some(-32602), "{field}");
        }
    }

    #[test]
    fn rejects_invalid_properties_for_each_resource_type() {
        for (resource_type, properties) in [
            (
                "Microsoft.Windows/FeatureOnDemandList",
                json!({"capabilities": []}),
            ),
            (
                "Microsoft.Windows/FeatureOnDemandList",
                json!({"features": [{"identity": "x"}]}),
            ),
            (
                "Microsoft.Windows/WindowsFeatureList",
                json!({"features": [{"unknown": true}]}),
            ),
            (
                "Microsoft.Windows/WindowsFeatureList",
                json!({"features": [
                {"featureName": "A", "state": "Installed"}, {"featureName": "B"}]}),
            ),
            (
                "Microsoft.Windows/OptionalFeatureList",
                json!({"features": [
                {"featureName": "A", "state": "Installed"}, {"featureName": "B", "state": "Staged"}]}),
            ),
            (
                "Microsoft.Windows/FeatureOnDemandList",
                json!({"capabilities": [
                {"identity": "A", "state": "Removed"}]}),
            ),
            (
                "Microsoft.Windows/FeatureOnDemandList",
                json!({"capabilities": [{"state": "Installed"}]}),
            ),
        ] {
            let params = json!({"operation": "set", "executionType": "actual",
                "resourceType": resource_type, "properties": properties});
            assert_eq!(invoke(params), Some(-32602), "{resource_type}");
        }
    }

    #[test]
    fn what_if_is_limited_to_windows_feature_set() {
        for (operation, resource_type) in [
            ("get", "Microsoft.Windows/WindowsFeatureList"),
            ("export", "Microsoft.Windows/WindowsFeatureList"),
            ("set", "Microsoft.Windows/FeatureOnDemandList"),
        ] {
            let params = json!({"operation": operation, "executionType": "whatIf",
                "resourceType": resource_type});
            assert_eq!(invoke(params), Some(-32602), "{operation} {resource_type}");
        }
    }
}
