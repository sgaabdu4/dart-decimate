use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use tree_sitter::Node;

use super::{visit_named, visit_named_with_ancestors};
use crate::dart_parser::parse_dart_source_lossy;

const WIDGET_SOURCE: &str = r"
import 'package:flutter/material.dart';

class Counter extends StatefulWidget {
  const Counter({super.key, required this.title, this.onDone});
  final String title;
  final VoidCallback? onDone;
  @override
  State<Counter> createState() => _CounterState();
}

class _CounterState extends State<Counter> {
  @override
  Widget build(BuildContext context) {
    final (label, count) = (widget.title, 1);
    return Column(children: [
      for (final item in items) if (item case Item(:final name)) Text('$name ${label}'),
      Builder(builder: (context) => switch (count) { 1 => const Text('one'), _ => Text(.empty()) }),
    ]);
  }
}
";

const BROKEN_SOURCES: &[&str] = &[
    "class A { void b() { final x = ; foo(",
    "class A extends StatelessWidget { Widget build(context) => Column(children: [Text('a') Text('b')]) }",
    "void f() { if (a) { return } }",
];

#[test]
fn carried_ancestors_match_the_parser_for_every_node() -> Result<(), Box<dyn Error>> {
    let mut sources = vec![WIDGET_SOURCE.to_owned()];
    sources.extend(BROKEN_SOURCES.iter().map(|source| (*source).to_owned()));
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in files_under(&root.join("tests"))?
        .into_iter()
        .chain(files_under(&root.join("src"))?)
    {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("dart") => sources.push(fs::read_to_string(&path)?),
            Some("rs") => sources.extend(raw_strings(&fs::read_to_string(&path)?)),
            _ => {}
        }
    }

    let mut checked = 0;
    let mut empty = 0;
    for source in &sources {
        let parsed = parse_dart_source_lossy(Path::new("lib/source.dart"), source)?;
        let tree_root = parsed.tree().root_node();
        let mut expected = Vec::new();
        visit_named(tree_root, &mut |node| expected.push(node.id()));
        let mut visited = Vec::new();
        visit_named_with_ancestors(tree_root, &mut |node, ancestors| {
            visited.push(node.id());
            empty += usize::from(node.start_byte() == node.end_byte());
            assert_eq!(ancestors, parser_ancestors(node), "{node:?} in {source}");
        });
        assert_eq!(visited, expected, "{source}");
        checked += visited.len();

        // A walk that starts inside the tree reaches the root all the same.
        let mut cursor = tree_root.walk();
        for child in tree_root.named_children(&mut cursor) {
            visit_named_with_ancestors(child, &mut |node, ancestors| {
                assert_eq!(ancestors, parser_ancestors(node), "{node:?} in {source}");
            });
        }
    }

    assert!(checked > 10_000, "only {checked} nodes");
    assert!(empty > 0, "no empty node was checked");
    Ok(())
}

fn parser_ancestors(node: Node<'_>) -> Vec<Node<'_>> {
    let mut chain = std::iter::successors(node.parent(), Node::parent).collect::<Vec<_>>();
    chain.reverse();
    chain
}

fn files_under(directory: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(files_under(&path)?);
        } else {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// The raw string literals of a Rust file, which is where the tests keep Dart.
fn raw_strings(file: &str) -> Vec<String> {
    let mut strings = Vec::new();
    for hashes in ["", "#", "##"] {
        let open = format!("r{hashes}\"");
        let close = format!("\"{hashes}");
        let mut rest = file;
        while let Some((_, after)) = rest.split_once(&open) {
            let Some((string, after)) = after.split_once(&close) else {
                break;
            };
            strings.push(string.to_owned());
            rest = after;
        }
    }
    strings
}
