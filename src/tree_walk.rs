//! Walks over a parse tree.
//!
//! Asking the parser for a parent starts at the root each time, so a loop over
//! `parent()` costs more the deeper a node sits. A walk that needs ancestors
//! carries them along instead.

#[cfg(test)]
use std::cell::Cell;

use tree_sitter::Node;

/// Visits `node` and every named node below it, each before its children.
pub(crate) fn visit_named(node: Node<'_>, visitor: &mut impl FnMut(Node<'_>)) {
    visitor(node);
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_named(child, visitor);
    }
}

/// Visits the nodes of [`visit_named`] in the same order and hands each one its
/// ancestors, from the root down to its parent.
pub(crate) fn visit_named_with_ancestors<'tree>(
    start: Node<'tree>,
    visitor: &mut impl FnMut(Node<'tree>, &[Node<'tree>]),
) {
    let mut chain = ancestors(start);
    let above_start = chain.len();
    let mut cursor = start.walk();
    loop {
        let node = cursor.node();
        let visited = chain.len() == above_start || node.is_named();
        if visited {
            if node.start_byte() == node.end_byte() {
                // The parser can name another parent for an empty node than
                // the one it is listed under, and its answer is the one used.
                visitor(node, &ancestors(node));
            } else {
                visitor(node, &chain);
            }
            if cursor.goto_first_child() {
                chain.push(node);
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if chain.len() == above_start {
                return;
            }
            cursor.goto_parent();
            chain.pop();
        }
    }
}

/// The parent of `node` as the parser names it. It costs a walk from the root.
pub(crate) fn parent(node: Node<'_>) -> Option<Node<'_>> {
    #[cfg(test)]
    PARENT_LOOKUPS.set(PARENT_LOOKUPS.get() + 1);

    node.parent()
}

/// The ancestors of `node` from its parent up, each asked for only when reached.
pub(crate) fn upward(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut below = node;
    std::iter::from_fn(move || {
        below = parent(below)?;
        Some(below)
    })
}

fn ancestors(node: Node<'_>) -> Vec<Node<'_>> {
    let mut chain = upward(node).collect::<Vec<_>>();
    chain.reverse();
    chain
}

/// Whether one of `ancestors` is of one of `kinds`.
pub(crate) fn has_ancestor_kind(ancestors: &[Node<'_>], kinds: &[&str]) -> bool {
    ancestors
        .iter()
        .any(|ancestor| kinds.contains(&ancestor.kind()))
}

#[cfg(test)]
thread_local! {
    static PARENT_LOOKUPS: Cell<usize> = const { Cell::new(0) };
}

/// How often this thread has asked the parser for a parent.
#[cfg(test)]
pub(crate) fn parent_lookups() -> usize {
    PARENT_LOOKUPS.get()
}

#[cfg(test)]
mod tests;
