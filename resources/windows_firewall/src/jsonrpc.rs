// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};
use rust_i18n::t;
use serde_json::{Map, Value};

use crate::types::{FirewallError, FirewallRuleList};

const RESOURCE_TYPE: &str = "Microsoft.Windows/FirewallRuleList";

#[cfg(windows)]
use crate::firewall::{export_rules, get_rules, set_rules};

#[cfg(not(windows))]
fn get_rules(_: &FirewallRuleList) -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

#[cfg(not(windows))]
fn set_rules(_: &FirewallRuleList, _: bool) -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

#[cfg(not(windows))]
fn export_rules() -> Result<FirewallRuleList, FirewallError> {
    Err(t!("main.windowsOnly").to_string().into())
}

fn parse_rules(properties: Option<Map<String, Value>>) -> Result<FirewallRuleList, RpcError> {
    let properties = properties
        .ok_or_else(|| RpcError::invalid_params(t!("jsonrpc.missingProperties")))?;
    let rules: FirewallRuleList = serde_json::from_value(Value::Object(properties)).map_err(RpcError::invalid_params)?;
    // Reject invalid rules before touching the firewall so a set can't partially apply.
    if rules.rules.iter().any(|rule| rule.selector_name().is_none()) {
        return Err(RpcError::invalid_params(t!("jsonrpc.ruleNameRequired")));
    }
    if let Some(protocol) = rules.rules.iter().filter_map(|rule| rule.protocol).find(|protocol| !(0..=256).contains(protocol)) {
        return Err(RpcError::invalid_params(t!("firewall.invalidProtocol", value = protocol)));
    }
    Ok(rules)
}

fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(RpcError::internal)
}

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if !params.resource_type.eq_ignore_ascii_case(RESOURCE_TYPE) {
        return Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedResource",
            resource = params.resource_type
        )));
    }
    let resource_error = |err: FirewallError| RpcError::resource(err);
    match params.operation {
        Operation::Get => to_value(&get_rules(&parse_rules(params.properties)?).map_err(resource_error)?),
        Operation::Set => {
            let input = parse_rules(params.properties)?;
            let what_if = params.execution_type == ExecutionType::WhatIf;
            to_value(&set_rules(&input, what_if).map_err(resource_error)?)
        }
        Operation::Export => {
            // The manifest declares that export doesn't support filtering.
            if params.properties.is_some() {
                return Err(RpcError::invalid_params(t!("jsonrpc.exportFilteringNotSupported")));
            }
            to_value(&[export_rules().map_err(resource_error)?])
        }
        operation => Err(RpcError::invalid_params(t!(
            "jsonrpc.unsupportedOperation",
            operation = operation.as_str()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(operation: Operation, resource_type: &str, properties: Option<Value>) -> InvokeParams {
        InvokeParams {
            operation,
            execution_type: ExecutionType::Actual,
            resource_type: resource_type.into(),
            properties: properties.and_then(|value| value.as_object().cloned()),
            context: Default::default(),
        }
    }

    fn error_code(params: InvokeParams) -> Option<i32> {
        invoke(params).err().map(|err| err.code)
    }

    #[test]
    fn rejects_unsupported_operations_and_resource_types() {
        let rules = Some(json!({"rules": []}));
        for operation in [Operation::Test, Operation::Delete, Operation::Schema, Operation::WhatIf] {
            assert_eq!(error_code(params(operation, RESOURCE_TYPE, rules.clone())), Some(-32602));
        }
        assert_eq!(error_code(params(Operation::Get, "Microsoft.Windows/Registry", rules)), Some(-32602));
    }

    #[test]
    fn matches_resource_type_case_insensitively() {
        let result = invoke(params(Operation::Test, &RESOURCE_TYPE.to_lowercase(), None));
        assert!(result.err().is_some_and(|err| err.message.contains("operation")));
    }

    #[test]
    fn rejects_invalid_properties() {
        for properties in [
            None,
            Some(json!({})),
            Some(json!({"rules": {}})),
            Some(json!({"rules": [{"name": "rule", "protocol": "tcp"}]})),
            Some(json!({"rules": [{"name": "rule"}, {"enabled": true}]})),
            Some(json!({"rules": [{"name": "first"}, {"name": "second", "protocol": 257}]})),
            Some(json!({"rules": [{"name": "rule", "protocol": -1}]})),
        ] {
            for operation in [Operation::Get, Operation::Set] {
                assert_eq!(error_code(params(operation, RESOURCE_TYPE, properties.clone())), Some(-32602));
            }
        }
    }

    #[test]
    fn rejects_export_filtering() {
        let result = params(Operation::Export, RESOURCE_TYPE, Some(json!({"rules": []})));
        assert_eq!(error_code(result), Some(-32602));
    }
}
