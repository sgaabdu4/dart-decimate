use tree_sitter::Node;

use super::{
    ClassSupertypes, ConstructorForm, MemberDeclaration, MemberKind,
    collect_direct_identifier_children, collect_named_fields, declared_return_type, field_text,
    find_first_named_descendant, find_first_named_descendant_in, first_identifier_text,
};

pub(super) fn push_class_like_members(
    members: &mut Vec<MemberDeclaration>,
    class_supertypes: &mut Vec<ClassSupertypes>,
    node: Node<'_>,
    source: &str,
) {
    let mut cursor = node.walk();
    let application = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "mixin_application_class");
    if let Some(application) = application {
        push_mixin_application(class_supertypes, application, source);
        return;
    }
    let Some(owner) = declaration_owner_name(node, source) else {
        return;
    };
    let start = members.len();
    push_declaring_parameters(members, &owner, node, source);
    let body = node.child_by_field_name("body");
    if let Some(body) = body {
        collect_class_like_members(members, &owner, body, source);
    }
    if node.kind() == "extension_type_declaration" || primary_constructor(node).is_some() {
        for member in &mut members[start..] {
            if member.constructor.is_some() {
                member.constructor = Some(ConstructorForm::Secondary);
            }
        }
    }
    let header_end = body.map_or_else(|| node.end_byte(), |body| body.start_byte());
    let header = header_without_parameters(node, header_end, source);
    let supertypes = header_supertypes(owner, &header);
    let annotated = header_is_annotated(&header);
    if annotated {
        for member in &mut members[start..] {
            member.contract = true;
        }
    }
    let extends_a_type = node.kind() != "extension_declaration";
    if extends_a_type && (annotated || supertypes.has_clauses()) {
        class_supertypes.push(supertypes);
    }
}

fn header_without_parameters(node: Node<'_>, end: usize, source: &str) -> String {
    let parameters = primary_constructor(node)
        .and_then(|constructor| constructor.child_by_field_name("parameters"));
    let (before, after) = parameters.map_or((end, end), |parameters| {
        (parameters.start_byte(), parameters.end_byte())
    });
    let header = [
        source.get(node.start_byte()..before),
        source.get(after..end),
    ];
    header
        .map(Option::unwrap_or_default)
        .join(" ")
        .trim_end_matches(';')
        .to_owned()
}

pub(crate) fn primary_constructor(class: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = class.walk();
    class
        .named_children(&mut cursor)
        .find(|child| child.kind() == "primary_constructor")
}

pub(crate) struct DeclaringParameter<'tree> {
    pub(crate) constructor: Node<'tree>,
    pub(crate) parameter: Node<'tree>,
    pub(crate) name: Node<'tree>,
}

pub(crate) fn declaring_parameters<'tree>(
    class: Node<'tree>,
    source: &str,
) -> Vec<DeclaringParameter<'tree>> {
    let Some(constructor) = primary_constructor(class) else {
        return Vec::new();
    };
    let Some(list) = constructor.child_by_field_name("parameters") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut stack = vec![list];
    while let Some(node) = stack.pop() {
        if node.kind() == "formal_parameter" {
            if declares_field(node, source)
                && let Some(name) = node.child_by_field_name("name")
            {
                found.push(DeclaringParameter {
                    constructor,
                    parameter: node,
                    name,
                });
            }
            continue;
        }
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
    found.sort_by_key(|parameter| parameter.name.start_byte());
    found
}

fn declares_field(parameter: Node<'_>, source: &str) -> bool {
    parameter.utf8_text(source.as_bytes()).is_ok_and(|text| {
        text.split_whitespace()
            .find(|word| !matches!(*word, "required" | "covariant"))
            .is_some_and(|word| matches!(word, "final" | "var"))
    })
}

fn push_declaring_parameters(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    class: Node<'_>,
    source: &str,
) {
    for declaring in declaring_parameters(class, source) {
        let Ok(name) = declaring.name.utf8_text(source.as_bytes()) else {
            continue;
        };
        members.push(MemberDeclaration {
            owner: owner.to_owned(),
            kind: MemberKind::Field,
            name: name.to_owned(),
            return_type: None,
            contract: member_is_annotated(declaring.parameter, source),
            has_body: true,
            constructor: None,
            location: declaring.name.start_position().into(),
        });
    }
}

fn push_mixin_application(
    class_supertypes: &mut Vec<ClassSupertypes>,
    node: Node<'_>,
    source: &str,
) {
    let flat = without_type_arguments(node.utf8_text(source.as_bytes()).unwrap_or_default());
    if let Some((owner, rest)) = flat.split_once('=')
        && let Some(owner) = owner.split_whitespace().next_back()
    {
        let header = format!("extends {}", rest.trim_end().trim_end_matches(';'));
        class_supertypes.push(header_supertypes(owner.to_owned(), &header));
    }
}

pub(super) fn push_type_alias_target(
    class_supertypes: &mut Vec<ClassSupertypes>,
    node: Node<'_>,
    source: &str,
) {
    let mut cursor = node.walk();
    if !node.children(&mut cursor).any(|child| child.kind() == "=") {
        return;
    }
    let owner = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "type_identifier")
        .and_then(|child| child.utf8_text(source.as_bytes()).ok());
    let target = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "type")
        .and_then(|child| child.utf8_text(source.as_bytes()).ok())
        .map(without_type_arguments)
        .filter(|text| {
            !text.trim_start().starts_with('(')
                && !text
                    .split_whitespace()
                    .any(|word| word.starts_with("Function"))
        })
        .and_then(|text| {
            text.split_whitespace()
                .next()
                .map(|word| word.trim_end_matches('?').to_owned())
        })
        .filter(|word| !word.is_empty());
    if let (Some(owner), Some(target)) = (owner, target) {
        class_supertypes.push(ClassSupertypes {
            owner: owner.to_owned(),
            names: vec![target],
            mixins: Vec::new(),
            implemented: Vec::new(),
            constraints: Vec::new(),
        });
    }
}

fn without_type_arguments(text: &str) -> String {
    let mut flat = String::new();
    let mut depth = 0_usize;
    for character in text.chars() {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => flat.push(character),
            _ => {}
        }
    }
    flat
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    Extends,
    With,
    Implements,
    On,
}

fn header_supertypes(owner: String, header: &str) -> ClassSupertypes {
    let flat = without_type_arguments(header);
    let mut supertypes = ClassSupertypes {
        owner,
        names: Vec::new(),
        mixins: Vec::new(),
        implemented: Vec::new(),
        constraints: Vec::new(),
    };
    let mut clause = None;
    for word in flat.split(|character: char| character.is_whitespace() || character == ',') {
        match word {
            "extends" => clause = Some(Clause::Extends),
            "with" => clause = Some(Clause::With),
            "implements" => clause = Some(Clause::Implements),
            "on" => clause = Some(Clause::On),
            "" => {}
            _ => {
                let name = word.trim_end_matches('?');
                let list = match clause {
                    Some(Clause::Extends) => &mut supertypes.names,
                    Some(Clause::With) => &mut supertypes.mixins,
                    Some(Clause::Implements) => &mut supertypes.implemented,
                    Some(Clause::On) => &mut supertypes.constraints,
                    None => continue,
                };
                if !name.is_empty() {
                    list.push(name.to_owned());
                }
            }
        }
    }
    supertypes
}

fn header_is_annotated(header: &str) -> bool {
    header.trim_start().starts_with('@')
        || header.split_whitespace().any(|word| word.starts_with('@'))
}

fn member_is_annotated(node: Node<'_>, source: &str) -> bool {
    source
        .get(node.start_byte()..)
        .is_some_and(|text| text.trim_start().starts_with('@'))
        || node
            .prev_sibling()
            .is_some_and(|sibling| sibling.kind() == "annotation")
}

fn declaration_owner_name(node: Node<'_>, source: &str) -> Option<String> {
    if node.kind() == "class_declaration" {
        return field_text(node, "name", source).or_else(|| {
            find_first_named_descendant(node, "mixin_application_class")
                .and_then(|child| first_identifier_text(child, source))
        });
    }
    node.child_by_field_name("name")
        .and_then(|child| first_identifier_text(child, source))
        .or_else(|| field_text(node, "name", source))
        .or_else(|| unnamed_extension_owner(node, source))
}

const UNNAMED_EXTENSION_PREFIX: &str = "extension on ";

fn unnamed_extension_owner(node: Node<'_>, source: &str) -> Option<String> {
    let on = node
        .child_by_field_name("class")
        .filter(|_| node.kind() == "extension_declaration")?
        .utf8_text(source.as_bytes())
        .ok()?;
    let on = on.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!("{UNNAMED_EXTENSION_PREFIX}{on}"))
}

pub(crate) fn is_unnamed_extension(owner: &str) -> bool {
    owner.starts_with(UNNAMED_EXTENSION_PREFIX)
}

fn collect_class_like_members(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    body: Node<'_>,
    source: &str,
) {
    let mut cursor = body.walk();
    for child in body.named_children(&mut cursor) {
        match child.kind() {
            "enum_entry" => push_member(members, owner, MemberKind::EnumConstant, child, source),
            "member_declaration" => push_class_member(members, owner, child, source),
            _ => {}
        }
    }
}

fn push_class_member(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    node: Node<'_>,
    source: &str,
) {
    let start = members.len();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "declaration" => push_bodyless_member(members, owner, child, source),
            "method_declaration" => push_method_member(members, owner, child, source),
            _ => {}
        }
    }
    if member_is_annotated(node, source) {
        for member in &mut members[start..] {
            member.contract = true;
        }
    }
}

fn push_bodyless_member(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    node: Node<'_>,
    source: &str,
) {
    if let Some(kind) = member_signature_kind(node) {
        push_signature_member(members, owner, kind, (node, false), source);
        return;
    }

    let mut names = Vec::new();
    collect_member_field_names(node, source, &mut names);
    members.extend(names.into_iter().map(|name| MemberDeclaration {
        owner: owner.to_owned(),
        kind: MemberKind::Field,
        name,
        return_type: None,
        contract: false,
        has_body: true,
        constructor: None,
        location: node.start_position().into(),
    }));
}

fn push_method_member(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    node: Node<'_>,
    source: &str,
) {
    let Some(signature) = node.child_by_field_name("signature") else {
        return;
    };
    let Some(kind) = member_signature_kind(signature) else {
        return;
    };
    push_signature_member(members, owner, kind, (signature, true), source);
}

fn member_signature_kind(node: Node<'_>) -> Option<MemberKind> {
    find_first_named_descendant_in(node, SIGNATURE_KINDS).and_then(|signature| {
        match signature.kind() {
            "constant_constructor_signature"
            | "constructor_signature"
            | "factory_constructor_signature"
            | "redirecting_factory_constructor_signature" => Some(MemberKind::Constructor),
            "operator_signature" => Some(MemberKind::Operator),
            "getter_signature" => Some(MemberKind::Getter),
            "setter_signature" => Some(MemberKind::Setter),
            "function_signature" => Some(MemberKind::Method),
            _ => None,
        }
    })
}

fn push_signature_member(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    kind: MemberKind,
    (node, has_body): (Node<'_>, bool),
    source: &str,
) {
    let Some(signature) = find_member_signature_node(node) else {
        return;
    };
    let name = match kind {
        MemberKind::Constructor => constructor_signature_name(signature, owner, source),
        MemberKind::Operator => operator_name(signature, source),
        _ => field_text(signature, "name", source)
            .map(|name| member_name_without_owner(&name, owner)),
    };
    if let Some(name) = name {
        let return_type = (kind == MemberKind::Method)
            .then(|| declared_return_type(signature, source))
            .flatten();
        members.push(MemberDeclaration {
            owner: owner.to_owned(),
            kind,
            name,
            return_type,
            contract: false,
            has_body,
            constructor: (kind == MemberKind::Constructor).then(|| constructor_form(signature)),
            location: node.start_position().into(),
        });
    }
}

pub(super) fn operator_name(signature: Node<'_>, source: &str) -> Option<String> {
    let name = field_text(signature, "operator", source)?;
    let takes_nothing = signature
        .child_by_field_name("parameters")
        .is_some_and(|parameters| {
            let mut cursor = parameters.walk();
            !parameters
                .named_children(&mut cursor)
                .any(|child| child.kind() == "formal_parameter")
        });
    Some(if name == "-" && takes_nothing {
        "unary-".to_owned()
    } else {
        name
    })
}

fn constructor_form(signature: Node<'_>) -> ConstructorForm {
    if signature.kind().contains("factory") {
        ConstructorForm::Factory
    } else {
        ConstructorForm::Generative
    }
}

fn find_member_signature_node(node: Node<'_>) -> Option<Node<'_>> {
    if SIGNATURE_KINDS.contains(&node.kind()) {
        return Some(node);
    }
    find_first_named_descendant_in(node, SIGNATURE_KINDS)
}

fn constructor_signature_name(signature: Node<'_>, owner: &str, source: &str) -> Option<String> {
    let mut cursor = signature.walk();
    let mut parts = signature
        .children_by_field_name("name", &mut cursor)
        .filter(|child| matches!(child.kind(), "identifier" | "new"))
        .filter_map(|child| child.utf8_text(source.as_bytes()).ok())
        .map(str::to_owned);
    let first = parts.next()?;
    let name = parts.last().unwrap_or(first);
    Some(member_name_without_owner(&name, owner))
}

const SIGNATURE_KINDS: &[&str] = &[
    "constant_constructor_signature",
    "constructor_signature",
    "factory_constructor_signature",
    "redirecting_factory_constructor_signature",
    "operator_signature",
    "getter_signature",
    "setter_signature",
    "function_signature",
];

fn push_member(
    members: &mut Vec<MemberDeclaration>,
    owner: &str,
    kind: MemberKind,
    node: Node<'_>,
    source: &str,
) {
    if let Some(name) = field_text(node, "name", source) {
        members.push(MemberDeclaration {
            owner: owner.to_owned(),
            kind,
            name,
            return_type: None,
            contract: false,
            has_body: true,
            constructor: None,
            location: node.start_position().into(),
        });
    }
}

fn collect_member_field_names(node: Node<'_>, source: &str, names: &mut Vec<String>) {
    collect_named_fields(
        node,
        source,
        &["static_final_declaration", "initialized_identifier"],
        names,
    );
    if names.is_empty()
        && let Some(identifier_list) = find_first_named_descendant(node, "identifier_list")
    {
        collect_direct_identifier_children(identifier_list, source, names);
    }
}

fn member_name_without_owner(name: &str, owner: &str) -> String {
    name.strip_prefix(owner)
        .and_then(|rest| rest.strip_prefix('.'))
        .unwrap_or(name)
        .to_owned()
}
