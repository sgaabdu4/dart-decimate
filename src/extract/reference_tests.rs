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
