use super::{ExtractError, extract_dart_source};

#[test]
fn raw_adjacent_string_segment_does_not_suppress_later_interpolation() -> Result<(), ExtractError> {
    let source = "\
void boot(String _ignored, String _used) {
  print(r'$_ignored' '$_used');
}
";

    let extracted = extract_dart_source("lib/interpolation.dart", source)?;
    let references = extracted
        .references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>();

    assert!(references.contains(&"_used"));
    assert!(!references.contains(&"_ignored"));

    Ok(())
}

#[test]
fn braced_interpolation_references_are_not_duplicated() -> Result<(), ExtractError> {
    let source = "\
void boot(String suffix) {
  print('${suffix.toUpperCase()} $suffix');
}
";

    let extracted = extract_dart_source("lib/interpolation.dart", source)?;
    let references = extracted
        .references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        references
            .iter()
            .filter(|reference| **reference == "suffix")
            .count(),
        2
    );
    assert_eq!(
        references
            .iter()
            .filter(|reference| **reference == "toUpperCase")
            .count(),
        1
    );

    Ok(())
}

#[test]
fn braced_interpolation_ignores_comment_identifiers() -> Result<(), ExtractError> {
    let source = "\
void boot(String value, String _block, String _line) {
  print('''${/* _block */ value} ${value // _line
}''');
}
";

    let extracted = extract_dart_source("lib/interpolation.dart", source)?;
    let references = extracted
        .references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        references
            .iter()
            .filter(|reference| **reference == "value")
            .count(),
        2
    );
    assert!(!references.contains(&"_block"));
    assert!(!references.contains(&"_line"));

    Ok(())
}

#[test]
fn braced_interpolation_ignores_declaration_identifiers() -> Result<(), ExtractError> {
    let source = "\
void boot(String value, String arg, String _unused) {
  print('${((String _unused) => value)(arg)}');
}
";

    let extracted = extract_dart_source("lib/interpolation.dart", source)?;
    let references = extracted
        .references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>();

    assert!(references.contains(&"value"));
    assert!(references.contains(&"arg"));
    assert!(!references.contains(&"_unused"));

    Ok(())
}

#[test]
fn annotations_of_directives_reference_what_they_name() -> Result<(), Box<dyn std::error::Error>> {
    let file = extract_dart_source(
        "lib/main.dart",
        "@Marker.on('use $kName')\nimport 'a.dart' show Shown;\n@Marker('use $kPart')\npart 'b.dart';\n",
    )?;
    let names = file
        .references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Marker", "on", "kName", "Marker", "kPart"]);
    Ok(())
}

#[test]
fn a_call_of_new_runs_the_unnamed_constructor() -> Result<(), ExtractError> {
    for call in [
        "Pair.new()",
        "Pair<int>.new()",
        "p.Pair.new()",
        "p.Pair<int>.new()",
        "new Pair.new()",
        "const Pair.new()",
        "const p.Pair<int>.new()",
        "Pair /* a */ . /* b */ new()",
    ] {
        let uses = uses_of(call)?;
        assert!(uses.constructed.contains("Pair"), "{call}");
        assert!(!uses.constructed.contains("p"), "{call}");
    }
    for call in ["Pair<int>.of()", "const Pair<int>.of()", "new p.Pair.of()"] {
        assert!(!uses_of(call)?.constructed.contains("Pair"), "{call}");
    }
    Ok(())
}

#[test]
fn a_new_without_a_type_is_noted_wherever_it_stands() -> Result<(), ExtractError> {
    for body in [
        "[if (b) .new()]",
        "[if (b) A.of() else .new()]",
        "[for (var i in l) .new()]",
        "g(/* a */ .new())",
        "a ??.new()",
        "a + .new()",
        ". new()",
    ] {
        assert!(uses_of(body)?.constructed.contains("new"), "{body}");
    }
    Ok(())
}

#[test]
fn a_null_aware_index_in_a_cascade_is_noted() -> Result<(), ExtractError> {
    for (body, read, write) in [
        ("a..b?[0]", true, false),
        ("a..b?[0] = 1", true, true),
        ("a..b?[0] += 1", true, true),
        ("a..b()?[0] = 1", true, true),
        ("a..b?.c?[0] = 1", true, true),
    ] {
        let operators = uses_of(body)?.operators;
        assert_eq!(operators.contains_key("[]"), read, "{body}");
        assert_eq!(operators.contains_key("[]="), write, "{body}");
    }
    Ok(())
}

#[test]
fn a_call_of_the_constructor_underscore_is_noted_behind_a_comment() -> Result<(), ExtractError> {
    for body in ["A._()", "A./* a */_()", "A. // a\n _()", "A.\n_"] {
        assert!(uses_of(body)?.constructed.contains("_"), "{body}");
    }
    assert!(!uses_of("l.map((_) => 1)")?.constructed.contains("_"));
    Ok(())
}

fn uses_of(expression: &str) -> Result<super::MemberUses, ExtractError> {
    let source = format!("void main() {{\n  final it = {expression};\n}}\n");
    Ok(extract_dart_source("lib/main.dart", &source)?.uses)
}
