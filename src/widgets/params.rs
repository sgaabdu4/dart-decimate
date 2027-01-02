use std::collections::BTreeMap;

use tree_sitter::Node;

use super::patterns::overriding_field_names;
use super::reads::direct_identifier_shadowed_before;
use crate::Location;
use crate::extract::{declaring_parameters, primary_constructor};
use crate::tree_walk;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WidgetParamCandidate {
    pub(super) name: String,
    pub(super) field_name: String,
    pub(super) location: Location,
}

pub(super) fn constructor_params(
    class: Node<'_>,
    widget_class: &str,
    source: &str,
) -> Vec<WidgetParamCandidate> {
    let mut declarations = Vec::new();
    collect_nodes_in(class, &["declaration"], &mut declarations);
    let mut params = BTreeMap::<String, WidgetParamCandidate>::new();
    for declaration in declarations {
        let Some(signature) = constructor_signature(declaration) else {
            continue;
        };
        if constructor_owner(signature, source).as_deref() != Some(widget_class) {
            continue;
        }
        let Some(parameters) = signature.child_by_field_name("parameters") else {
            continue;
        };
        let mut constructor_params = Vec::new();
        collect_nodes(parameters, "formal_parameter", &mut constructor_params);
        for param in constructor_params {
            if !is_named_parameter(param, signature, source) {
                continue;
            }
            let Some(candidate) = field_formal_candidate(param, source)
                .or_else(|| initializer_param_candidate(param, declaration, source))
            else {
                continue;
            };
            if candidate.name == "key" {
                continue;
            }
            params.entry(candidate.name.clone()).or_insert(candidate);
        }
    }
    for declaring in declaring_parameters(class, source) {
        if !is_named_parameter(declaring.parameter, declaring.constructor, source) {
            continue;
        }
        if let Ok(name) = declaring.name.utf8_text(source.as_bytes()) {
            params
                .entry(name.to_owned())
                .or_insert(WidgetParamCandidate {
                    name: name.to_owned(),
                    field_name: name.to_owned(),
                    location: declaring.name.start_position().into(),
                });
        }
    }
    if let Some(constructor) = primary_constructor(class) {
        let mut parameters = Vec::new();
        collect_nodes(constructor, "formal_parameter", &mut parameters);
        for parameter in parameters {
            if is_named_parameter(parameter, constructor, source)
                && let Some(candidate) = field_formal_candidate(parameter, source)
            {
                params.entry(candidate.name.clone()).or_insert(candidate);
            }
        }
    }
    let overriding = overriding_field_names(class, source);
    params
        .into_values()
        .filter(|param| !overriding.contains(&param.field_name))
        .collect()
}

pub(super) fn constructor_initializers_use_param(
    class: Node<'_>,
    widget_class: &str,
    field_name: &str,
    param_name: &str,
    source: &str,
) -> bool {
    let mut signatures = Vec::new();
    collect_nodes(class, "primary_constructor_body_signature", &mut signatures);
    let mut primary_entries = Vec::new();
    for signature in signatures {
        collect_nodes(signature, "initializer_list_entry", &mut primary_entries);
    }
    if primary_entries
        .into_iter()
        .any(|entry| initializer_entry_uses_param(entry, field_name, param_name, source))
    {
        return true;
    }
    let mut declarations = Vec::new();
    collect_nodes_in(class, &["declaration"], &mut declarations);
    declarations.into_iter().any(|declaration| {
        let Some(signature) = constructor_signature(declaration) else {
            return false;
        };
        if constructor_owner(signature, source).as_deref() != Some(widget_class) {
            return false;
        }
        let mut entries = Vec::new();
        collect_nodes(declaration, "initializer_list_entry", &mut entries);
        entries
            .into_iter()
            .any(|entry| initializer_entry_uses_param(entry, field_name, param_name, source))
    })
}

fn initializer_entry_uses_param(
    entry: Node<'_>,
    field_name: &str,
    param_name: &str,
    source: &str,
) -> bool {
    let mut cursor = entry.walk();
    entry.named_children(&mut cursor).any(|initializer| {
        if matches!(initializer.kind(), "assertion" | "arguments") {
            return initializer_value_uses_param(initializer, param_name, source);
        }
        if initializer.kind() != "field_initializer" {
            return false;
        }
        let mut cursor = initializer.walk();
        initializer
            .children_by_field_name("value", &mut cursor)
            .any(|value| {
                initializer_value_uses_param(value, param_name, source)
                    && !initializer_is_direct_assignment(
                        initializer,
                        field_name,
                        param_name,
                        source,
                    )
            })
    })
}

fn initializer_is_direct_assignment(
    initializer: Node<'_>,
    field_name: &str,
    param_name: &str,
    source: &str,
) -> bool {
    field_text(initializer, "name", source).as_deref() == Some(field_name)
        && initializer
            .child_by_field_name("value")
            .is_some_and(|value| {
                value.kind() == "identifier"
                    && value.utf8_text(source.as_bytes()).ok() == Some(param_name)
            })
}

const CONSTRUCTOR_SIGNATURES: &[&str] =
    &["constructor_signature", "constant_constructor_signature"];

fn constructor_signature(declaration: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = declaration.walk();
    declaration
        .named_children(&mut cursor)
        .find(|child| CONSTRUCTOR_SIGNATURES.contains(&child.kind()))
}

fn constructor_owner(signature: Node<'_>, source: &str) -> Option<String> {
    field_text(signature, "name", source).and_then(|name| name.split('.').next().map(str::to_owned))
}

fn is_named_parameter(param: Node<'_>, signature: Node<'_>, source: &str) -> bool {
    let mut parent = tree_walk::parent(param);
    while let Some(node) = parent {
        if same_node(node, signature) {
            return false;
        }
        if node.kind() == "optional_formal_parameters" {
            return node
                .utf8_text(source.as_bytes())
                .is_ok_and(|text| text.trim_start().starts_with('{'));
        }
        parent = tree_walk::parent(node);
    }
    false
}

fn field_formal_candidate(param: Node<'_>, source: &str) -> Option<WidgetParamCandidate> {
    let text = param.utf8_text(source.as_bytes()).ok()?;
    let offset = text.find("this.")? + "this.".len();
    let name = text[offset..]
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '$'))
        .collect::<String>();
    if name.is_empty() {
        return None;
    }
    let min_byte = param.start_byte() + offset;
    let location = identifier_after(param, &name, min_byte, source).map_or_else(
        || param.start_position().into(),
        |node| node.start_position().into(),
    );
    Some(WidgetParamCandidate {
        field_name: name.clone(),
        name,
        location,
    })
}

fn initializer_param_candidate(
    param: Node<'_>,
    declaration: Node<'_>,
    source: &str,
) -> Option<WidgetParamCandidate> {
    let text = param.utf8_text(source.as_bytes()).ok()?;
    if text.contains("this.") || text.contains("super.") {
        return None;
    }
    let name_node = explicit_param_name(param, source)?;
    let name = name_node.utf8_text(source.as_bytes()).ok()?.to_owned();
    let field_name = initialized_field_from_param(declaration, &name, source)?;
    Some(WidgetParamCandidate {
        name,
        field_name,
        location: name_node.start_position().into(),
    })
}

fn explicit_param_name<'tree>(param: Node<'tree>, source: &str) -> Option<Node<'tree>> {
    if matches!(param.kind(), "typed_identifier" | "initialized_identifier") {
        return param.child_by_field_name("name");
    }
    if param.kind() == "formal_parameter" {
        return param
            .child_by_field_name("name")
            .or_else(|| last_identifier_child(param, source));
    }
    let mut cursor = param.walk();
    param
        .named_children(&mut cursor)
        .find_map(|child| explicit_param_name(child, source))
        .filter(|node| node.utf8_text(source.as_bytes()).ok() != Some("key"))
}

fn last_identifier_child<'tree>(node: Node<'tree>, source: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| {
            matches!(child.kind(), "identifier" | "identifier_dollar_escaped")
                && child.utf8_text(source.as_bytes()).ok() != Some("key")
        })
        .last()
}

fn initialized_field_from_param(
    declaration: Node<'_>,
    param_name: &str,
    source: &str,
) -> Option<String> {
    let mut initializers = Vec::new();
    collect_nodes(declaration, "field_initializer", &mut initializers);
    initializers.into_iter().find_map(|initializer| {
        let field = field_text(initializer, "name", source)?;
        let mut cursor = initializer.walk();
        initializer
            .children_by_field_name("value", &mut cursor)
            .any(|value| initializer_value_uses_param(value, param_name, source))
            .then_some(field)
    })
}

fn initializer_value_uses_param(node: Node<'_>, name: &str, source: &str) -> bool {
    let boundary = tree_walk::parent(node).unwrap_or(node);
    initializer_node_uses_param(boundary, node, name, source)
}

fn initializer_node_uses_param(
    boundary: Node<'_>,
    node: Node<'_>,
    name: &str,
    source: &str,
) -> bool {
    if matches!(node.kind(), "identifier" | "identifier_dollar_escaped")
        && node.utf8_text(source.as_bytes()).ok() == Some(name)
        && tree_walk::parent(node).is_none_or(|parent| {
            !field_contains_node(parent, "name", node)
                && !field_contains_node(parent, "property", node)
        })
        && !direct_identifier_shadowed_before(boundary, node, name, source)
    {
        return true;
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .any(|child| initializer_node_uses_param(boundary, child, name, source))
}

fn collect_nodes_in<'tree>(node: Node<'tree>, kinds: &[&str], nodes: &mut Vec<Node<'tree>>) {
    if kinds.contains(&node.kind()) {
        nodes.push(node);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_nodes_in(child, kinds, nodes);
    }
}

fn collect_nodes<'tree>(node: Node<'tree>, kind: &str, nodes: &mut Vec<Node<'tree>>) {
    if node.kind() == kind {
        nodes.push(node);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_nodes(child, kind, nodes);
    }
}

fn identifier_after<'tree>(
    node: Node<'tree>,
    name: &str,
    min_byte: usize,
    source: &str,
) -> Option<Node<'tree>> {
    if node.kind() == "identifier"
        && node.start_byte() >= min_byte
        && node.utf8_text(source.as_bytes()).ok() == Some(name)
    {
        return Some(node);
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find_map(|child| identifier_after(child, name, min_byte, source))
}

fn field_text(node: Node<'_>, field_name: &str, source: &str) -> Option<String> {
    node.child_by_field_name(field_name)
        .and_then(|child| child.utf8_text(source.as_bytes()).ok())
        .map(str::to_owned)
}

fn field_contains_node(parent: Node<'_>, field_name: &str, child: Node<'_>) -> bool {
    let mut cursor = parent.walk();
    parent
        .children_by_field_name(field_name, &mut cursor)
        .any(|field| same_node(field, child))
}

fn same_node(left: Node<'_>, right: Node<'_>) -> bool {
    left.kind() == right.kind()
        && left.start_byte() == right.start_byte()
        && left.end_byte() == right.end_byte()
}
