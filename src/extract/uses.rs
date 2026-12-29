use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use super::members::operator_name;
use super::{IdentifierReference, Location};

const OPERATORS: [&str; 20] = [
    "+", "-", "*", "/", "~/", "%", "|", "&", "^", "<<", ">>", ">>>", "<", ">", "<=", ">=", "~",
    "unary-", "[]", "[]=",
];

const TYPE_ONLY_PARENTS: &[&str] = &[
    "cast_pattern",
    "declaration",
    "extension_declaration",
    "extension_type_representation",
    "external_variable_declaration",
    "for_element",
    "for_statement",
    "formal_parameter",
    "function_signature",
    "function_type",
    "getter_signature",
    "initialized_variable_declaration",
    "interfaces",
    "normal_parameter_type",
    "operator_signature",
    "record_type_field",
    "setter_signature",
    "top_level_variable_declaration",
    "try_statement",
    "type_arguments",
    "type_cast",
    "type_parameter",
    "type_test",
    "typed_identifier",
    "variable_pattern",
];

/// Operator symbols and constructor calls that identifier references do not carry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MemberUses {
    pub(crate) operators: BTreeMap<&'static str, usize>,
    pub(crate) operators_in_own_body: Vec<(Location, usize)>,
    /// Types whose unnamed constructor may run, plus `new` and `_` for calls that name no type.
    pub(crate) constructed: BTreeSet<String>,
}

pub(super) struct OpenOperator {
    location: Location,
    symbol: &'static str,
    before: usize,
}

impl MemberUses {
    pub(super) fn record_node(&mut self, node: Node<'_>, parent: Option<Node<'_>>, source: &str) {
        match node.kind() {
            "additive_operator"
            | "multiplicative_operator"
            | "shift_operator"
            | "bitwise_operator"
            | "relational_operator" => self.operator(text(node, source)),
            "increment_operator" => self.operator(&text(node, source)[..1]),
            "unary_expression" => self.unary(node, source),
            "index_expression"
            | "null_aware_index_expression"
            | "cascade_index_expression"
            | "cascade_null_aware_index_expression" => {
                self.operator("[]");
            }
            "cascade_selector" if text(node, source).starts_with('[') => self.operator("[]"),
            "assignment_expression" => {
                if let Some(operator) = node.child_by_field_name("operator") {
                    self.compound(operator.kind());
                }
            }
            "assignable_expression" if node.child_by_field_name("index").is_some() => {
                self.operator("[]=");
                if !parent.is_some_and(is_plain_assignment) {
                    self.operator("[]");
                }
            }
            "cascade_section" => self.cascade_section(node, source),
            "enum_declaration" => self.enum_constants(node, source),
            "static_member_shorthand" if names_new(node) => self.construct("new"),
            "redirection" => self.redirection(node, parent, source),
            _ => {}
        }
    }

    pub(super) fn record_dot_shorthands(&mut self, references: &[IdentifierReference]) {
        for name in ["new", "_"] {
            if references.iter().any(|reference| reference.name == name) {
                self.construct(name);
            }
        }
    }

    pub(super) fn construct(&mut self, name: &str) {
        if !self.constructed.contains(name) {
            self.constructed.insert(name.to_owned());
        }
    }

    pub(super) fn open_operator(&self, method: Node<'_>, source: &str) -> Option<OpenOperator> {
        let signature = method.child_by_field_name("signature")?;
        let operator = signature
            .named_child(0)
            .filter(|child| child.kind() == "operator_signature")?;
        let name = operator_name(operator, source)?;
        let symbol = known_operator(&name)?;
        Some(OpenOperator {
            location: signature.start_position().into(),
            symbol,
            before: self.operators.get(symbol).copied().unwrap_or(0),
        })
    }

    pub(super) fn close_operator(&mut self, open: &OpenOperator) {
        let after = self.operators.get(open.symbol).copied().unwrap_or(0);
        self.operators_in_own_body
            .push((open.location, after - open.before));
    }

    fn operator(&mut self, symbol: &str) {
        if let Some(symbol) = known_operator(symbol) {
            *self.operators.entry(symbol).or_insert(0) += 1;
        }
    }

    fn compound(&mut self, assignment: &str) {
        if let Some(symbol) = assignment.strip_suffix('=') {
            self.operator(symbol);
        }
    }

    fn unary(&mut self, node: Node<'_>, source: &str) {
        let Some(operator) = node.child_by_field_name("operator") else {
            return;
        };
        match text(operator, source) {
            "~" => self.operator("~"),
            "-" if !negates_a_number(node) => self.operator("unary-"),
            _ => {}
        }
    }

    fn cascade_section(&mut self, node: Node<'_>, source: &str) {
        let mut cursor = node.walk();
        let mut indexed = false;
        for child in node.children(&mut cursor) {
            match child.kind() {
                "cascade_index_expression" | "cascade_null_aware_index_expression" => {
                    indexed = true;
                }
                "cascade_selector" => indexed = text(child, source).starts_with('['),
                kind if !child.is_named() && kind.ends_with('=') => {
                    self.compound(kind);
                    if indexed {
                        self.operator("[]=");
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    fn enum_constants(&mut self, node: Node<'_>, source: &str) {
        let (Some(name), Some(body)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("body"),
        ) else {
            return;
        };
        let mut cursor = body.walk();
        let unnamed = body
            .named_children(&mut cursor)
            .filter(|child| child.kind() == "enum_entry")
            .any(|entry| identifier_count(entry) == 1);
        if unnamed {
            self.construct(text(name, source));
        }
    }

    fn redirection(&mut self, node: Node<'_>, parent: Option<Node<'_>>, source: &str) {
        if identifier_count(node) > 0 {
            return;
        }
        let Some(declaration) = parent else {
            return;
        };
        let mut cursor = declaration.walk();
        let class = declaration
            .named_children(&mut cursor)
            .find(|child| child.kind().ends_with("constructor_signature"))
            .and_then(|signature| signature.child_by_field_name("name"));
        if let Some(class) = class {
            self.construct(text(class, source));
        }
    }
}

pub(super) fn may_run_an_unnamed_constructor(
    node: Node<'_>,
    parent: Node<'_>,
    type_only: bool,
    source: &str,
) -> bool {
    if !names_a_type(text(node, source)) {
        return false;
    }
    match parent.kind() {
        "object_pattern" | "extension_type_name" => return false,
        "constructor_invocation" if names_another_constructor(parent) => return false,
        "type" if type_only => return false,
        _ => {}
    }
    let after = source.get(node.end_byte()..).unwrap_or_default();
    let after = after.trim_start();
    let after = after.strip_prefix('?').unwrap_or(after);
    let Some(member) = after.strip_prefix('.') else {
        return true;
    };
    let member = member.trim_start();
    let name_end = member
        .find(|letter: char| !(letter.is_alphanumeric() || matches!(letter, '_' | '$')))
        .unwrap_or(member.len());
    matches!(&member[..name_end], "" | "new")
}

pub(super) fn is_type_only(node: Node<'_>, parent: Node<'_>) -> bool {
    match parent.kind() {
        "new_expression" | "const_object_expression" => names_another_constructor(parent),
        kind => node.kind() == "type" && TYPE_ONLY_PARENTS.contains(&kind),
    }
}

pub(crate) fn names_a_type(name: &str) -> bool {
    name.trim_start_matches(['_', '$'])
        .starts_with(|first: char| first.is_ascii_uppercase())
}

pub(super) fn may_be_named_after_a_dot(node: Node<'_>, source: &str) -> bool {
    let before = source.get(..node.start_byte()).unwrap_or_default();
    let before = before.trim_end();
    before.ends_with('.')
        || before.ends_with("*/")
        || before
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.contains("//"))
}

fn names_new(node: Node<'_>) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| child.kind() == "new")
}

fn names_another_constructor(call: Node<'_>) -> bool {
    call.child_by_field_name("constructor")
        .is_some_and(|constructor| constructor.kind() != "new")
}

fn known_operator(symbol: &str) -> Option<&'static str> {
    OPERATORS.into_iter().find(|known| *known == symbol)
}

fn is_plain_assignment(parent: Node<'_>) -> bool {
    parent.kind() == "assignment_expression"
        && parent
            .child_by_field_name("operator")
            .is_some_and(|operator| operator.kind() == "=")
}

fn negates_a_number(node: Node<'_>) -> bool {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).any(|child| {
        matches!(
            child.kind(),
            "decimal_integer_literal" | "decimal_floating_point_literal" | "hex_integer_literal"
        )
    })
}

fn identifier_count(node: Node<'_>) -> usize {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| child.kind() == "identifier")
        .count()
}

fn text<'source>(node: Node<'_>, source: &'source str) -> &'source str {
    source.get(node.byte_range()).unwrap_or_default()
}
