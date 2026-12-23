use std::fs;
use std::path::{Path, PathBuf};

use degenview_mql::{CheckResult, Code, ParseOptions, ParseResult, parse};

fn parse_ok(source: &str) -> ParseResult {
    let result = parse(source, &ParseOptions::default());
    assert!(
        result.diagnostics.is_empty(),
        "parse diagnostics:\n{}",
        result.render_diagnostics()
    );
    result
}

fn check_source(source: &str) -> CheckResult {
    parse_ok(source).check()
}

#[allow(dead_code)]
fn assert_clean(source: &str) -> CheckResult {
    let result = check_source(source);
    assert!(
        result.is_ok(),
        "unexpected check errors:\n{}",
        render(&result)
    );
    result
}

fn render(result: &CheckResult) -> String {
    let mut out = String::new();
    for diagnostic in &result.diagnostics {
        out.push_str(&format!(
            "{}[{}] {:?}: {}\n",
            diagnostic.severity.as_str(),
            diagnostic.code.id(),
            diagnostic.span,
            diagnostic.message
        ));
    }
    out
}

fn has_error(result: &CheckResult, code: Code) -> bool {
    result
        .diagnostics
        .iter()
        .any(|d| d.is_error() && d.code == code)
}

fn collect_mq5(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.is_dir() {
            collect_mq5(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "mq5") {
            out.push(path);
        }
    }
}

#[test]
fn conformance_valid_scripts_type_check_cleanly() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/valid");
    let mut files = Vec::new();
    collect_mq5(&dir, &mut files);
    files.sort();
    for path in files {
        // hex_incomplete_warning has a deliberate parser warning, still type-checks.
        let source = fs::read_to_string(&path).expect("read");
        let parsed = parse(&source, &ParseOptions::default());
        let checked = parsed.check();
        assert!(
            checked.is_ok(),
            "{} failed type checking:\n{}\nparse:\n{}",
            path.display(),
            render(&checked),
            parsed.render_diagnostics()
        );
    }
}

#[test]
fn corpus_valid_scripts_type_check_cleanly() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/valid");
    let mut files = Vec::new();
    collect_mq5(&dir, &mut files);
    files.sort();
    for path in files {
        let source = fs::read_to_string(&path).expect("read");
        let parsed = parse(
            &source,
            &ParseOptions {
                root_name: path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("script.mq5"),
                ..ParseOptions::default()
            },
        );
        let checked = parsed.check();
        assert!(
            checked.is_ok(),
            "{} failed type checking:\n{}\nparse:\n{}",
            path.display(),
            render(&checked),
            parsed.render_diagnostics()
        );
    }
}

#[test]
fn scopes_shadowing_and_duplicates() {
    let result = check_source(
        r#"
int Global = 1;
int ShadowTest(int parameter)
{
    int duplicate = 1;
    int duplicate = 2;
    int x = parameter + Global;
    {
        int x = 3;
        x = x + 1;
    }
    int Global = 4;
    return x + Global + duplicate;
}
"#,
    );
    assert!(
        has_error(&result, Code::DuplicateDeclaration),
        "{}",
        render(&result)
    );
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::ShadowedLocal),
        "{}",
        render(&result)
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::ShadowedGlobal),
        "{}",
        render(&result)
    );
}

#[test]
fn unknown_identifiers_and_types_are_reported() {
    let result = check_source("void F() { MissingType x; int y = unknown_value; }");
    assert!(has_error(&result, Code::UnknownType), "{}", render(&result));
    assert!(
        has_error(&result, Code::UnknownIdentifier),
        "{}",
        render(&result)
    );
}

#[test]
fn overload_resolution_picks_exact_numeric_and_class_order() {
    let result = check_source(
        r#"
int Pick(int value) { return 1; }
double Pick(double value) { return 2.0; }
string Pick(string value) { return value; }
void F()
{
    int a = Pick(3);
    double b = Pick(3.5);
    string c = Pick("x");
    double d = Pick(3);
}
"#,
    );
    assert!(result.is_ok(), "{}", render(&result));
}

#[test]
fn overload_errors_are_reported() {
    let result = check_source(
        r#"
int OnlyInt(int value) { return value; }
void F()
{
    int values[2];
    int a = OnlyInt();
    int b = OnlyInt(1, 2);
    int c = OnlyInt(values);
}
"#,
    );
    assert!(
        has_error(&result, Code::WrongArgumentCount),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::NoMatchingOverload),
        "{}",
        render(&result)
    );
}

#[test]
fn templates_type_check_and_instantiate() {
    let result = check_source(
        r#"
template <typename T>
T Choose(T a, T b)
{
    if(a > b)
        return a;
    return b;
}
void F()
{
    int a = Choose<int>(3, 4);
    double b = Choose<double>(1.5, 2.5);
    string c = Choose("x", "y");
}
"#,
    );
    assert!(result.is_ok(), "{}", render(&result));
}

#[test]
fn classes_inheritance_access_and_virtual_resolution() {
    let result = check_source(
        r#"
class Base
{
private:
    int hidden;
protected:
    int value;
public:
    Base(int v) : hidden(0), value(v) {}
    virtual ~Base() {}
    virtual int get() const { return value; }
    void set(int v) { value = v; }
    int operator+(int other) const { return value + other; }
};
class Derived : public Base
{
public:
    Derived(int v) : Base(v) {}
    int get() const override { return value * 2; }
};
void F()
{
    Base *base = new Base(1);
    Derived *derived = new Derived(2);
    Base *poly = derived;
    int a = base.get() + base + 1;
    int b = poly.get();
    derived.set(3);
    int c = base.hidden;
    delete base;
    delete derived;
}
"#,
    );
    assert!(
        has_error(&result, Code::AccessViolation),
        "{}",
        render(&result)
    );
}

#[test]
fn const_and_references() {
    let result = check_source(
        r#"
const int N = 5;
void Mutate(int &value, const int &limit)
{
    value += limit;
    limit = 3;
}
void F()
{
    int a = N;
    Mutate(a, N);
    N = 3;
    const int Missing;
    double data[10];
    int size = sizeof(double);
}
"#,
    );
    assert!(
        has_error(&result, Code::AssignmentToConst),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::ConstNotInitialized),
        "{}",
        render(&result)
    );
}

#[test]
fn arrays_and_initializers() {
    let result = check_source(
        r#"
struct Point { double x; double y; };
void F()
{
    Point p = {1.0, 2.0};
    int values[3] = {1, 2, 3};
    double dynamic[];
    dynamic[0] = 1.0;
    int bad[2] = {1, 2, 3};
    int size = ArraySize(values);
    int invalid[0];
    int i = 1.5;
    double d = 2;
    int x = values;
}
"#,
    );
    assert!(
        has_error(&result, Code::TypeMismatch),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::InvalidInitializer),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::InvalidArraySize),
        "{}",
        render(&result)
    );
}

#[test]
fn constant_folding_and_enum_values() {
    let result = check_source(
        r#"
enum Mode
{
    A = 1,
    B,
    C = A + B * 2,
};
const int Outer = 2 + 3 * 4;
void F()
{
    int values[C];
    double x = 1.5 + 2 * 3;
    int bad = 1 / 0;
}
"#,
    );
    assert!(
        has_error(&result, Code::ConstantDivisionByZero),
        "{}",
        render(&result)
    );
    assert!(!result.is_ok());
    let tree = parse_ok(
        r#"
enum Mode { A = 1, B, C = A + B * 2 };
int values[C];
"#,
    );
    let checked = tree.check();
    assert!(checked.is_ok(), "{}", render(&checked));
    // Find the constant values via folding map: inspected through a simple expression check.
    let parsed = parse_ok("enum M { A = 2, B }; int x = B * 3;");
    let checked = parsed.check();
    assert!(checked.is_ok(), "{}", render(&checked));
}

#[test]
fn function_pointers_and_assignments() {
    let result = check_source(
        r#"
typedef int (*Fn)(int value);
int Twice(int value) { return value * 2; }
int Apply(Fn fn, int value) { return fn(value); }
void F()
{
    Fn f = Twice;
    int a = Apply(f, 2);
    int b = Apply(Twice, 3);
    int c = f(4);
    Fn bad = 1;
}
"#,
    );
    assert!(
        has_error(&result, Code::InvalidFunctionPointer) || has_error(&result, Code::TypeMismatch),
        "{}",
        render(&result)
    );
}

#[test]
fn invalid_builtin_usage_is_checked() {
    let result = check_source(
        r#"
void F()
{
    string text = "abc";
    int length = StringLen(text);
    double wrong = StringSubstr(text, 0);
    StringLen();
    int x = ArraySize(text);
    Print("value", length, wrong);
}
"#,
    );
    assert!(
        has_error(&result, Code::WrongArgumentCount),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::TypeMismatch),
        "{}",
        render(&result)
    );
}

#[test]
fn return_and_control_flow_errors() {
    let result = check_source(
        r#"
struct SampleReturn { int value; };
int NeedsReturn(bool flag)
{
    if(flag)
        return 1;
    SampleReturn s;
    return s;
}
void VoidReturnsValue()
{
    return 1;
}
void F()
{
    break;
    continue;
    if(1) { int unreachable = 2; }
}
"#,
    );
    assert!(
        has_error(&result, Code::InvalidReturn),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::TypeMismatch),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::InvalidBreakContinue),
        "{}",
        render(&result)
    );
}

#[test]
fn member_index_and_assignment_target_checks() {
    let result = check_source(
        r#"
struct S { int value; };
void F()
{
    S s;
    int a = s.missing;
    s.value = 1;
    int x = 1;
    x = 2;
    (x + 1) = 3;
    int arr[2];
    arr[0] = 4;
    int y = arr[1.5];
    int z = x();
    delete x;
}
"#,
    );
    assert!(
        has_error(&result, Code::MemberNotFound),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::InvalidAssignmentTarget),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::CallNotAFunction),
        "{}",
        render(&result)
    );
    assert!(
        has_error(&result, Code::InvalidNewDelete),
        "{}",
        render(&result)
    );
}

#[test]
fn constant_values_layouts_and_enums_are_recorded() {
    let parsed = parse_ok(
        r#"
struct P { char c; int i; double d; };
enum E { A = 2, B };
int a = B * 3;
const int C = 1 + 2;
void F()
{
    double size_double = sizeof(double);
    int local = a + C;
}
"#,
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{}", render(&checked));
    let info = &checked.program.info;
    assert!(
        info.const_values
            .values()
            .any(|value| *value == degenview_mql::check::const_eval::ConstValue::Int(9))
    );
    assert!(
        info.global_constants
            .values()
            .any(|value| *value == degenview_mql::check::const_eval::ConstValue::Int(3))
    );
    assert!(
        info.const_values
            .values()
            .any(|value| *value == degenview_mql::check::const_eval::ConstValue::Int(8))
    );
    let layouts = &info.layouts;
    let layout = layouts.values().next().expect("one struct layout");
    assert_eq!(layout.offsets, vec![0, 4, 8]);
    assert_eq!(layout.size, 16);
    let has_enum_b = checked
        .program
        .table
        .type_defs
        .iter()
        .any(|def| match &def.kind {
            degenview_mql::check::table::TypeKind::Enum(info) => {
                info.members.iter().any(|member| member.value == 3)
            }
            _ => false,
        });
    assert!(has_enum_b);
}

#[test]
fn namespaces_this_and_protected_members() {
    let result = check_source(
        r#"
namespace Outer
{
    namespace Inner
    {
        const int Value = 9;
        int Add(int a) { return a + Value; }
    }
}
class Base
{
protected:
    int m_value;
public:
    Base(int value) : m_value(value) {}
    int read() const { return this.m_value; }
};
class Child : public Base
{
public:
    Child(int value) : Base(value) {}
    int bump()
    {
        m_value += 1;
        return Base::read() + Outer::Inner::Add(1);
    }
};
void OnStart()
{
    Child *child = new Child(4);
    int total = child.bump() + Outer::Inner::Value;
    delete child;
    Print(total);
}
"#,
    );
    assert!(result.is_ok(), "{}", render(&result));
}

#[test]
fn oracle_removed_names_and_real_string_methods() {
    // Names MetaEditor 5.0.0.6416 rejected as undeclared (measured 2026-12-23) must not be
    // accepted by the catalogue/checker.
    for name in [
        "TimeDay",
        "TimeDayOfWeek",
        "TimeHour",
        "TimeMinute",
        "TimeMonth",
        "TimeSeconds",
        "TimeYear",
        "TimeDayOfYear",
        "PlotIndexGetDouble",
        "PlotIndexGetString",
    ] {
        let source = format!("int Bad() {{ return {name}(0); }}");
        let result = check_source(&source);
        assert!(
            !result.is_ok(),
            "{name} should be rejected like MetaEditor: {}",
            render(&result)
        );
    }
    for method in [
        "Len", "ToLower", "ToUpper", "Trim", "Double", "Integer", "Time",
    ] {
        let source = format!("int Bad() {{ string s = \"abc\"; s.{method}(); return 0; }}");
        let result = check_source(&source);
        assert!(
            !result.is_ok(),
            "string.{method} was rejected by MetaEditor and should be rejected here: {}",
            render(&result)
        );
    }
    let accepted = check_source(
        r#"
int Good()
{
    string s = "AbC123";
    StringToLower(s);
    StringToUpper(s);
    int len = s.Length();
    string sub = s.Substr(1, 2);
    int pos = s.Find("b");
    int count = s.Replace("b", "x");
    string tl = "  x  ";
    int removed = tl.TrimLeft();
    string tr = "  x  ";
    int removed2 = tr.TrimRight();
    string ini = "hello";
    bool ok1 = ini.Init(3, 'x');
    bool ok2 = ini.Fill('y');
    bool ok3 = ini.Reserve(16);
    int cmp = s.Compare("abc", false);
    string parts[];
    int split = "a,b".Split(',', parts);
    int arr[] = {1, 2, 3};
    int size = arr.Size();
    datetime stamp = D'2026.12.23 11:30:59';
    string printed = TimeToString(stamp, TIME_DATE | TIME_MINUTES);
    color named = clrAliceBlue;
    return len + pos + count + removed + removed2 + cmp + split + size + (ok1 ? 1 : 0) + (ok2 ? 1 : 0) + (ok3 ? 1 : 0) + StringLen(sub) + StringLen(printed) + (int)named;
}
"#,
    );
    assert!(accepted.is_ok(), "{}", render(&accepted));
    // The four in-place global string transforms return their measured types.
    let types = check_source(
        r#"
void Types()
{
    string a = "  X  ";
    int t = StringTrimLeft(a);
    string b = "  X  ";
    int t2 = StringTrimRight(b);
    string c = "AbC";
    bool ok1 = StringToLower(c);
    bool ok2 = StringToUpper(c);
    string parts[];
    int count = StringSplit("a,b", ',', parts);
    int cmp = StringCompare("Abc", "abc");
}
"#,
    );
    assert!(types.is_ok(), "{}", render(&types));
}
