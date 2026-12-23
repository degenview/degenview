use degenview_mql::{Code, Diagnostic, ParseOptions, ParseOptions as Options, ParseResult, parse};

fn ok(source: &str) -> ParseResult {
    let result = parse(source, &ParseOptions::default());
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics:\n{}",
        result.render_diagnostics()
    );
    result
}

#[test]
fn parses_function_and_declarations() {
    let result = ok(r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1

double Buffer[];
int Period = 14;
double levels[] = {1.0, 2.5, 3.0};

int OnInit()
{
    SetIndexBuffer(0, Buffer, INDICATOR_DATA);
    Period = 10;
    return(INIT_SUCCEEDED);
}

void OnDeinit(const int reason)
{
    Print("removed: ", reason);
}

int OnCalculate(const int rates_total,
                const int prev_calculated,
                const datetime &time[],
                const double &open[],
                const double &high[],
                const double &low[],
                const double &close[],
                const long &tick_volume[],
                const long &volume[],
                const int &spread[])
{
    for(int i = 0; i < rates_total; i++)
    {
        Buffer[i] = close[i];
    }
    return rates_total;
}
"#);
    assert_eq!(result.tree.properties.len(), 3);
    assert!(result.tree.items.len() >= 6);
}

#[test]
fn parses_classes_inheritance_and_templates() {
    ok(r#"
class Base
{
protected:
    int m_value;
public:
    Base() : m_value(0) {}
    Base(int value) { m_value = value; }
    virtual ~Base() {}
    virtual int get() const { return m_value; }
    void set(int value) { m_value = value; }
    int operator+(int other) const { return m_value + other; }
};

class Derived : public Base
{
public:
    int extra;
    Derived(int value) : extra(1) { m_value = value; }
    int get() const override { return m_value + extra; }
};

struct Point
{
    double x;
    double y;
};

template <typename T>
T MaxValue(T a, T b)
{
    return a > b ? a : b;
}

void Use()
{
    Base *base = new Base(3);
    Base *derived = new Derived(4);
    Point p = {1.0, 2.0};
    array<int> numbers;
    numbers.push(1);
    delete base;
    delete derived;
    int fp_result = MaxValue<int>(3, 4);
}
"#);
}

#[test]
fn parses_enums_namespaces_typedefs_and_inputs() {
    ok(r#"
enum Mode
{
    ModeFast = 0,
    ModeSlow,
};

enum { AnonymousA = 1, AnonymousB = 2 };

typedef int (*CompareFn)(const void *a, const void *b);

namespace Tools
{
    const int Version = 1;
    double Scale(double value)
    {
        return value * 2.0;
    }
}

input int Length = 14; // comment
input group "Display";
input(name="Colour") color LineColour = C'255,128,0';
sinput bool DebugMode = false;

void Run()
{
    CompareFn fn = NULL;
    int value = ::Tools::Version;
    double scaled = Tools::Scale(3.0);
}
"#);
}

#[test]
fn parses_expressions_and_statements() {
    ok(r#"
int Test(int a, int b, double c)
{
    int x = a + b * 2 - (a - b) / 3;
    x += 1;
    x <<= 1;
    bool flag = a > b && b >= 0 || !(a == b);
    int ternary = flag ? a : b;
    double cast = (double)x * c;
    int bits = ~a & (b | 7) ^ 3;
    x = a << 2 >> 1;
    int arr[4] = {1, 2, 3, 4};
    arr[0] = arr[1] + 1;
    for(int i = 0; i < 4; i++)
    {
        if(i == 2)
            continue;
        else if(i == 3)
            break;
        arr[i]++;
    }
    int j = 0;
    while(j < 3) { j++; }
    do { j--; } while(j > 0);
    switch(j)
    {
        case 0:
        case 1:
            x = 5;
            break;
        default:
            x = 6;
            break;
    }
    delete arr;
    return x;
}
"#);
}

#[test]
fn literals_include_date_color_binary_astral_strings() {
    let result = ok(r#"
void F()
{
    datetime t = D'2026.12.23 11:30:59';
    color c = C'16,32,255';
    int binary = B'1010';
    int hex = 0xFF;
    double d = 1.5e-3;
    string s = "a" "b\n\x263A";
    ushort ch = 'A';
}
"#);
    assert!(result.diagnostics.is_empty());
}

#[test]
fn reports_several_syntax_errors_and_recovers() {
    let result = parse(
        r#"
int Good() { return 1; }
int Bad( { return 2; }
int AlsoBad() {
    int x = ;
    return x;
}
int Last() { return 3; }
"#,
        &ParseOptions::default(),
    );
    let error_codes: Vec<Code> = result
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.code)
        .collect();
    assert!(error_codes.len() >= 2, "{:?}", result.render_diagnostics());
    assert!(result.diagnostics.iter().any(Diagnostic::is_error));
    // A usable partial tree survives: both good functions are present.
    let functions = result
        .tree
        .items
        .iter()
        .filter(|item| matches!(item.kind, degenview_mql::ast::ItemKind::Function(_)))
        .count();
    assert!(functions >= 2, "{:?}", functions);
}

#[test]
fn recovers_from_missing_semicolon() {
    let result = parse(
        "void F() { int a = 1 int b = 2; a = b; }",
        &ParseOptions::default(),
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::ExpectedToken),
        "{}",
        result.render_diagnostics()
    );
    assert!(result.is_ok() || result.errors().count() >= 1);
}

#[test]
fn limits_stop_pathological_input() {
    let mut limits = degenview_mql::Limits::SMALL;
    limits.max_ast_nodes = 50;
    let options = Options {
        limits,
        ..Options::default()
    };
    let source = format!("int f() {{ return {}1; }}", "1 + ".repeat(200));
    let result = parse(&source, &options);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::NodeLimit || d.code == Code::SourceLimit),
        "{}",
        result.render_diagnostics()
    );
    assert!(result.diagnostics.len() < 50);
}

#[test]
fn diagnostics_render_in_source_coordinates() {
    let result = parse("int x = ;", &ParseOptions::default());
    let rendered = result.render_diagnostics();
    assert!(rendered.contains("MQL2003"), "{rendered}");
    assert!(rendered.contains("<script>:1:"), "{rendered}");
}
