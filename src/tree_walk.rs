//! Walks over a parse tree.

use tree_sitter::Node;

/// Visits `node` and every named node below it, each before its children.
pub(crate) fn visit_named(node: Node<'_>, visitor: &mut impl FnMut(Node<'_>)) {
    visitor(node);
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_named(child, visitor);
    }
}
