use std::error::Error;
use std::fs;

use super::analyze_file;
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
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("deep.dart");
    fs::write(&path, source)?;

    let before = parent_lookups();
    let facts = analyze_file(&path)?;
    let lookups = parent_lookups() - before;

    let unused = facts
        .findings
        .unused_params
        .iter()
        .map(|finding| finding.param_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(unused, ["unused"]);
    assert!(lookups < 50, "{lookups} parent lookups");
    Ok(())
}
