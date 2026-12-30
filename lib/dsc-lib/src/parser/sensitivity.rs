// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use tree_sitter::Node;

use super::{Statement, functions::decode_string_arg};
use crate::{configure::context::Context, util::resource_id};

impl Statement {
    pub(super) fn tree_may_read_sensitive_inputs(
        &mut self, root: Node<'_>, source: &[u8], context: Option<&Context>, in_user_function: bool,
    ) -> bool {
        let scoped_context = context.filter(|context| context.has_sensitive_references() || context.has_sensitive_properties());
        let mut cursor = root.walk();
        loop {
            let node = cursor.node();
            if node.kind() == "function" {
                let Some(name) = function_name(node, source) else { return true; };
                if ["secret", "json", "createObject"].iter().any(|candidate| name.eq_ignore_ascii_case(candidate)) {
                    return true;
                }
                if let Some(context) = scoped_context {
                    match name {
                        "reference" if context.has_sensitive_references()
                            && (!in_user_function || inside_lambda(node, source))
                            && reference_target(node, source).is_none_or(|id| context.is_sensitive_reference(&id)) => return true,
                        "properties" if context.has_sensitive_properties() => return true,
                        "map" | "filter" if !has_inline_lambda(node, source) => {
                            // A lambda handle can come from data rather than this syntax tree.
                            return true;
                        },
                        // Invoking a user function clears the function table, bounding the walk to one body.
                        _ if !in_user_function => {
                            if let Some(function) = context.user_functions.get(name)
                                && self.inspect_expression_sensitivity(&function.output.value, Some(context), true) {
                                return true;
                            }
                        },
                        _ => {},
                    }
                }
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return false;
                }
            }
        }
    }
}

fn function_name<'a>(call: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    call.child_by_field_name("name")?.utf8_text(source).ok()
}

fn bare_call(expression: Node<'_>) -> Option<Node<'_>> {
    if expression.kind() != "expression" || expression.child_by_field_name("accessor").is_some() {
        return None;
    }
    expression.child_by_field_name("function")
}

fn inside_lambda(mut node: Node<'_>, source: &[u8]) -> bool {
    while let Some(parent) = node.parent() {
        if parent.kind() == "function"
            && function_name(parent, source).is_some_and(|name| name.eq_ignore_ascii_case("lambda")) {
            return true;
        }
        node = parent;
    }
    false
}

fn has_inline_lambda(call: Node<'_>, source: &[u8]) -> bool {
    call.child_by_field_name("args").and_then(|args| args.named_child(1))
        .and_then(bare_call).and_then(|call| function_name(call, source))
        .is_some_and(|name| name.eq_ignore_ascii_case("lambda"))
}

fn literal_string(node: Node<'_>, source: &[u8]) -> Option<String> {
    (node.kind() == "string").then(|| decode_string_arg(node, source).ok()).flatten()
}

fn reference_target(call: Node<'_>, source: &[u8]) -> Option<String> {
    let args = call.child_by_field_name("args")?;
    if args.named_child_count() != 1 {
        return None;
    }
    let target = args.named_child(0)?;
    if let Some(id) = literal_string(target, source) {
        return Some(id);
    }
    let resource_id_call = bare_call(target)?;
    if function_name(resource_id_call, source)? != "resourceId" {
        return None;
    }
    let args = resource_id_call.child_by_field_name("args")?;
    if args.named_child_count() != 2 {
        return None;
    }
    let kind = literal_string(args.named_child(0)?, source)?;
    let name = literal_string(args.named_child(1)?, source)?;
    Some(resource_id(&kind, &name))
}
