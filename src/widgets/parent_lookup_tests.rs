use std::error::Error;
use std::path::Path;

use super::{parse_tree, widget_file_facts};
use crate::tree_walk::parent_lookups;

#[test]
fn a_deep_widget_is_read_without_asking_for_parents_node_by_node() -> Result<(), Box<dyn Error>> {
    const DEPTH: usize = 100;
    let source = format!(
        "class Deep extends StatefulWidget {{
  const Deep({{super.key, required this.title, required this.unused}});
  final String title;
  final String unused;
  State<Deep> createState() => _DeepState();
}}
class _DeepState extends State<Deep> {{
  Widget build(BuildContext context) => {}Text(widget.title){};
}}
class Label extends StatelessWidget {{
  const Label({{super.key, required this.text}});
  final String text;
  Widget build(BuildContext context) => {}Text(text){};
}}
",
        "Padding(child: ".repeat(DEPTH),
        ")".repeat(DEPTH),
        "Padding(child: ".repeat(DEPTH),
        ")".repeat(DEPTH),
    );
    let path = Path::new("lib/deep.dart");

    let before = parent_lookups();
    let parsed = parse_tree(path, &source)?;
    let facts = widget_file_facts(path, parsed.tree().root_node(), parsed.source(), true);
    let lookups = parent_lookups() - before;

    let unused = facts
        .findings
        .unused_params
        .iter()
        .map(|finding| finding.param_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(unused, ["unused"]);
    assert!(lookups < 100, "{lookups} parent lookups");
    Ok(())
}

#[test]
fn widget_code_never_asks_the_parser_for_a_parent_directly() -> Result<(), Box<dyn Error>> {
    let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![source_root.join("widgets.rs")];
    for entry in std::fs::read_dir(source_root.join("widgets"))? {
        files.push(entry?.path());
    }

    let mut direct = Vec::new();
    for file in files {
        let name = file.file_name().and_then(std::ffi::OsStr::to_str);
        if name.is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs")) {
            continue;
        }
        for (index, line) in std::fs::read_to_string(&file)?.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if code.contains(".parent()") || code.contains("Node::parent") {
                direct.push(format!("{}:{}", file.display(), index + 1));
            }
        }
    }

    assert!(
        direct.is_empty(),
        "use tree_walk::parent, which is counted: {direct:#?}"
    );
    Ok(())
}
