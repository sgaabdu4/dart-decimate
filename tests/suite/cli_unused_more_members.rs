use std::fs;

use dart_decimate::cli::run_from;
use serde_json::Value;
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Case<'a> {
    items: &'a str,
    main: &'a str,
    unused: &'a [&'a str],
}

const fn case<'a>(items: &'a str, main: &'a str, unused: &'a [&'a str]) -> Case<'a> {
    Case {
        items,
        main,
        unused,
    }
}

fn expect(cases: &[Case<'_>]) -> TestResult {
    for Case {
        items,
        main,
        unused,
    } in cases
    {
        let fixture = app(items, main)?;
        let json = strict_check(&fixture)?;
        assert_eq!(unused_members(&json), *unused, "{items}\n{main}");
    }
    Ok(())
}

#[test]
fn a_constructor_that_nothing_calls_is_reported() -> TestResult {
    expect(&[
        case(
            "class Pair {\n  Pair(this.left);\n  Pair.spare() : left = 1;\n  factory Pair.old() => Pair(2);\n  final int left;\n}\n",
            "print(Pair(1).left);",
            &["Pair.spare", "Pair.old"],
        ),
        case(
            "class Pair {\n  const Pair(this.left);\n  Pair.zero() : left = 0;\n  final int left;\n}\n",
            "print(Pair.zero().left);",
            &["Pair.new"],
        ),
        case(
            "class Pair {\n  Pair._(this.left);\n  Pair._spare() : left = 1;\n  factory Pair.of(int left) => Pair._(left);\n  final int left;\n}\n",
            "print(Pair.of(1).left);",
            &["Pair._spare"],
        ),
        case(
            "class Pair {\n  Pair(this.left);\n  Pair._() : left = 0;\n  final int left;\n}\n",
            "print(Pair(1).left);",
            &["Pair._"],
        ),
    ])
}

#[test]
fn a_constructor_and_a_field_of_one_name_are_both_reported() -> TestResult {
    expect(&[case(
        "class Pair {\n  Pair();\n  Pair.left();\n  int left = 1;\n  int get right => 1;\n  set right(int it) {}\n}\n",
        "print(Pair());",
        &["Pair.left", "Pair.left", "Pair.right"],
    )])
}

#[test]
fn an_unnamed_constructor_of_a_class_that_is_only_a_type_or_a_namespace_is_reported() -> TestResult
{
    let class = "class Pair {\n  Pair(this.left);\n  Pair.zero() : left = 0;\n  static int count = 2;\n  final int left;\n}\n";
    for body in [
        "Pair pair = Pair.zero(); print(pair.left + Pair.count);",
        "final List<Pair> all = [new Pair.zero()]; print(all.first.left * Pair.count);",
        "Object it = Pair.zero(); if (it is Pair) print(it.left + Pair.count); print(it as Pair);",
        "Object it = Pair.zero(); if (it case Pair(:final left)) print(left + Pair.count);",
        "try { print(Pair.zero().left + Pair.count); } on Pair catch (_) {}",
    ] {
        expect(&[case(class, body, &["Pair.new"])])?;
    }
    Ok(())
}

#[test]
fn a_constructor_counts_as_used_in_each_way_to_call_it() -> TestResult {
    let class = "class Pair<T> {\n  const Pair([this.left = 0]);\n  const Pair.named([this.left = 1]);\n  const Pair._([this.left = 2]);\n  static Pair<int> make() => Pair._();\n  final int left;\n}\n";
    for body in [
        "print(Pair().left); print(Pair.named().left);",
        "print(new Pair().left); print(new Pair.named().left);",
        "print(const Pair().left); print(const Pair.named().left);",
        "print(Pair<int>().left); print(Pair<int>.named().left);",
        "print(Pair.new().left); print(Pair<int>.new().left); print(const Pair.named().left);",
        "print(new Pair.new().left); print(new Pair.named().left);",
        "print(const Pair<int>.new().left); print(Pair.named().left);",
        "bool b = true; List<Pair> l = [if (b) .new() else .named()]; print(l.first.left);",
        "print([0].map(Pair.new).first.left); print([0].map(Pair.named).first.left);",
        "print([0].map(Pair<int>.new).first.left); print([0].map(Pair<int>.named).first.left);",
        "Pair a = .new(); Pair b = .named(); print(a.left + b.left);",
        "const Pair a = .new(); const Pair b = .named(); print(a.left + b.left);",
        "Object it = 1; if (it case const Pair()) print(1); if (it case const Pair.named()) print(it.left);",
    ] {
        let body = format!("print(Pair.make()); {body}");
        expect(&[case(class, &body, &[])])?;
    }
    Ok(())
}

#[test]
fn a_constructor_counts_as_used_through_a_prefix_an_alias_or_an_annotation() -> TestResult {
    let class = "class Pair {\n  const Pair();\n  const Pair.named();\n  const Pair.main();\n}\n";
    for source in [
        "import 'src/items.dart' as p;\nvoid main() { p.Pair(); p.Pair.named(); p.Pair.main(); }\n",
        "import 'src/items.dart' as p;\nvoid main() { print([p.Pair.new, p.Pair.named, p.Pair.main]); }\n",
        "import 'src/items.dart' as p;\nvoid main() { new p.Pair(); const p.Pair.named(); p.Pair.main(); }\n",
        "import 'src/items.dart';\ntypedef Two = Pair;\nvoid main() { Two(); Two.named(); Two.main(); }\n",
        "import 'src/items.dart' as p;\ntypedef Two = p.Pair;\nvoid main() { Two(); Two.named(); Two.main(); }\n",
        "import 'src/items.dart' as p;\n@p.Pair()\n@p.Pair.named()\nvoid main() { p.Pair.main(); }\n",
        "import 'src/items.dart';\n@Pair()\n@Pair.named()\nvoid main() { Pair.main(); }\n",
    ] {
        let fixture = app(class, "")?;
        write(&fixture, "lib/main.dart", source)?;
        assert_eq!(
            unused_members(&strict_check(&fixture)?),
            Vec::<String>::new(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_constructor_that_another_constructor_or_a_subclass_calls_is_kept() -> TestResult {
    expect(&[
        case(
            "class Pair {\n  Pair(this.left);\n  Pair.a() : this(1);\n  Pair.b() : this.a();\n  factory Pair.c() = Pair.b;\n  final int left;\n}\n",
            "print(Pair.c().left);",
            &[],
        ),
        case(
            "class Base {\n  Base() : it = 1;\n  Base.named(this.it);\n  final int it;\n}\nclass Implicit extends Base {\n  int go() => it;\n}\nclass Named extends Base {\n  Named(super.it) : super.named();\n}\n",
            "print(Implicit().go() + Named(1).it);",
            &[],
        ),
        case(
            "class Base {\n  Base([this.it = 0]);\n  Base.named(this.it);\n  final int it;\n}\nmixin Loud {}\nclass Mixed = Base with Loud;\n",
            "print(Mixed.named(1).it);",
            &[],
        ),
        case(
            "abstract class Shape {\n  Shape();\n  Shape.of(this.it);\n  factory Shape.dot() = Dot;\n  int it = 0;\n}\nclass Dot extends Shape {\n  Dot() : super.of(1);\n}\n",
            "print(Shape.dot().it);",
            &[],
        ),
    ])
}

#[test]
fn a_constructor_that_the_class_needs_is_kept() -> TestResult {
    expect(&[
        case(
            "class Names {\n  Names._();\n  static const first = 'a';\n}\n",
            "print(Names.first);",
            &[],
        ),
        case(
            "abstract final class Names {\n  const Names();\n  static const first = 'a';\n}\n",
            "print(Names.first);",
            &[],
        ),
        case(
            "class Shape {\n  const Shape(this.size);\n  factory Shape.dot() => throw 1;\n  final int size;\n}\n",
            "print(Shape.dot().size);",
            &[],
        ),
        case(
            "class Shape {\n  Shape();\n  Shape.other();\n  static int count = 1;\n}\n",
            "print(Shape.count);",
            &[],
        ),
    ])
}

#[test]
fn constructors_with_a_contract_or_an_unclear_call_are_kept() -> TestResult {
    expect(&[
        case(
            "class User {\n  User();\n  User.fromJson(Map<String, Object?> json);\n  @deprecated\n  User.old();\n}\n",
            "User();",
            &[],
        ),
        case(
            "const marker = 1;\n@marker\nclass User {\n  User();\n  User.old();\n}\n",
            "User();",
            &[],
        ),
        case(
            "class one {\n  one();\n  one.named();\n}\n",
            "one.named();",
            &[],
        ),
        case(
            "class Pair {\n  Pair();\n  Pair.named();\n}\nclass Other {}\n",
            "Pair.named(); Other it = .new(); print(it);",
            &[],
        ),
    ])
}

#[test]
fn constructors_of_an_exported_class_and_beside_generated_parts_are_kept() -> TestResult {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: kit\nversion: 1.0.0\n")?;
    write(&fixture, "lib/kit.dart", "export 'src/items.dart';\n")?;
    write(
        &fixture,
        "lib/src/items.dart",
        "import 'model.dart';\nclass Api {\n  Api();\n  Api.other();\n  Api operator %(Api it) => it;\n}\nenum Tone { low; int get spare => 1; }\nextension ApiKit on Api { int get spare => 1; }\nextension type Id(int it) { int get spare => 1; }\nvoid go() { Api(); Model(); }\n",
    )?;
    write(
        &fixture,
        "lib/src/model.dart",
        "part 'model.g.dart';\nclass Model {\n  Model();\n  Model.other();\n}\n",
    )?;
    write(&fixture, "lib/src/model.g.dart", "part of 'model.dart';\n")?;
    assert_eq!(
        unused_members(&strict_check(&fixture)?),
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn concise_and_primary_constructors_are_judged_without_a_false_report() -> TestResult {
    expect(&[
        case(
            "class Pair {\n  new(this.left);\n  new spare() : left = 1;\n  final int left;\n}\n",
            "print(Pair(1).left);",
            &["Pair.spare"],
        ),
        case(
            "class Pair(final int left) {\n  Pair.spare() : this(1);\n}\n",
            "print(Pair(1).left);",
            &["Pair.spare"],
        ),
        case(
            "class Pair.of(final int left) {\n  this : assert(left > 0);\n}\n",
            "print(Pair.of(1).left);",
            &[],
        ),
        case(
            "class Base {\n  Base();\n  Base.named(int it);\n}\nclass Pair(int left) extends Base {\n  this : super.named(left);\n}\n",
            "Pair(1);",
            &[],
        ),
    ])
}

#[test]
fn an_operator_that_nothing_uses_is_reported() -> TestResult {
    expect(&[
        case(
            "class Vec {\n  Vec(this.x);\n  final int x;\n  Vec operator %(Vec it) => Vec(x % it.x);\n  Vec operator ~() => this;\n  Vec operator -() => Vec(-x);\n  Vec operator [](int it) => this;\n  void operator []=(int at, int it) {}\n}\n",
            "print(Vec(1).x);",
            &["Vec.%", "Vec.~", "Vec.unary-", "Vec.[]", "Vec.[]="],
        ),
        case(
            "class Vec {\n  Vec operator -() => this;\n  Vec operator -(Vec it) => it;\n}\n",
            "print(Vec() - Vec()); print(-1);",
            &["Vec.unary-"],
        ),
        case(
            "class Vec {\n  Vec operator -() => this;\n  Vec operator -(Vec it) => it;\n}\n",
            "print(-Vec());",
            &["Vec.-"],
        ),
        case(
            "class Vec {\n  int operator [](int it) => it;\n  void operator []=(int at, int it) {}\n}\n",
            "print(Vec()[0]);",
            &["Vec.[]="],
        ),
        case(
            "class Vec {\n  int operator [](int it) => it;\n  void operator []=(int at, int it) {}\n}\n",
            "Vec()[0] = 1;",
            &["Vec.[]"],
        ),
    ])
}

#[test]
fn an_operator_counts_as_used_in_each_way_to_write_it() -> TestResult {
    let binary = |symbol: &str| {
        format!("class Vec {{\n  dynamic operator {symbol}(Object it) => this;\n}}\n")
    };
    for (symbol, body) in [
        ("+", "print(Vec() + 1);"),
        ("+", "dynamic it = Vec(); it += 1;"),
        ("+", "dynamic it = Vec(); it++;"),
        ("-", "dynamic it = Vec(); --it;"),
        ("+", "dynamic it = [Vec()]; it..first += 1;"),
        ("+", "print('${Vec() + 1}');"),
        ("*", "print(Vec() * 1);"),
        ("/", "print(Vec() / 1);"),
        ("~/", "dynamic it = Vec(); it ~/= 1;"),
        ("%", "print(Vec() % 1);"),
        ("|", "print(Vec() | 1);"),
        ("&", "print(Vec() & 1);"),
        ("^", "print(Vec() ^ 1);"),
        ("<<", "print(Vec() << 1);"),
        (">>", "print(Vec() >> 1);"),
        (">>>", "dynamic it = Vec(); it >>>= 1;"),
        ("<", "print(Vec() < 1);"),
        (">=", "print(switch (Vec()) { >= 1 => 1, _ => 2 });"),
        (">", "switch (Vec()) { case > 1: print(1); }"),
        ("<=", "if (Vec() case <= 1) print(1);"),
        ("[]", "print(Vec()[0]);"),
        ("[]", "dynamic it = Vec(); print(it?[0]);"),
        ("[]", "print(Vec()..[0]);"),
        ("[]", "dynamic it = Vec(); print(it?..[0]);"),
        ("[]", "print(Vec()..[0].hashCode);"),
        ("[]", "dynamic it = [Vec()]; print(it..first?[0]);"),
        ("[]", "dynamic it = Vec(); it[0] ??= 1;"),
        ("[]", "dynamic it = Vec(); it[0]++;"),
        ("==", "print(1);"),
    ] {
        expect(&[case(&binary(symbol), body, &[])])?;
    }
    let store = "class Vec {\n  void operator []=(Object at, Object it) {}\n}\n";
    for body in [
        "Vec()[0] = 1;",
        "Vec()..[0] = 1;",
        "dynamic it = Vec(); it?[0] = 1;",
        "dynamic it = Vec(); it[0] ??= 1;",
        "dynamic it = Vec(); it[0]--;",
        "dynamic it = Vec(); it..[0] += 1;",
        "dynamic it = [Vec()]; it..first[0] = 1;",
        "dynamic it = [Vec()]; it..first?[0] = 1;",
    ] {
        expect(&[case(store, body, &[])])?;
    }
    expect(&[case(
        "class Vec {\n  Vec operator ~() => this;\n}\n",
        "print(~Vec());",
        &[],
    )])
}

#[test]
fn an_operator_that_an_interface_or_a_framework_calls_is_kept() -> TestResult {
    expect(&[
        case(
            "abstract class Scaled {\n  Object operator %(int it);\n}\nclass Vec implements Scaled {\n  @override\n  Object operator %(int it) => it;\n}\n",
            "Scaled it = Vec(); print(it);",
            &["Scaled.%"],
        ),
        case(
            "class Vec {\n  Object operator *(double it) => it;\n}\nclass Tween<T> {\n  Tween({this.begin});\n  T? begin;\n}\n",
            "print(Tween<Vec>(begin: Vec()).begin);",
            &[],
        ),
        case(
            "class Lines extends Unread {\n  Object operator [](int it) => it;\n}\n",
            "print(Lines());",
            &[],
        ),
    ])
}

#[test]
fn members_of_extensions_are_judged() -> TestResult {
    expect(&[
        case(
            "extension Words on String {\n  int get size => 1;\n  int get spare => 2;\n  set level(int it) {}\n  int count() => 3;\n  int unusedCount() => 4;\n  static int limit = 5;\n  static int old = 6;\n  bool operator <(String it) => true;\n  int call() => 7;\n}\n",
            "print('a'.size + Words('b').count() + Words.limit);",
            &[
                "Words.spare",
                "Words.level",
                "Words.unusedCount",
                "Words.old",
                "Words.<",
            ],
        ),
        case(
            "extension on String {\n  int get size => 1;\n  int get spare => 2;\n}\nextension _Hidden on int {\n  int get twice => 1;\n  int get _half => 2;\n}\nint go() => 'a'.size + 1.twice;\n",
            "print(go());",
            &["String.spare", "_Hidden._half"],
        ),
        case(
            "class Box {\n  int size() => 1;\n}\nextension Sizes on String {\n  int size() => 2;\n}\n",
            "print(Box().size());",
            &[],
        ),
    ])
}

#[test]
fn an_extension_that_only_an_operator_or_a_call_reaches_is_no_unused_export() -> TestResult {
    let items = "class Vec {}\nextension Sums on Vec {\n  Vec operator %(Vec it) => it;\n}\nextension Calls on Vec {\n  int call() => 1;\n}\nextension Dead on Vec {\n  Vec operator ^(Vec it) => it ^ it;\n}\n";
    let fixture = app(items, "print(Vec() % Vec()); print(Vec()());")?;
    let json = strict_check(&fixture)?;
    let exports = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["rule_id"] == "dart-decimate/unused-export")
        .filter_map(|finding| finding["message"].as_str()?.rsplit(' ').next())
        .collect::<Vec<_>>();
    assert_eq!(exports, ["Dead"]);
    Ok(())
}

#[test]
fn members_of_extension_types_are_judged() -> TestResult {
    expect(&[
        case(
            "extension type Id(int value) {\n  Id.parse(String it) : value = 1;\n  Id.spare() : this(1);\n  int get next => 2;\n  int get old => 3;\n  static int limit = 4;\n}\n",
            "print(Id.parse('1').next);",
            &["Id.spare", "Id.old", "Id.limit"],
        ),
        case(
            "extension type Id._(int value) {\n  Id(int it) : this._(it);\n  factory Id.spare() => Id(1);\n}\n",
            "print(Id(1));",
            &["Id.spare"],
        ),
        case(
            "class Animal {\n  int legs() => 4;\n  int tail() => 1;\n}\nextension type Cat(Animal it) implements Animal {\n  @redeclare\n  int tail() => 2;\n  int legs() => 3;\n  int spare() => 5;\n}\n",
            "Animal it = Cat(Animal()); print(it.legs() + it.tail());",
            &["Cat.spare"],
        ),
    ])
}

#[test]
fn members_of_enums_are_judged() -> TestResult {
    expect(&[
        case(
            "enum Tone {\n  low(1), high.loud(2);\n  const Tone(this.level);\n  const Tone.loud(this.level);\n  const Tone.spare(this.level);\n  factory Tone.parse(int it) => values[it];\n  factory Tone.old(int it) => values[it];\n  final int level;\n  int get twice => level;\n  int spareLevel() => 1;\n  static int limit = 1;\n  static int oldLimit = 1;\n}\n",
            "print(Tone.parse(1).twice + Tone.limit); print(Tone.low); print(Tone.high.name); print(Tone.values.first.index);",
            &["Tone.spare", "Tone.old", "Tone.spareLevel", "Tone.oldLimit"],
        ),
        case(
            "enum Tone {\n  low(1), high(2);\n  const Tone(this.level);\n  final int level;\n}\n",
            "print(Tone.values);",
            &["Tone.level"],
        ),
        case(
            "mixin Loud {\n  int volume();\n  int shout() => volume();\n}\nabstract interface class Named {\n  String get title;\n}\nenum Tone with Loud implements Named {\n  low;\n  @override\n  int volume() => 1;\n  @override\n  String get title => 'low';\n  String get spare => 'x';\n  @override\n  String toString() => 'tone';\n}\n",
            "Named it = Tone.low; print(it); print(Tone.low.shout());",
            &["Named.title", "Tone.spare"],
        ),
        case(
            "enum Tone {\n  low.a(), high.a();\n  const Tone();\n  const Tone.a();\n}\n",
            "print(Tone.low); print(Tone.high);",
            &["Tone.new"],
        ),
    ])
}

#[test]
fn members_that_patterns_records_and_text_read_are_kept() -> TestResult {
    let items = "class Box {}\nextension Sizes on Box {\n  int get wide => 1;\n}\nenum Tone {\n  low;\n  int get level => 1;\n}\nextension type Id(int it) {\n  int get next => 1;\n}\n";
    for body in [
        "if (Box() case Box(:final wide)) print(wide); if (Tone.low case Tone(:final level)) print(level); final Id(:next) = Id(1); print(next);",
        "final Box(wide: a) = Box(); final Tone(level: b) = Tone.low; print(switch (Id(1)) { Id(next: 1) => a, _ => b });",
        "final it = (wide: Box().wide, level: Tone.low.level); print('${it.wide} ${Id(1).next}');",
    ] {
        expect(&[case(items, body, &[])])?;
    }
    expect(&[case(
        "abstract class Door {\n  int open();\n}\nclass Fake implements Door {\n  @override\n  dynamic noSuchMethod(Invocation it) => 1;\n}\n",
        "Door it = Fake(); print(it.open());",
        &[],
    )])
}

#[test]
fn members_that_an_exported_subtype_or_alias_passes_on_are_kept() -> TestResult {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: kit\nversion: 1.0.0\n")?;
    write(
        &fixture,
        "lib/kit.dart",
        "import 'src/items.dart';\nclass Point extends PointBase {\n  Point(super.x);\n}\nextension type Id(int it) implements IdBase {}\ntypedef Named = Hidden;\n",
    )?;
    write(
        &fixture,
        "lib/src/items.dart",
        "abstract class Root {\n  Root operator %(Root it) => it;\n}\nabstract class PointBase extends Root {\n  PointBase(this.x);\n  final int x;\n  PointBase operator +(PointBase it) => this;\n  int norm() => x;\n}\nextension type IdBase(int it) {\n  int get next => 1;\n}\nclass Hidden {\n  Hidden();\n  Hidden.other();\n}\nclass Alone {\n  void used() => Hidden();\n  Alone operator ^(Alone it) => it;\n}\n",
    )?;
    assert_eq!(
        unused_members(&strict_check(&fixture)?),
        ["Alone.used", "Alone.^"]
    );
    Ok(())
}

#[test]
fn members_of_a_type_that_the_exported_api_hands_out_are_kept() -> TestResult {
    let items = "enum Tone {\n  low;\n  int get level => 1;\n}\nextension type Id(int it) {\n  int get next => 1;\n}\nclass Vec {\n  Vec();\n  Vec.spare();\n  Vec operator %(Vec it) => it;\n}\nenum Hidden {\n  one;\n  int get level2 => 1;\n}\nTone tone() => Tone.low;\nextension Toned on int {\n  Tone get toned => Tone.low;\n}\n";
    for (api, extension) in [
        (
            "Tone go() => throw 1;\nId id() => throw 1;\nVec vec() => Vec();",
            true,
        ),
        (
            "class Kit {\n  final tone = Tone.low;\n  Id get id => Id(1);\n  Vec vec() => Vec();\n}",
            true,
        ),
        (
            "final it = tone();\nfinal id = Id(1);\nfinal vec = Vec();",
            true,
        ),
        (
            "final it = 1.toned;\nfinal make = () => (Id(1), Vec());",
            false,
        ),
    ] {
        let fixture = tempfile::tempdir()?;
        write(&fixture, "pubspec.yaml", "name: kit\nversion: 1.0.0\n")?;
        write(
            &fixture,
            "lib/kit.dart",
            &format!("import 'src/items.dart';\nimport 'src/inner.dart';\n{api}\n"),
        )?;
        write(
            &fixture,
            "lib/src/inner.dart",
            "import 'items.dart';\nHidden unused() => Hidden.one;\n",
        )?;
        write(&fixture, "lib/src/items.dart", items)?;
        let unused = unused_members(&strict_check(&fixture)?);
        let mut expected = vec!["Vec.spare", "Hidden.level2"];
        if extension {
            expected.push("Toned.toned");
        }
        assert_eq!(unused, expected, "{api}");
    }
    Ok(())
}

#[test]
fn an_app_is_no_part_of_the_api_of_a_package_beside_it() -> TestResult {
    let fixture = app(
        "enum Tone {\n  low;\n  int get level => 1;\n}\n",
        "print(Tone.low);",
    )?;
    write(
        &fixture,
        "packages/kit/pubspec.yaml",
        "name: kit\nversion: 1.0.0\n",
    )?;
    write(
        &fixture,
        "packages/kit/lib/kit.dart",
        "import 'src/tone.dart';\nTone make() => Tone.high;\n",
    )?;
    write(
        &fixture,
        "packages/kit/lib/src/tone.dart",
        "enum Tone {\n  high;\n  int get pitch => 1;\n}\n",
    )?;
    write(
        &fixture,
        "pubspec.yaml",
        "name: app\npublish_to: none\ndependencies:\n  kit:\n    path: packages/kit\n",
    )?;
    assert_eq!(unused_members(&strict_check(&fixture)?), ["Tone.level"]);
    Ok(())
}

#[test]
fn an_operator_that_a_tween_without_its_name_calls_is_kept() -> TestResult {
    expect(&[case(
        "class Vec {\n  Vec operator *(double it) => this;\n}\nclass Builder<T> {\n  Builder({this.tween});\n  Object? tween;\n}\n",
        "print(Builder<Vec>(tween: .new(begin: Vec())).tween);",
        &[],
    )])
}

#[test]
fn an_extension_behind_an_import_prefix_is_no_unused_export() -> TestResult {
    let fixture = app(
        "class Vec {}\nextension Sums on Vec {\n  int operator %(int it) => it;\n}\nextension Sizes on Vec {\n  int get size => 1;\n}\n",
        "",
    )?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'src/items.dart' as p;\nvoid main() {\n  print(p.Vec() % 1);\n  print(p.Vec().size);\n}\n",
    )?;
    let json = strict_check(&fixture)?;
    assert_eq!(json["findings"], serde_json::json!([]));
    Ok(())
}

#[test]
fn new_findings_keep_the_rule_the_text_and_the_suppression() -> TestResult {
    let items = "class Vec {\n  Vec();\n  Vec.spare();\n  // dart-decimate-ignore-next-line unused-class-member\n  Vec.old();\n  Vec operator %(Vec it) => it;\n}\nextension on Vec {\n  int get size => 1;\n}\n";
    let json = strict_check(&app(items, "Vec();")?)?;
    let findings = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["rule_id"] == "dart-decimate/unused-class-member")
        .collect::<Vec<_>>();
    assert_eq!(json["summary"]["unused_class_members"], 3);
    assert_eq!(
        findings
            .iter()
            .filter_map(|finding| finding["message"].as_str())
            .collect::<Vec<_>>(),
        [
            "Unused public constructor Vec.spare is not referenced from reachable Dart files",
            "Unused public operator Vec.% is not referenced from reachable Dart files",
            "Unused public class-like member extension on Vec.size is not referenced from reachable Dart files",
        ]
    );
    assert!(
        findings
            .iter()
            .all(|finding| finding["safe_to_delete"] == false)
    );
    assert_eq!(
        findings[2]["actions"][0]["argv"],
        serde_json::json!([
            "dart-decimate",
            "inspect",
            "--format",
            "json",
            "--file",
            "lib/src/items.dart"
        ])
    );
    Ok(())
}

fn app(items: &str, main: &str) -> Result<TempDir, Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    write(&fixture, "pubspec.yaml", "name: app\npublish_to: none\n")?;
    write(
        &fixture,
        "lib/main.dart",
        &format!("import 'src/items.dart';\nvoid main() {{ {main} }}\n"),
    )?;
    write(&fixture, "lib/src/items.dart", items)?;
    Ok(fixture)
}

fn unused_members(json: &Value) -> Vec<String> {
    json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["rule_id"] == "dart-decimate/unused-class-member")
        .filter_map(|finding| finding["message"].as_str())
        .filter_map(|message| message.split_whitespace().find(|word| word.contains('.')))
        .map(str::to_owned)
        .collect()
}

fn strict_check(fixture: &TempDir) -> Result<Value, Box<dyn std::error::Error>> {
    let mut output = Vec::new();
    run_from(
        [
            "dart-decimate",
            "dead-code",
            fixture.path().to_str().unwrap_or("."),
            "--strict",
            "--format",
            "json",
        ],
        &mut output,
    )?;
    Ok(serde_json::from_slice(&output)?)
}

fn write(fixture: &TempDir, path: &str, source: &str) -> Result<(), std::io::Error> {
    let path = fixture.path().join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, source)
}
