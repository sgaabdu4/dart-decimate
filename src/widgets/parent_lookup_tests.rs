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
