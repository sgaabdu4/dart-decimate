use dart_decimate::cli::run_from;
use serde_json::Value;

use crate::cli_dupes::write;

#[test]
fn dupes_collapses_copied_local_package_mirrors_to_canonical_source_clone()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    let source = pagination_clone_source();
    write(&fixture, "functions/shared/pubspec.yaml", "name: shared\n")?;
    write(&fixture, "functions/shared/lib/pagination.dart", source)?;
    for function in ["delete_user", "squad_operations"] {
        write(
            &fixture,
            &format!("functions/{function}/shared/pubspec.yaml"),
            "name: shared\n",
        )?;
        write(
            &fixture,
            &format!("functions/{function}/shared/lib/pagination.dart"),
            source,
        )?;
    }
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "dupes",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--min-lines",
            "8",
            "--min-tokens",
            "20",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["summary"]["code_duplications"], 1);
    let Some(instances) = json["clone_groups"][0]["instances"].as_array() else {
        panic!("clone group instances array");
    };
    assert_eq!(instances.len(), 2);
    assert!(instances.iter().all(|instance| {
        instance["path"] == "functions/shared/lib/pagination.dart"
            && instance["start_line"].as_u64().is_some_and(|line| line > 1)
    }));
    assert!(instances.iter().all(|instance| {
        !instance["path"].as_str().is_some_and(|path| {
            path.contains("/delete_user/") || path.contains("/squad_operations/")
        })
    }));

    Ok(())
}

#[test]
fn dupes_skip_local_rechecks_after_copied_package_canonicalization()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    let source = pagination_clone_source();
    write(&fixture, "functions/shared/pubspec.yaml", "name: shared\n")?;
    write(&fixture, "functions/shared/lib/pagination.dart", source)?;
    for function in ["delete_user", "squad_operations"] {
        write(
            &fixture,
            &format!("functions/{function}/shared/pubspec.yaml"),
            "name: shared\n",
        )?;
        write(
            &fixture,
            &format!("functions/{function}/shared/lib/pagination.dart"),
            source,
        )?;
    }
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "dupes",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--min-lines",
            "8",
            "--min-tokens",
            "20",
            "--skip-local",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["summary"]["code_duplications"], 0);
    assert_eq!(json["clone_groups"].as_array().map(Vec::len), Some(0));

    Ok(())
}

#[test]
fn dupes_collapses_shifted_copied_package_mirrors_to_canonical_source_ranges()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    let source = pagination_clone_source();
    write(&fixture, "functions/shared/pubspec.yaml", "name: shared\n")?;
    write(&fixture, "functions/shared/lib/pagination.dart", source)?;
    for function in ["delete_user", "squad_operations"] {
        write(
            &fixture,
            &format!("functions/{function}/shared/pubspec.yaml"),
            "name: shared\n",
        )?;
        write(
            &fixture,
            &format!("functions/{function}/shared/lib/pagination.dart"),
            &format!("// mirrored package header\n{source}"),
        )?;
    }
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "dupes",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--min-lines",
            "8",
            "--min-tokens",
            "20",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["summary"]["code_duplications"], 1);
    let Some(instances) = json["clone_groups"][0]["instances"].as_array() else {
        panic!("clone group instances array");
    };
    assert_eq!(instances.len(), 2);
    assert!(
        instances
            .iter()
            .all(|instance| instance["path"] == "functions/shared/lib/pagination.dart")
    );
    let starts = instances
        .iter()
        .map(|instance| {
            let Some(line) = instance["start_line"].as_u64() else {
                panic!("clone instance start_line number");
            };
            line
        })
        .collect::<Vec<_>>();
    assert_eq!(starts, vec![2, 15]);

    Ok(())
}

fn pagination_clone_source() -> &'static str {
    r"Future<List<String>> fetchAllRowIds(Pages pages) async {
  final values = <String>[];
  var cursor = '';
  do {
    final page = await pages.list(cursor: cursor);
    for (final row in page.rows) {
      values.add(row.id);
    }
    cursor = page.nextCursor;
  } while (cursor.isNotEmpty);
  return values;
}

Future<List<String>> fetchAllFieldValues(Pages pages) async {
  final values = <String>[];
  var cursor = '';
  do {
    final page = await pages.list(cursor: cursor);
    for (final row in page.rows) {
      values.add(row.id);
    }
    cursor = page.nextCursor;
  } while (cursor.isNotEmpty);
  return values;
}
"
}
