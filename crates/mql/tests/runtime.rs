use degenview_mql::{
    FixedHost, Interpreter, Limits, ParseOptions, RuntimeOutput, Value, lower, parse,
};

fn run_with(
    source: &str,
    function: &str,
    args: Vec<Value>,
    limits: Limits,
    host: &FixedHost,
) -> (Result<Value, degenview_mql::Diagnostic>, Vec<RuntimeOutput>) {
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "parse diagnostics:\n{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(
        checked.is_ok(),
        "checker rejected source:\n{}",
        checked
            .diagnostics
            .iter()
            .map(|d| format!("{}[{}]: {}", d.severity.as_str(), d.code.id(), d.message))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, host, limits);
    let result = interp.run(function, args);
    let outputs = interp.take_outputs();
    (result, outputs)
}

fn run(
    source: &str,
    function: &str,
    args: Vec<Value>,
) -> (Result<Value, degenview_mql::Diagnostic>, Vec<RuntimeOutput>) {
    let host = FixedHost::new(1_798_000_000_000);
    run_with(source, function, args, Limits::default(), &host)
}

fn int(n: i64) -> Value {
    Value::Int(n)
}

#[test]
fn arithmetic_and_integer_semantics() {
    let source = r#"
int Add(int a, int b) { return a + b; }
int Div(int a, int b) { return a / b; }
int Mod(int a, int b) { return a % b; }
double FloatDiv(double a, double b) { return a / b; }
int Precedence() { return 2 + 3 * 4 - 10 / 2; }
int Neg(int a) { return -a; }
int BitOps(int a, int b) { return (a << 2) | (b & 3) ^ 1; }
double Casts() { return (double)7 / 2 + (double)(int)3.9; }
double MathFns() { return MathMod(-7.0, 2.0) + MathMax(2, 5) + MathAbs(-3.5) + MathRound(2.5); }
"#;
    assert_eq!(run(source, "Add", vec![int(2), int(3)]).0.unwrap(), int(5));
    assert_eq!(run(source, "Div", vec![int(7), int(2)]).0.unwrap(), int(3));
    assert_eq!(
        run(source, "Div", vec![int(-7), int(2)]).0.unwrap(),
        int(-3)
    );
    assert_eq!(
        run(source, "Mod", vec![int(-7), int(2)]).0.unwrap(),
        int(-1)
    );
    assert_eq!(
        run(
            source,
            "FloatDiv",
            vec![Value::Float(1.0), Value::Float(4.0)]
        )
        .0
        .unwrap(),
        Value::Float(0.25)
    );
    assert_eq!(run(source, "Precedence", vec![]).0.unwrap(), int(9));
    assert_eq!(run(source, "Neg", vec![int(-5)]).0.unwrap(), int(5));
    assert_eq!(
        run(source, "BitOps", vec![int(1), int(2)]).0.unwrap(),
        int(7)
    );
    assert_eq!(run(source, "Casts", vec![]).0.unwrap(), Value::Float(6.5));
    assert_eq!(
        run(source, "MathFns", vec![]).0.unwrap(),
        Value::Float(10.5)
    );
}

#[test]
fn runtime_division_by_zero_is_a_named_error() {
    let source = "int Div(int a, int b) { return a / b; }";
    let (result, _) = run(source, "Div", vec![int(1), int(0)]);
    let error = result.unwrap_err();
    assert_eq!(error.code.id(), "MQL4003");
}

#[test]
fn strings_and_conversions() {
    let source = r#"
string Build(string text)
{
    string part = StringSubstr(text, 1, 3);
    int pos = StringFind(text, "bc");
    string replaced = text;
    StringReplace(replaced, "b", "X");
    string number = IntegerToString(42, 5, 48);
    string formatted = DoubleToString(1.23456, 3);
    double normalized = NormalizeDouble(1.23456, 3);
    string lower = "ABC";
    bool lower_ok = StringToLower(lower);
    return part + "|" + IntegerToString(pos) + "|" + replaced + "|" + number + "|" + formatted + "|" + DoubleToString(normalized, 3) + "|" + lower + "|" + (lower_ok ? "1" : "0");
}
void PrintValues()
{
    Print("a", 1, DoubleToString(2.5, 2));
    PrintFormat("%d-%s-%.2f", 7, "x", 1.5);
    Alert("alert", " ", "text");
    Comment("comment", " ", 9);
}
"#;
    let (result, outputs) = run(source, "Build", vec![Value::String("abcdef".to_owned())]);
    assert_eq!(
        result.unwrap(),
        Value::String("bcd|1|aXcdef|00042|1.235|1.235|abc|1".to_owned())
    );
    let (_, outputs2) = run(source, "PrintValues", vec![]);
    assert!(outputs.is_empty());
    assert!(matches!(outputs2.first(), Some(RuntimeOutput::Print(line)) if line == "a12.50"));
    assert!(matches!(outputs2.get(1), Some(RuntimeOutput::Print(line)) if line == "7-x-1.50"));
    assert!(matches!(outputs2.get(2), Some(RuntimeOutput::Alert(line)) if line == "alert text"));
    assert!(matches!(outputs2.get(3), Some(RuntimeOutput::Comment(line)) if line == "comment 9"));
}

#[test]
fn arrays_series_and_builtins() {
    let source = r#"
int Arrays()
{
    int values[];
    ArrayResize(values, 5);
    values[0] = 5;
    values[1] = 1;
    values[2] = 4;
    values[3] = 2;
    values[4] = 3;
    ArrayResize(values, 7);
    values[5] = 9;
    values[6] = 0;
    ArraySort(values);
    int total = 0;
    for(int i = 0; i < ArraySize(values); i++)
        total += values[i];
    ArrayInsert(values, 0, 10);
    ArrayRemove(values, ArraySize(values) - 1, 1);
    ArrayReverse(values, 0, 2);
    int max = values[ArrayMaximum(values, 0, WHOLE_ARRAY)];
    int min = values[ArrayMinimum(values, 0, WHOLE_ARRAY)];
    double copy[];
    ArrayResize(copy, 3);
    ArrayCopy(copy, values, 0, 0, 3);
    ArraySetAsSeries(copy, true);
    double first_in_series = copy[0];
    return total + values[0] * 100 + max * 10 + min + (int)first_in_series;
}
double Initialized()
{
    double data[4];
    ArrayInitialize(data, 2.5);
    ArrayFill(data, 1, 2, 1.5);
    double sum = 0;
    for(int i = 0; i < 4; i++)
        sum += data[i];
    return sum;
}
"#;
    let (result, _) = run(source, "Arrays", vec![]);
    // values after sort: 0,1,2,3,4,5,9; total=24; insert 10 front -> 10,0,1,2,3,4,5,9; remove last 9; reverse first two -> 0,10,1,2,3,4,5; max=10 min=0; copy first 3 = 0,10,1; series index0 = last = 1. result=24+0+100+0+1=125
    assert_eq!(result.unwrap(), int(125));
    let (result, _) = run(source, "Initialized", vec![]);
    assert_eq!(result.unwrap(), Value::Float(8.0));
}

#[test]
fn structs_classes_constructors_and_operators() {
    let source = r#"
struct SamplePoint
{
    int x;
    int y;
};

int Structs()
{
    SamplePoint a = {1, 2};
    SamplePoint b = a;
    b.x = 10;
    return a.x + b.x + a.y + b.y;
}

class Base
{
protected:
    int value;
public:
    Base(int v) : value(v) {}
    virtual int get() const { return value; }
    int add(int other) const { return value + other; }
    int operator+(int other) const { return value * 2 + other; }
};

class Derived : public Base
{
public:
    Derived(int v) : Base(v) {}
    int get() const override { return value + 100; }
};

int Classes()
{
    Base *base = new Base(3);
    Derived *derived = new Derived(4);
    Base *poly = derived;
    int result = base.get() + derived.get() + poly.get() + base.add(2) + (base + 5) + (derived + 1);
    delete base;
    delete derived;
    return result;
}

int Deleted()
{
    Base *base = new Base(1);
    delete base;
    return base.get();
}
"#;
    let (result, _) = run(source, "Structs", vec![]);
    assert_eq!(result.unwrap(), int(15));
    let (result, _) = run(source, "Classes", vec![]);
    // base.get=3, derived.get=104, poly.get should dispatch virtual -> 104, base.add(2)=5, base+5=11, derived+1=9 -> 236
    assert_eq!(result.unwrap(), int(236));
    let (result, _) = run(source, "Deleted", vec![]);
    assert_eq!(result.unwrap_err().code.id(), "MQL4005");
}

#[test]
fn references_function_pointers_globals_and_statics() {
    let source = r#"
int g_counter = 10;
static int g_initialized = Compute();

int Compute() { return 5; }

void Swap(int &a, int &b)
{
    int temp = a;
    a = b;
    b = temp;
}

void AddToArray(int values[], int delta)
{
    for(int i = 0; i < ArraySize(values); i++)
        values[i] += delta;
}

typedef int (*Binary)(int a, int b);

int Subtract(int a, int b) { return a - b; }

int Apply(Binary fn, int a, int b) { return fn(a, b); }

int NextCounter()
{
    static int local_counter = 0;
    local_counter++;
    g_counter++;
    return local_counter * 100 + g_counter;
}

int References()
{
    int x = 1;
    int y = 2;
    Swap(x, y);
    int values[] = {1, 2, 3};
    AddToArray(values, 10);
    Binary fn = Subtract;
    return x * 1000 + y * 100 + values[2] + Apply(fn, 9, 4);
}
"#;
    let host = FixedHost::default();
    let parsed = parse(source, &ParseOptions::default());
    assert!(parsed.diagnostics.is_empty());
    let checked = parsed.check();
    assert!(
        checked.is_ok(),
        "{:?}",
        checked
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    let refs = interp.run("References", vec![]).unwrap();
    // x=2,y=1, values[2]=13, Subtract(9,4)=5 -> 2013+5=2018
    assert_eq!(refs, int(2118));
    assert_eq!(interp.run("NextCounter", vec![]).unwrap(), int(111)); // local 1, global 11
    assert_eq!(interp.run("NextCounter", vec![]).unwrap(), int(212)); // local 2, global 12
    // globals initialized once, g_initialized compute worked without crashing.
}

#[test]
fn control_flow_switch_and_recursion() {
    let source = r#"
int Factorial(int n)
{
    if(n <= 1)
        return 1;
    return n * Factorial(n - 1);
}

int Switch(int value)
{
    int result = 0;
    switch(value)
    {
        case 1:
            result += 1;
        case 2:
            result += 2;
            break;
        case 3:
            result = 30;
            break;
        default:
            result = -1;
            break;
    }
    return result;
}

int Loops()
{
    int total = 0;
    for(int i = 0; i < 10; i++)
    {
        if(i % 2 == 0)
            continue;
        if(i > 7)
            break;
        total += i;
    }
    int j = 3;
    while(j > 0)
    {
        total += j;
        j--;
    }
    do
    {
        total += 10;
    }
    while(false);
    return total;
}
"#;
    assert_eq!(run(source, "Factorial", vec![int(6)]).0.unwrap(), int(720));
    assert_eq!(run(source, "Switch", vec![int(1)]).0.unwrap(), int(3));
    assert_eq!(run(source, "Switch", vec![int(2)]).0.unwrap(), int(2));
    assert_eq!(run(source, "Switch", vec![int(3)]).0.unwrap(), int(30));
    assert_eq!(run(source, "Switch", vec![int(9)]).0.unwrap(), int(-1));
    assert_eq!(run(source, "Loops", vec![]).0.unwrap(), int(32)); // 1+3+5+7=16 + 3+2+1=6 +10
}

#[test]
fn datetime_and_date_functions() {
    let source = r#"
int DateTime()
{
    datetime epoch = D'1970.01.02 03:04:05';
    MqlDateTime parts;
    TimeToStruct(epoch, parts);
    int y = parts.year;
    int mon = parts.mon;
    int day = parts.day;
    int hour = parts.hour;
    int minute = parts.min;
    int second = parts.sec;
    datetime back = StructToTime(parts);
    int string_time = (int)StringToTime("2026.12.23 11:30:59");
    datetime now = TimeCurrent();
    return y + mon + day + hour + minute + second + (int)(back - epoch) + (int)(now / 1000000) + string_time % 1000;
}
int DateParts()
{
    datetime value = D'2026.12.23 11:30:59';
    MqlDateTime parts;
    TimeToStruct(value, parts);
    return parts.year * 10000 + parts.mon * 100 + parts.day + parts.hour + parts.min + parts.sec + parts.day_of_week + parts.day_of_year;
}
string FormatTime()
{
    return TimeToString(D'2026.12.23 11:30:59', 3);
}
string FormatTimeSeconds()
{
    return TimeToString(D'2026.12.23 11:30:59', 5);
}
string FormatTimeEpoch()
{
    return TimeToString(D'2026.12.23 11:30:59', 0);
}
"#;
    let (result, _) = run(source, "DateTime", vec![]);
    assert!(result.is_ok(), "{:?}", result);
    let (result, _) = run(source, "FormatTime", vec![]);
    assert_eq!(
        result.unwrap(),
        Value::String("2026.12.23 11:30".to_owned())
    );
    let (result, _) = run(source, "FormatTimeSeconds", vec![]);
    assert_eq!(
        result.unwrap(),
        Value::String("2026.12.23 11:30:59".to_owned())
    );
    let (result, _) = run(source, "FormatTimeEpoch", vec![]);
    assert_eq!(result.unwrap(), Value::String("1798025459".to_owned()));
    let (result, _) = run(source, "DateParts", vec![]);
    assert_eq!(result.unwrap(), int(20261223 + 11 + 30 + 59 + 3 + 357));
}

#[test]
fn error_state_and_limits() {
    let source = r#"
int Errors()
{
    ResetLastError();
    int before = GetLastError();
    SetUserError(42);
    int after = GetLastError();
    return before * 1000 + after;
}
int Infinite()
{
    int x = 0;
    while(true)
        x++;
    return x;
}
int Deep(int n)
{
    if(n == 0)
        return 0;
    return Deep(n - 1) + 1;
}
"#;
    assert_eq!(run(source, "Errors", vec![]).0.unwrap(), int(42));
    let limits = Limits {
        max_instructions: 5_000,
        ..Limits::default()
    };
    let host = FixedHost::default();
    let (result, _) = run_with(source, "Infinite", vec![], limits, &host);
    assert_eq!(result.unwrap_err().code.id(), "MQL4008");
    let limits = Limits {
        max_call_depth: 5,
        ..Limits::default()
    };
    let (result, _) = run_with(source, "Deep", vec![int(10)], limits, &host);
    assert_eq!(result.unwrap_err().code.id(), "MQL4009");
}

#[test]
fn parse_fuzz_smoke_check_and_lower() {
    // lower() and a tiny run over the valid corpus must not panic.
    let host = FixedHost::default();
    for source in [
        include_str!("../conformance/valid/script_basic.mq5"),
        include_str!("../corpus/valid/basics.mq5"),
    ] {
        let parsed = parse(source, &ParseOptions::default());
        assert!(parsed.diagnostics.is_empty());
        let checked = parsed.check();
        let lowered = lower(checked.program);
        let mut interp = Interpreter::new(lowered, &host, Limits::default());
        let _ = interp.run("OnStart", vec![]);
    }
}

#[test]
fn floats_and_numeric_casts_follow_widths() {
    let source = r#"
int Narrow()
{
    char c = (char)300;
    uchar uc = (uchar)-1;
    short s = (short)70000;
    int i = (int)3.99;
    return c + uc + s + i;
}
double FloatPrecision()
{
    float f = 0.1;
    return (double)f;
}
"#;
    // char(300)=44, uchar(-1)=255, short(70000)=4464, int(3.99)=3 => 4766
    assert_eq!(
        run(source, "Narrow", vec![]).0.unwrap(),
        int(44 + 255 + 4464 + 3)
    );
    let (value, _) = run(source, "FloatPrecision", vec![]);
    let expected = f64::from(0.1_f32);
    assert_eq!(value.unwrap().as_f64().unwrap(), expected);
}
