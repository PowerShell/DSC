// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::configure::{{config_doc::{DataType, UserFunctionDefinition}, context::ProcessMode}, validate_parameter_type};
use crate::dscerror::DscError;
use crate::functions::Context;
use crate::parser::Statement;
use rust_i18n::t;
use serde_json::Value;

/// Invoke a user-defined function by name with the provided arguments and context.
///
/// # Arguments
/// * `name` - The name of the user-defined function to invoke.
/// * `args` - The arguments to pass to the user-defined function.
/// * `context` - The current execution context.
///
/// # Returns
/// * `Result<Value, DscError>` - The result of the function invocation or an error.
///
/// # Errors
/// * `DscError::Parser` - If the function is not found, parameters are invalid, or output type is incorrect.
///
pub fn invoke_user_function(name: &str, args: &[Value], context: &Context) -> Result<Value, DscError> {
    // Direct callers supply values without an expression tree to establish their provenance.
    let sensitive_args = super::unclassified_arguments_are_sensitive(args, context);
    invoke_user_function_with_classified_args(name, args, context, sensitive_args)
}

pub(super) fn invoke_user_function_with_classified_args(
    name: &str, args: &[Value], context: &Context, sensitive_args: bool,
) -> Result<Value, DscError> {
    if let Some(function_definition) = context.user_functions.get(name) {
        validate_parameters(name, function_definition, args)?;
        let mut user_context = context.clone();
        user_context.process_mode.set(ProcessMode::UserFunction);
        // can only use its own parameters and not the global ones
        user_context.clear_parameters();
        // cannot call other user functions
        user_context.user_functions.clear();
        for (i, arg) in args.iter().enumerate() {
            let Some(params) = &function_definition.parameters else {
                return Err(DscError::Parser(t!("functions.userFunction.expectedNoParameters", name = name).to_string()));
            };
            user_context.bind_parameter(params[i].name.clone(), arg.clone(), params[i].r#type.clone(), sensitive_args);
        }
        let mut parser = Statement::new()?;
        let result = parser.parse_and_execute(&function_definition.output.value, &user_context)?;
        validate_output_type(name, function_definition, &result)?;
        Ok(result)
    } else {
        Err(DscError::Parser(t!("functions.userFunction.unknownUserFunction", name = name).to_string()))
    }
}

fn validate_parameters(name: &str, function_definition: &UserFunctionDefinition, args: &[Value]) -> Result<(), DscError> {
    if let Some(expected_params) = &function_definition.parameters {
        if args.len() != expected_params.len() {
            return Err(DscError::Parser(t!("functions.userFunction.wrongParamCount", name = name, expected = expected_params.len(), got = args.len()).to_string()));
        }
        for (arg, expected_param) in args.iter().zip(expected_params) {
            validate_parameter_type(name, arg, &expected_param.r#type)?;
        }
    }
    Ok(())
}

fn validate_output_type(name: &str, function_definition: &UserFunctionDefinition, output: &Value) -> Result<(), DscError> {
    match function_definition.output.r#type {
        DataType::String | DataType::SecureString => {
            if !output.is_string() {
                return Err(DscError::Validation(t!("functions.userFunction.incorrectOutputType", name = name, expected_type = "string").to_string()));
            }
        },
        DataType::Int => {
            if !output.is_i64() {
                return Err(DscError::Validation(t!("functions.userFunction.incorrectOutputType", name = name, expected_type = "int").to_string()));
            }
        },
        DataType::Bool => {
            if !output.is_boolean() {
                return Err(DscError::Validation(t!("functions.userFunction.incorrectOutputType", name = name, expected_type = "bool").to_string()));
            }
        },
        DataType::Array => {
            if !output.is_array() {
                return Err(DscError::Validation(t!("functions.userFunction.incorrectOutputType", name = name, expected_type = "array").to_string()));
            }
        },
        DataType::Object | DataType::SecureObject => {
            if !output.is_object() {
                return Err(DscError::Validation(t!("functions.userFunction.incorrectOutputType", name = name, expected_type = "object").to_string()));
            }
        },
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn function_parameter_scope_classifies_its_arguments() {
        let mut context = Context::new();
        context.bind_parameter("input".into(), json!({"value": "public"}), DataType::Object, false);
        context.user_functions.insert("example.check".into(), serde_json::from_value(json!({
            "parameters": [{"name": "input", "type": "object"}],
            "output": {"type": "string", "value": "[unknownFunction(parameters('input'))]"}
        })).unwrap());

        let public_error = invoke_user_function("example.check", &[json!({})], &context).unwrap_err().to_string();
        assert!(public_error.contains("unknownFunction"), "{public_error}");

        let nested_error = invoke_user_function(
            "example.check", &[json!({"items": [{"secureString": "private"}]})], &context,
        ).unwrap_err().to_string();
        assert!(!nested_error.contains("unknownFunction"), "{nested_error}");
        assert!(!nested_error.contains("private"), "{nested_error}");
    }

    #[test]
    fn function_parameter_scope_redacts_derived_arguments_in_direct_calls() {
        let mut context = Context::new();
        let name = "example.lookup";
        context.user_functions.insert(name.into(), serde_json::from_value(json!({
            "parameters": [{"name": "input", "type": "string"}],
            "output": {"type": "string", "value": "[parameters(parameters('input'))]"}
        })).unwrap());

        let canary = "derived-sensitive-key";
        let value = json!(canary);
        let args = std::slice::from_ref(&value);
        let public_error = invoke_user_function(name, args, &context).unwrap_err().to_string();
        assert!(public_error.contains(canary), "{public_error}");

        context.insert_reference("Test/Resource:source".into(), value.clone(), true);
        for result in [
            invoke_user_function(name, args, &context),
            crate::functions::FunctionDispatcher::new().invoke(name, args, &context),
        ] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("expression details are redacted"), "{error}");
            assert!(!error.contains(canary), "{error}");
        }
        let public_error = Statement::new().unwrap()
            .parse_and_execute("[example.lookup('public-key')]", &context).unwrap_err().to_string();
        assert!(public_error.contains("public-key"), "{public_error}");

        context.insert_reference("Test/Resource:source".into(), "public".into(), false);
        context.bind_parameter("input".into(), value.clone(), DataType::String, true);
        for result in [
            invoke_user_function(name, args, &context),
            crate::functions::FunctionDispatcher::new().invoke(name, args, &context),
            Statement::new().unwrap().parse_and_execute("[example.lookup(parameters('input'))]", &context),
        ] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("expression details are redacted"), "{error}");
            assert!(!error.contains(canary), "{error}");
        }

    }

    #[test]
    fn function_direct_lambda_calls_classify_callback_arguments() {
        let mut context = Context::new();
        context.user_functions.insert("example.check".into(), serde_json::from_value(json!({
            "parameters": [{"name": "input", "type": "string"}],
            "output": {"type": "bool", "value": "[unknownFunction(parameters('input'))]"}
        })).unwrap());
        let mut parser = Statement::new().unwrap();
        let lambda = parser.parse_and_execute(
            "[lambda('item', example.check(lambdaVariables('item')))]", &context,
        ).unwrap();
        let dispatcher = crate::functions::FunctionDispatcher::new();
        let args = [json!(["sample"]), lambda];

        for operation in ["map", "filter"] {
            let error = dispatcher.invoke(operation, &args, &context).unwrap_err().to_string();
            assert!(error.contains("unknownFunction"), "{error}");
        }

        context.insert_reference("Test/Resource:source".into(), json!("sample"), true);
        for operation in ["map", "filter"] {
            let error = dispatcher.invoke(operation, &args, &context).unwrap_err().to_string();
            assert!(error.contains("expression details are redacted"), "{error}");
        }

        let public_error = parser.parse_and_execute(
            "[map(createArray('public'), lambda('item', example.check(lambdaVariables('item'))))]", &context,
        ).unwrap_err().to_string();
        assert!(public_error.contains("unknownFunction"), "{public_error}");
    }
}
