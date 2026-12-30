// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use expressions::Expression;
use rust_i18n::t;
use serde_json::Value;
use tracing::{Dispatch, debug, dispatcher};
use tree_sitter::{Node, Parser};

use crate::configure::context::{Context, ProcessMode};
use crate::dscerror::DscError;
use crate::functions::FunctionDispatcher;

pub mod expressions;
pub mod functions;
pub mod inspect;
mod sensitivity;

pub struct Statement {
    parser: Parser,
    function_dispatcher: FunctionDispatcher,
}

impl Statement {
    /// Create a new `StatementParser` instance.
    ///
    /// # Errors
    ///
    /// This function will return an error if the underlying parser fails to initialize.
    pub fn new() -> Result<Self, DscError> {
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_dscexpression::LANGUAGE.into())?;
        let function_dispatcher = FunctionDispatcher::new();
        Ok(Self {
            parser,
            function_dispatcher,
        })
    }

    /// Parse and execute a statement.
    ///
    /// # Arguments
    ///
    /// * `statement` - The statement to parse and execute.
    ///
    /// # Errors
    ///
    /// This function will return an error if the statement fails to parse or execute.
    pub fn parse_and_execute(&mut self, statement: &str, context: &Context) -> Result<Value, DscError> {
        if !input_tracing_is_redacted() && self.redacts_expression_diagnostics(statement, context) {
            return evaluate_with_redacted_diagnostics(|| self.execute(statement, context), || {
                t!("parser.sensitiveExpressionFailed").to_string()
            });
        }
        self.execute(statement, context)
    }

    pub(crate) fn redacts_expression_diagnostics(&mut self, statement: &str, context: &Context) -> bool {
        context.has_sensitive_ambient_inputs() || context.is_sensitive_name(statement)
            || self.expression_is_sensitive(statement, Some(context))
    }

    pub(crate) fn expression_may_produce_sensitive_value(&mut self, statement: &str) -> bool {
        self.expression_is_sensitive(statement, None)
    }

    fn expression_is_sensitive(&mut self, statement: &str, context: Option<&Context>) -> bool {
        self.inspect_expression_sensitivity(statement, context,
            context.is_some_and(|context| context.process_mode.is(ProcessMode::UserFunction)))
    }

    fn inspect_expression_sensitivity(&mut self, statement: &str, context: Option<&Context>, in_user_function: bool) -> bool {
        if !crate::configure::value_is_expression(statement) {
            return false;
        }
        let Some(tree) = self.parser.parse(statement, None) else { return true; };
        let root = tree.root_node();
        root.has_error() || self.tree_may_read_sensitive_inputs(root, statement.as_bytes(), context, in_user_function)
    }

    pub(crate) fn value_may_produce_sensitive_value(&mut self, value: &Value) -> bool {
        self.value_is_sensitive(value, None)
    }

    pub(crate) fn value_may_use_sensitive_inputs(&mut self, value: &Value, context: &Context) -> bool {
        self.value_is_sensitive(value, Some(context))
    }

    fn value_is_sensitive(&mut self, value: &Value, context: Option<&Context>) -> bool {
        match value {
            Value::String(statement) => match context {
                Some(context) => crate::configure::value_is_expression(statement)
                    && self.redacts_expression_diagnostics(statement, context),
                None => self.expression_may_produce_sensitive_value(statement),
            },
            Value::Object(map) => map.contains_key("secureString") || map.contains_key("secureObject")
                || map.values().any(|value| self.value_is_sensitive(value, context)),
            Value::Array(values) => values.iter().any(|value| self.value_is_sensitive(value, context)),
            _ => false,
        }
    }

    fn execute(&mut self, statement: &str, context: &Context) -> Result<Value, DscError> {
        debug!("{}", t!("parser.parsingStatement", statement = statement));
        if context.process_mode.is(ProcessMode::NoExpressionEvaluation) {
            debug!("{}", t!("parser.skippingExpressionProcessing"));
            return Ok(Value::String(statement.to_string()));
        }

        // if statement is empty or just whitespace, return as string without parsing
        if statement.trim().is_empty() {
            return Ok(Value::String(statement.to_string()));
        }

        let Some(tree) = &mut self.parser.parse(statement, None) else {
            return Err(DscError::Parser(t!("parser.failedToParse", statement = statement).to_string()));
        };
        let root_node = tree.root_node();
        let result = Self::execute_tree(root_node, statement, &self.function_dispatcher, context);
        if result.is_err() && root_node.has_error() && crate::configure::value_is_expression(statement) {
            let mut node = root_node;
            while !node.is_error() && !node.is_missing() {
                let mut cursor = node.walk();
                let Some(child) = node.children(&mut cursor).find(|child| child.has_error() || child.is_missing()) else {
                    break;
                };
                node = child;
            }
            let position = node.start_position();
            return Err(DscError::ExpressionSyntax { line: position.row + 1, column: position.column + 1 });
        }
        result
    }

    fn execute_tree(root_node: Node<'_>, statement: &str, functions: &FunctionDispatcher, context: &Context) -> Result<Value, DscError> {
        if root_node.is_error() {
            return Err(DscError::Parser(t!("parser.failedToParseRoot", statement = statement).to_string()));
        }
        if root_node.kind() != "statement" {
            return Err(DscError::Parser(t!("parser.invalidStatement", statement = statement).to_string()));
        }
        let statement_bytes = statement.as_bytes();
        let mut cursor = root_node.walk();
        let mut return_value = Value::Null;
        for child_node in root_node.named_children(&mut cursor) {
            if child_node.is_error() {
                return Err(DscError::Parser(t!("parser.failedToParse", statement = statement).to_string()));
            }

            match child_node.kind() {
                "stringLiteral" => {
                    let Ok(value) = child_node.utf8_text(statement_bytes) else {
                        return Err(DscError::Parser(t!("parser.failedToParseStringLiteral").to_string()));
                    };
                    debug!("{}", t!("parser.parsingStringLiteral", value = value.to_string()));
                    return_value = Value::String(value.to_string());
                },
                "escapedStringLiteral" => {
                    // need to remove the first character: [[ => [
                    let Ok(value) = child_node.utf8_text(statement_bytes) else {
                        return Err(DscError::Parser(t!("parser.failedToParseEscapedStringLiteral").to_string()));
                    };
                    debug!("{}", t!("parser.parsingEscapedStringLiteral", value = value[1..].to_string()));
                    return_value = Value::String(value[1..].to_string());
                },
                "expression" => {
                    debug!("{}", t!("parser.parsingExpression"));
                    let expression = Expression::new(statement_bytes, &child_node)?;
                    return_value = expression.invoke(functions, context)?;
                },
                _ => {
                    return Err(DscError::Parser(t!("parser.unknownExpressionType", kind = child_node.kind()).to_string()));
                }
            }
        }

        Ok(return_value)
    }
}

pub(crate) fn evaluate_with_redacted_diagnostics<T>(
    evaluate: impl FnOnce() -> Result<T, DscError>, message: impl FnOnce() -> String,
) -> Result<T, DscError> {
    without_input_tracing(evaluate).map_err(|error| match error {
        DscError::SecureValueTransformation | DscError::ValueFreeFunctionArg(..) | DscError::BuiltinArgument(_)
        | DscError::RuntimeFunctionDuringResolve { .. } | DscError::ExpressionSyntax { .. } => error,
        _ => DscError::Parser(message()),
    })
}

thread_local! {
    static SAFE_DIAGNOSTIC_DISPATCH: std::cell::RefCell<Option<Dispatch>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn without_input_tracing<T>(evaluate: impl FnOnce() -> T) -> T {
    struct ResetDispatch;
    impl Drop for ResetDispatch {
        fn drop(&mut self) {
            SAFE_DIAGNOSTIC_DISPATCH.with(|slot| slot.borrow_mut().take());
        }
    }
    if input_tracing_is_redacted() {
        return evaluate();
    }
    let dispatch = dispatcher::get_default(Clone::clone);
    SAFE_DIAGNOSTIC_DISPATCH.with(|slot| *slot.borrow_mut() = Some(dispatch));
    let _reset = ResetDispatch;
    dispatcher::with_default(&Dispatch::none(), evaluate)
}

pub(crate) fn input_tracing_is_redacted() -> bool {
    SAFE_DIAGNOSTIC_DISPATCH.with(|slot| slot.borrow().is_some())
}

pub(crate) fn emit_value_free_diagnostic(emit: impl FnOnce()) {
    let dispatch = SAFE_DIAGNOSTIC_DISPATCH.with(|slot| slot.borrow().clone());
    if let Some(dispatch) = dispatch {
        dispatcher::with_default(&dispatch, emit);
    } else {
        emit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_literal() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("this is a string", &Context::new()).unwrap();
        assert_eq!(result, "this is a string");
    }

    #[test]
    fn sensitive_evaluation_preserves_only_value_free_errors() {
        let mut parser = Statement::new().unwrap();
        let message = || "redacted".to_string();
        let context = Context::new();
        for (expression, expected) in [
            ("[int('private-canary')]", "redacted"),
            ("[range(1, -1)]", "Count must be non-negative"),
        ] {
            let error = evaluate_with_redacted_diagnostics(|| parser.parse_and_execute(expression, &context), message)
                .unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("private-canary"), "{error}");
        }
    }

    #[test]
    fn malformed_expression_preserves_only_its_syntax_location() {
        let mut parser = Statement::new().unwrap();
        let error = parser.parse_and_execute("[concat('private-syntax-canary',)]", &Context::new()).unwrap_err();
        assert!(matches!(error, DscError::ExpressionSyntax { line: 1, column } if column > 0), "{error}");
        assert!(!error.to_string().contains("private-syntax-canary"));
    }

    #[test]
    fn live_user_function_bodies_protect_the_callers_diagnostics() {
        let mut parser = Statement::new().unwrap();
        let mut context = Context::new();
        let function = serde_json::from_value(serde_json::json!({
            "output": {
                "type": "string",
                "value": r#"[json('{"secureString":"private-live-function"}').secureString]"#,
            },
        })).unwrap();
        let expression = "[example.token()]";
        context.user_functions.insert("example.token".to_string(), function);
        assert!(parser.redacts_expression_diagnostics(expression, &context));
        assert_eq!(parser.parse_and_execute(expression, &context).unwrap(), "private-live-function");
        context.user_functions.get_mut("example.token").unwrap().output.value = "public".to_string();
        assert!(!parser.redacts_expression_diagnostics(expression, &context));
        assert_eq!(parser.parse_and_execute(expression, &context).unwrap(), "public");
    }

    #[test]
    fn reference_sensitivity_is_scoped_to_possible_reads() {
        let mut parser = Statement::new().unwrap();
        let mut context = Context::new();
        context.insert_reference("Test/Resource:public".to_string(), "public-value".into(), false);
        let private_id = crate::util::resource_id("Test/Resource", "private/'name");
        context.insert_reference(private_id.clone(), "private-reference-value".into(), true);
        context.insert_variable("target".to_string(), private_id.clone().into(), false);
        context.user_functions.insert("example.convert".to_string(), serde_json::from_value(serde_json::json!({
            "parameters": [{"name": "value", "type": "string"}],
            "output": {"type": "bool", "value": "[restartRequired(parameters('value'))]"},
        })).unwrap());
        context.user_functions.insert("example.read".to_string(), serde_json::from_value(serde_json::json!({
            "output": {"type": "array", "value": "[map(createArray(1), lambda('item', restartRequired(reference(variables('target')))))]"},
        })).unwrap());
        context.user_functions.insert("example.forbidden".to_string(), serde_json::from_value(serde_json::json!({
            "output": {"type": "string", "value": format!("[reference('{private_id}')]")},
        })).unwrap());

        for (expression, expected) in [
            ("[restartRequired('invalidKind')]", "invalidKind"),
            ("[restartRequired(reference('Test/Resource:public'))]", "public-value"),
            ("[restartRequired(reference(resourceId('Test/Resource', 'public')))]", "public-value"),
            ("[example.convert(reference('Test/Resource:public'))]", "public-value"),
            ("[example.forbidden()]", "not available in user-defined functions"),
        ] {
            let error = parser.parse_and_execute(expression, &context).unwrap_err().to_string();
            assert!(error.contains(expected), "{expression}: {error}");
        }

        for expression in [
            format!("[restartRequired(reference('{private_id}'))]"),
            format!("[createArray('public')[reference('{private_id}')]]"),
            "[restartRequired(reference(resourceId('Test/Resource', 'private/''name')))]".to_string(),
            "[restartRequired(reference(variables('target')))]".to_string(),
            format!("[example.convert(reference('{private_id}'))]"),
            "[example.read()]".to_string(),
        ] {
            let error = parser.parse_and_execute(&expression, &context).unwrap_err().to_string();
            assert!(error.contains("expression details are redacted"), "{expression}: {error}");
            assert!(!error.contains("private-reference-value"), "{error}");
        }

        context.insert_reference(private_id, "now-public".into(), false);
        let error = parser.parse_and_execute("[restartRequired(reference(variables('target')))]", &context)
            .unwrap_err().to_string();
        assert!(error.contains("now-public"), "{error}");
    }

    #[test]
    fn sensitive_expressions_keep_builtin_argument_diagnostics() {
        let mut parser = Statement::new().unwrap();
        let mut context = Context::new();
        context.mark_inherited_inputs_sensitive();
        for (expression, expected) in [
            ("[toUpper('private-canary', 'extra')]", "requires exactly 1 arguments"),
            ("[add('private-canary', 2)]", "does not accept string arguments"),
        ] {
            let error = parser.parse_and_execute(expression, &context).unwrap_err();
            assert!(matches!(error, DscError::BuiltinArgument(_)), "{error}");
            assert!(error.to_string().contains(expected), "{error}");
            assert!(!error.to_string().contains("private-canary"), "{error}");
        }
    }

    #[test]
    fn secure_values_cannot_be_converted_or_unwrapped_in_expressions() {
        let mut parser = Statement::new().unwrap();
        let mut context = Context::new();
        context.config_resource_stack.push(("Test/ConfigResource".to_string(), "1.0.0".to_string()));
        let secret = serde_json::json!({"secureString": "private"});
        context.parameters.insert("secret".to_string(), (secret.clone(), crate::configure::config_doc::DataType::SecureString));
        context.insert_variable("secret".to_string(), secret.clone(), true);
        assert_eq!(parser.parse_and_execute("[parameters('secret')]", &context).unwrap(), secret);
        for expression in [
            "[string(parameters('secret'))]",
            "[format('{0}', parameters('secret'))]",
            "[parameters('secret').secureString]",
            "[variables('secret')['secureString']]",
            "[createArray(parameters('secret'))]",
            "[createObject('public', 'value')[parameters('secret')]]",
        ] {
            let error = parser.parse_and_execute(expression, &context).unwrap_err().to_string();
            assert!(!error.contains("private"));
            assert!(error.contains("Secure values must be passed intact"));
        }
    }

    #[test]
    fn bracket_string() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[[this is a string]", &Context::new()).unwrap();
        assert_eq!(result, "[this is a string]");
    }

    #[test]
    fn multiline_bracket_string() {
        let mut parser = Statement::new().unwrap();
        let statement = "[[Version]\nSignature=\"$Windows NT$\"\n\n[PolicyStatementExtension]\nPolicies=InternalPolicy\n";
        let result = parser.parse_and_execute(statement, &Context::new()).unwrap();
        assert_eq!(
            result,
            "[Version]\nSignature=\"$Windows NT$\"\n\n[PolicyStatementExtension]\nPolicies=InternalPolicy\n"
        );
    }

    #[test]
    fn bracket_in_string() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[this] is a string", &Context::new());
        assert!(result.is_err());
    }

    #[test]
    fn invalid_function() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[invalid()]", &Context::new());
        assert!(result.is_err());
    }

    #[test]
    fn nonquoted_string_parameter() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[concat(abc)]", &Context::new());
        assert!(result.is_err());
    }

    #[test]
    fn missing_endquote_string_parameter() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[concat('abc)]", &Context::new());
        assert!(result.is_err());
    }

    #[test]
    fn empty_parameter() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[concat('abc', , 'def')]", &Context::new());
        assert!(result.is_err());
    }
}
