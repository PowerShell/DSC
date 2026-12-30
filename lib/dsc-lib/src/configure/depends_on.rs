// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::configure::config_doc::Resource;
use crate::configure::{Configuration, IntOrExpression, ProcessMode};
use crate::DscError;
use crate::parser::Statement;
use crate::types::FullyQualifiedTypeName;

use rust_i18n::t;
use serde_json::{Map, Value};
use super::context::Context;
use tracing::{debug, warn};

/// Gets the invocation order of resources based on their dependencies
///
/// # Arguments
///
/// * `config` - The configuration to get the invocation order for
///
/// # Returns
///
/// * `Result<Vec<Resource>, DscError>` - The invocation order of resources
///
/// # Errors
///
/// * `DscError::Validation` - The configuration is invalid
pub fn get_resource_invocation_order(config: &Configuration, parser: &mut Statement, context: &mut Context) -> Result<Vec<Resource>, DscError> {
    debug!("{}", t!("configure.dependsOn.gettingInvocationOrder"));
    let mut order: Vec<Resource> = Vec::new();
    for resource in &config.resources {
        // validate that the resource isn't specified more than once in the config
        if config.resources.iter().filter(|r| dependency_name(r) == dependency_name(resource) && r.resource_type == resource.resource_type).count() > 1 {
            return Err(DscError::Validation(t!("configure.dependsOn.duplicateResource", name = context.diagnostic_expression(&resource.name), type_name = resource.resource_type).to_string()));
        }

        let mut dependency_already_in_order = true;
        // Skip dependency validation for copy loop resources here - it will be handled in unroll_and_push
        // where the copy context is properly set up for copyIndex() expressions in dependsOn
        if resource.copy.is_none()
            && let Some(depends_on) = resource.depends_on.clone() {
                for dependency in depends_on {
                    let redact = parser.redacts_expression_diagnostics(&dependency, context);
                    let statement = parser.parse_and_execute(&dependency, context)?;
                    let Some(string_result) = statement.as_str() else {
                        return Err(invalid_dependency(&dependency, redact));
                    };
                    let (resource_type, resource_name) = parse_dependency(string_result, redact)?;

                    if order.iter().any(|r| dependency_name(r) == resource_name && r.resource_type == resource_type) {
                        continue;
                    }

                    let Some(dependency_resource) = config.resources.iter().find(|r| dependency_name(r) == resource_name) else {
                        return Err(DscError::Validation(t!("configure.dependsOn.dependencyNotFound", dependency_name = diagnostic_dependency(&resource_name, redact), resource_name = context.diagnostic_expression(&resource.name)).to_string()));
                    };

                    if dependency_resource.resource_type != resource_type {
                        return Err(DscError::Validation(t!("configure.dependsOn.dependencyTypeMismatch", resource_type = diagnostic_dependency(resource_type.as_ref(), redact), dependency_type = dependency_resource.resource_type, resource_name = context.diagnostic_expression(&resource.name)).to_string()));
                    }

                    unroll_and_push(&mut order, dependency_resource, parser, context, config)?;
                    dependency_already_in_order = false;
                }
            }

        if order.iter().any(|r| dependency_name(r) == dependency_name(resource) && r.resource_type == resource.resource_type) {
            // if dependencies were already in the order, then this might be a circular dependency
            // Skip this check for copy loop resources as their expanded names are different
            if dependency_already_in_order && resource.copy.is_none() {
                let Some(ref depends_on) = resource.depends_on else {
                  continue;
                };
                // check if the order has resource before its dependencies
                let resource_index = order.iter().position(|r| dependency_name(r) == dependency_name(resource) && r.resource_type == resource.resource_type).ok_or(DscError::Validation(t!("configure.dependsOn.resourceNotInOrder").to_string()))?;
                for dependency in depends_on {
                  let redact = parser.redacts_expression_diagnostics(dependency, context);
                  let statement = parser.parse_and_execute(dependency, context)?;
                  let Some(string_result) = statement.as_str() else {
                      return Err(invalid_dependency(dependency, redact));
                  };
                  let (resource_type, resource_name) = parse_dependency(string_result, redact)?;
                  let dependency_index = order.iter().position(|r| dependency_name(r) == resource_name && r.resource_type == resource_type).ok_or(DscError::Validation(t!("configure.dependsOn.dependencyNotInOrder").to_string()))?;
                  if resource_index < dependency_index {
                      return Err(DscError::Validation(t!("configure.dependsOn.circularDependency", resource_name = context.diagnostic_expression(&resource.name)).to_string()));
                  }
                }
            }

            continue;
        }

        unroll_and_push(&mut order, resource, parser, context, config)?;
    }

    debug!("{}: {:?}", t!("configure.dependsOn.invocationOrder"),
        order.iter().map(|resource| (&resource.resource_type, context.diagnostic_expression(&resource.name))).collect::<Vec<_>>());
    Ok(order)
}

/// Unrolls a resource (expanding copy loops if present) and pushes it to the order list.
///
/// This function handles both regular resources and copy loop resources. For copy loop resources,
/// it expands the loop by creating individual resource instances with resolved names and properties.
///
/// # Copy Loop Handling
///
/// When a resource has a `copy` block, this function:
/// 1. Sets up the copy context (`ProcessMode::Copy` and loop name)
/// 2. Iterates `count` times, setting `copyIndex()` for each iteration
/// 3. For each iteration:
///    - Resolves dependencies that may use `copyIndex()` in their `dependsOn` expressions
///    - Evaluates the resource name expression (e.g., `[format('Policy-{0}', copyIndex())]` -> `Policy-0`)
///    - Stores the copy loop context in resource tags for later use by `reference()` function
/// 4. Clears the copy context after expansion
///
/// # Dependency Resolution in Copy Loops
///
/// When a copy loop resource depends on another copy loop resource (e.g., `Permission-0` depends on `Policy-0`),
/// the dependency must be resolved during the copy expansion phase where `copyIndex()` has the correct value.
/// This function handles this by:
/// - Evaluating `dependsOn` expressions with the current copy context
/// - Recursively expanding dependency copy loops if they haven't been expanded yet
/// - Preserving and restoring the copy context when recursing into dependencies
///
/// # Arguments
///
/// * `order` - The mutable list of resources in invocation order
/// * `resource` - The resource to unroll and push
/// * `parser` - The statement parser for evaluating expressions
/// * `context` - The evaluation context containing copy loop state
/// * `config` - The full configuration for finding dependency resources
///
/// # Returns
///
/// * `Result<(), DscError>` - Ok if successful, or an error if expansion fails
///
/// # Errors
///
/// * `DscError::Parser` - If copy count or name expressions fail to evaluate
/// * `DscError::Validation` - If dependency syntax is incorrect
fn unroll_and_push(order: &mut Vec<Resource>, resource: &Resource, parser: &mut Statement, context: &mut Context, config: &Configuration) -> Result<(), DscError> {
  // if the resource contains `Copy`, unroll it
  if let Some(copy) = &resource.copy {
      let display_name = context.diagnostic_name(&copy.name);
      debug!("{}", t!("configure.mod.unrollingCopy", name = display_name, count = super::diagnostic_copy_count(&copy.count)));
      warn!("{}", t!("configure.mod.copyDeprecated", name = display_name));
      context.process_mode.set(ProcessMode::Copy);
      context.copy_current_loop_name.clone_from(&copy.name);
      let mut copy_resources = Vec::<Resource>::new();
      let count: i64 = match &copy.count {
          IntOrExpression::Int(i) => *i,
          IntOrExpression::Expression(e) => {
              let diagnostic = context.diagnostic_expression(e);
              let Value::Number(n) = parser.parse_and_execute(e, context)? else {
                  return Err(DscError::Parser(t!("configure.mod.copyCountResultNotInteger", expression = diagnostic).to_string()))
              };
              n.as_i64().ok_or_else(|| DscError::Parser(t!("configure.mod.copyCountResultNotInteger", expression = diagnostic).to_string()))?
          },
      };
      for i in 0..count {
          context.copy.insert(copy.name.clone(), i);

          // Handle dependencies for this copy iteration
          if let Some(depends_on) = &resource.depends_on {
              for dependency in depends_on {
                  let redact = parser.redacts_expression_diagnostics(dependency, context);
                  let statement = parser.parse_and_execute(dependency, context)?;
                  let Some(string_result) = statement.as_str() else {
                      return Err(invalid_dependency(dependency, redact));
                  };
                  let (resource_type, resource_name) = parse_dependency(string_result, redact)?;

                  // Check if the dependency is already in the order (expanded)
                  if order.iter().any(|r| dependency_name(r) == resource_name && r.resource_type == resource_type) {
                      continue;
                  }

                  // Check if the dependency is also in copy_resources we're building
                  if copy_resources.iter().any(|r| dependency_name(r) == resource_name && r.resource_type == resource_type) {
                      continue;
                  }

                  // Find the dependency in config.resources - it might be a copy loop template
                  // We need to find by type since the name is the template expression
                  let Some(dependency_resource) = config.resources.iter().find(|r| r.resource_type == resource_type) else {
                      return Err(DscError::Validation(t!("configure.dependsOn.dependencyNotFound", dependency_name = diagnostic_dependency(&resource_name, redact), resource_name = context.diagnostic_expression(&resource.name)).to_string()));
                  };

                  // If it's a copy loop resource, we need to expand it first
                  if dependency_resource.copy.is_some() {
                      // Save current copy context
                      let saved_loop_name = context.copy_current_loop_name.clone();
                      let saved_copy = context.copy.clone();

                      // Recursively unroll the dependency
                      unroll_and_push(order, dependency_resource, parser, context, config)?;

                      // Restore copy context
                      context.copy_current_loop_name = saved_loop_name;
                      context.copy = saved_copy;
                      context.process_mode.set(ProcessMode::Copy);
                  } else {
                      order.push(dependency_resource.clone());
                  }
              }
          }

          let mut new_resource = resource.clone();
          let sensitive_name = super::value_is_expression(&resource.name)
              && parser.redacts_expression_diagnostics(&resource.name, context);
          let Value::String(new_name) = parser.parse_and_execute(&resource.name, context)? else {
              return Err(DscError::Parser(t!("configure.mod.copyNameResultNotString").to_string()))
          };
          if sensitive_name {
              context.mark_sensitive_name(new_name.clone());
          }
          new_resource.name = new_name;

          // Store copy loop context in resource metadata under Microsoft.DSC for later use by reference()
          let mut metadata = new_resource.metadata.clone().unwrap_or_else(|| {
              use crate::configure::config_doc::Metadata;
              Metadata {
                  microsoft: None,
                  other: Map::new(),
              }
          });

          let mut microsoft = metadata.microsoft.clone().unwrap_or_default();
          let mut copy_loops = microsoft.copy_loops.clone().unwrap_or_default();
          copy_loops.insert(copy.name.clone(), Value::Number(i.into()));
          microsoft.copy_loops = Some(copy_loops);
          metadata.microsoft = Some(microsoft);
          new_resource.metadata = Some(metadata);

          new_resource.copy = None;
          copy_resources.push(new_resource);
      }
      context.process_mode.set(ProcessMode::Normal);
      order.extend(copy_resources);
  } else {
      order.push(resource.clone());
  }
  Ok(())
}

fn dependency_name(resource: &Resource) -> &str {
    // Unrolled copy names are already materialized, unlike serialized document names.
    let materialized = resource.metadata.as_ref()
        .and_then(|metadata| metadata.microsoft.as_ref())
        .and_then(|microsoft| microsoft.copy_loops.as_ref())
        .is_some_and(|copy_loops| !copy_loops.is_empty());
    if !materialized && resource.name.starts_with("[[") {
        &resource.name[1..]
    } else {
        &resource.name
    }
}

pub(super) fn get_type_and_name(statement: &str) -> Result<(FullyQualifiedTypeName, String), DscError> {
    let parts: Vec<&str> = statement.split(':').collect();
    if parts.len() != 2 {
        return Err(DscError::Validation(t!("configure.dependsOn.syntaxIncorrect", dependency = statement).to_string()));
    }
    // the name is url encoded so we need to decode it
    let decoded_name = urlencoding::decode(parts[1]).map_err(|_| DscError::Validation(t!("configure.dependsOn.syntaxIncorrect", dependency = statement).to_string()))?;
    let type_name = parts[0].parse()?;
    Ok((type_name, decoded_name.into_owned()))
}

fn diagnostic_dependency(statement: &str, redact: bool) -> &str {
    if redact { super::parameters::SECURE_VALUE_REDACTED } else { statement }
}

pub(super) fn invalid_dependency(statement: &str, redact: bool) -> DscError {
    DscError::Validation(t!("configure.dependsOn.syntaxIncorrect", dependency = diagnostic_dependency(statement, redact)).to_string())
}

pub(super) fn parse_dependency(statement: &str, redact: bool) -> Result<(FullyQualifiedTypeName, String), DscError> {
    get_type_and_name(statement).map_err(|error| if redact { invalid_dependency(statement, true) } else { error })
}

#[cfg(test)]
mod tests {
    use crate::parser;
    use serde_json::json;

    use super::*;

    #[test]
    fn test_escaped_literal_dependency_names() {
        for name in ["[literal]", "[add(1,2)]", "[[literal]"] {
            let escaped = format!("[{name}");
            let config: Configuration = serde_json::from_value(json!({
                "$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
                "resources":[
                    {"type":"Test/Null","name":"Dependent",
                        "dependsOn":[format!("[resourceId('Test/Null','{name}')]")]},
                    {"type":"Test/Null","name":escaped},
                    {"type":"Test/Null","name":"Another",
                        "dependsOn":[format!("[resourceId('Test/Null','{name}')]")]}
                ]
            })).unwrap();
            let mut parser = parser::Statement::new().unwrap();
            let order = get_resource_invocation_order(&config, &mut parser, &mut Context::new()).unwrap();
            assert_eq!(order.len(), 3);
            assert_eq!(order[0].name, escaped);
            assert_eq!(order[1].name, "Dependent");
            assert_eq!(order[2].name, "Another");
        }
    }

    #[test]
    fn test_unrolled_copy_names_are_not_unescaped() {
        let config: Configuration = serde_json::from_value(json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
            "resources":[
                {"type":"Test/Null","name":"[format('[[literal{0}]',copyIndex())]",
                    "copy":{"name":"copies","count":2}},
                {"type":"Test/Null","name":"[[literal0]"},
                {"type":"Test/Null","name":"Dependent",
                    "dependsOn":["[resourceId('Test/Null','[[literal0]')]"]}
            ]
        })).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let order = get_resource_invocation_order(&config, &mut parser, &mut Context::new()).unwrap();
        assert_eq!(order.len(), 4);
        assert_eq!(order[0].name, "[[literal0]");
        assert_eq!(order[1].name, "[[literal1]");
        assert_eq!(order[2].name, "[[literal0]");
        assert_eq!(order[3].name, "Dependent");
    }

    #[test]
    fn test_simple_order() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        - name: First
          type: Test/Null
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context).unwrap();
        assert_eq!(order[0].name, "First");
        assert_eq!(order[1].name, "Second");
    }

    #[test]
    fn test_duplicate_name() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: First
          type: Test/Null
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        - name: First
          type: Test/Null
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context);
        assert!(order.is_err());
    }

    #[test]
    fn test_missing_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context);
        assert!(order.is_err());
    }

    #[test]
    fn test_multiple_same_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        - name: First
          type: Test/Null
        - name: Third
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context).unwrap();
        assert_eq!(order[0].name, "First");
        assert_eq!(order[1].name, "Second");
        assert_eq!(order[2].name, "Third");
    }

    #[test]
    fn test_circular_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        - name: First
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','Second')]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context);
        assert!(order.is_err());
    }

    #[test]
    fn test_multiple_dependencies() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Third
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
          - "[resourceId('Test/Null','Second')]"
        - name: First
          type: Test/Null
        - name: Second
          type: Test/Null
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context).unwrap();
        assert_eq!(order[0].name, "First");
        assert_eq!(order[1].name, "Second");
        assert_eq!(order[2].name, "Third");
    }

    #[test]
    fn test_complex_circular_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Third
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
          - "[resourceId('Test/Null','Second')]"
        - name: First
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','Second')]"
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','Third')]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context);
        assert!(order.is_err());
    }

    #[test]
    fn test_complex_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Third
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
          - "[resourceId('Test/Null','Second')]"
        - name: Second
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','First')]"
        - name: First
          type: Test/Null
        - name: Fourth
          type: Test/Null
          dependsOn:
          - "[resourceId('Test/Null','Third')]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context).unwrap();
        assert_eq!(order[0].name, "First");
        assert_eq!(order[1].name, "Second");
        assert_eq!(order[2].name, "Third");
        assert_eq!(order[3].name, "Fourth");
    }

    #[test]
    fn test_copy_loop_missing_dependency() {
        let config_yaml: &str = r#"
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: "[format('Permission-{0}', copyIndex())]"
          type: Test/Permission
          copy:
            name: permissionCopy
            count: 2
          dependsOn:
          - "[resourceId('Test/Policy', format('Policy-{0}', copyIndex()))]"
        "#;

        let config: Configuration = serde_yaml::from_str(config_yaml).unwrap();
        let mut parser = parser::Statement::new().unwrap();
        let mut context = Context::new();
        let order = get_resource_invocation_order(&config, &mut parser, &mut context);
        assert!(order.is_err());
    }
}
