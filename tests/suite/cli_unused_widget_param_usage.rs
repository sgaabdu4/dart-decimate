use dart_decimate::cli::run_from;
use serde_json::Value;

use crate::cli_unused_widget_param::{assert_no_widget_target, assert_widget_param_for, write};

#[test]
fn check_counts_pattern_reads_and_view_data_forwarding_as_usage()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        r"
import 'widgets.dart';

void main() {
  PatternDisplay(value: 'ok');
  ForwardingPanel(items: const ['a'], height: 240, suffix: 'kg', unused: 'x');
}
",
    )?;
    write(
        &fixture,
        "lib/widgets.dart",
        r"
class PatternDisplay extends StatelessWidget {
  const PatternDisplay({super.key, required this.value});
  final String value;
  Widget build(BuildContext context) {
    final PatternDisplay(:value) = this;
    return Text(value);
  }
}

class ForwardingPanel extends StatefulWidget {
  const ForwardingPanel({
    super.key,
    required this.items,
    required this.height,
    required this.suffix,
    required this.unused,
  });
  final List<String> items;
  final double height;
  final String suffix;
  final String unused;
  State<ForwardingPanel> createState() => _ForwardingPanelState();
}

class _ForwardingPanelState extends State<ForwardingPanel> {
  Widget build(BuildContext context) {
    return ForwardedBody(
      viewData: ForwardedViewData.fromOwner(
        selectedIndex: 0,
        source: widget,
      ),
    );
  }
}

class ForwardedViewData {
  ForwardedViewData.fromOwner({
    required this.selectedIndex,
    required ForwardingPanel source,
  })  : items = source.items,
        height = source.height,
        suffix = source.suffix;
  final int selectedIndex;
  final List<String> items;
  final double height;
  final String suffix;
}

class ForwardedBody extends StatelessWidget {
  const ForwardedBody({super.key, required this.viewData});
  final ForwardedViewData viewData;
  Widget build(BuildContext context) => Text('${viewData.items.length}${viewData.suffix}');
}
",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "check",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["verdict"], "pass");
    assert_no_widget_target(&json, "PatternDisplay.value");
    assert_no_widget_target(&json, "ForwardingPanel.items");
    assert_no_widget_target(&json, "ForwardingPanel.height");
    assert_no_widget_target(&json, "ForwardingPanel.suffix");
    assert_widget_param_for(&json, "ForwardingPanel.unused");

    Ok(())
}

#[test]
fn check_forwarded_usage_matches_the_read_constructor_parameter()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        r"
import 'widgets.dart';

void main() {
  ForwardingPanel(items: const ['a'], unused: 'x');
}
",
    )?;
    write(
        &fixture,
        "lib/widgets.dart",
        r"
class ForwardingPanel extends StatefulWidget {
  const ForwardingPanel({super.key, required this.items, required this.unused});
  final List<String> items;
  final String unused;
  State<ForwardingPanel> createState() => _ForwardingPanelState();
}

class _ForwardingPanelState extends State<ForwardingPanel> {
  Widget build(BuildContext context) {
    final data = ForwardedViewData.fromOwner(
      source: widget,
      other: const ForwardingPanel(items: ['fallback'], unused: 'fallback'),
    );
    return Text('${data.items.length}');
  }
}

class ForwardedViewData {
  ForwardedViewData.fromOwner({
    required ForwardingPanel source,
    required ForwardingPanel other,
  }) : items = other.items;
  final List<String> items;
}
",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "check",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["verdict"], "pass");
    assert_widget_param_for(&json, "ForwardingPanel.items");
    assert_widget_param_for(&json, "ForwardingPanel.unused");

    Ok(())
}

#[test]
fn check_counts_stateless_widget_forwarding_as_usage() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        r"
import 'widgets.dart';

void main() {
  StatelessForwardingPanel(title: 'ready', unused: 'x');
}
",
    )?;
    write(
        &fixture,
        "lib/widgets.dart",
        r"
class StatelessForwardingPanel extends StatelessWidget {
  const StatelessForwardingPanel({super.key, required this.title, required this.unused});
  final String title;
  final String unused;
  Widget build(BuildContext context) {
    return ForwardedTitleBody(
      viewData: ForwardedTitleData.fromOwner(source: this),
    );
  }
}

class ForwardedTitleData {
  ForwardedTitleData.fromOwner({required StatelessForwardingPanel source})
      : title = source.title;
  final String title;
}

class ForwardedTitleBody extends StatelessWidget {
  const ForwardedTitleBody({super.key, required this.viewData});
  final ForwardedTitleData viewData;
  Widget build(BuildContext context) => Text(viewData.title);
}
",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "check",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["verdict"], "pass");
    assert_no_widget_target(&json, "StatelessForwardingPanel.title");
    assert_widget_param_for(&json, "StatelessForwardingPanel.unused");

    Ok(())
}

#[test]
fn check_respects_widget_field_shadowing_scope_boundaries() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        r"
import 'widgets.dart';

void main() {
  CatchBetweenWidget(title: 'real');
  LocalFunctionShadowWidget(title: 'real');
  FunctionTypedParamWidget(title: 'real');
}
",
    )?;
    write(
        &fixture,
        "lib/widgets.dart",
        r"
class CatchBetweenWidget extends StatelessWidget {
  const CatchBetweenWidget({super.key, required this.title});
  final String title;
  Widget build(BuildContext context) {
    try {
      throw StateError('x');
    } on FormatException catch (title) {
      return Text(title.message);
    } on StateError {
      return Text(title);
    }
  }
}

class LocalFunctionShadowWidget extends StatelessWidget {
  const LocalFunctionShadowWidget({super.key, required this.title});
  final String title;
  Widget build(BuildContext context) {
    String title() => 'local';
    return Text(title());
  }
}

class FunctionTypedParamWidget extends StatelessWidget {
  const FunctionTypedParamWidget({super.key, required this.title});
  final String title;
  Widget build(BuildContext context, String Function(String title) format) => Text(title);
}
",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "check",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["verdict"], "pass");
    assert_no_widget_target(&json, "CatchBetweenWidget.title");
    assert_widget_param_for(&json, "LocalFunctionShadowWidget.title");
    assert_no_widget_target(&json, "FunctionTypedParamWidget.title");

    Ok(())
}
