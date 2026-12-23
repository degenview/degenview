//! Oracle-pinned stage 3 runtime behaviours measured on MetaTrader 5 build 6416
//! (MetaEditor/MetaTrader 5 on Windows; see oracle/measurements/).

use degenview_mql::{
    FixedHost, Interpreter, Limits, ParseOptions, RuntimeOutput, Value, lower, parse,
};

fn run_outputs(
    source: &str,
    function: &str,
    now_ms: i64,
) -> (Result<Value, String>, Vec<RuntimeOutput>) {
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let host = FixedHost::new(now_ms);
    let mut interpreter = Interpreter::new(lowered, &host, Limits::default());
    let result = interpreter
        .run(function, vec![])
        .map_err(|error| format!("{}: {}", error.code.id(), error.message));
    (result, interpreter.take_outputs())
}

fn run_text(source: &str, function: &str, now_ms: i64) -> String {
    let (result, _) = run_outputs(source, function, now_ms);
    match result {
        Ok(Value::String(text)) => text,
        other => panic!("expected string result, got {other:?}"),
    }
}

fn run_int(source: &str, function: &str, now_ms: i64) -> i64 {
    let (result, _) = run_outputs(source, function, now_ms);
    match result {
        Ok(value) => value
            .as_i64()
            .unwrap_or_else(|| panic!("not integer: {value:?}")),
        Err(error) => panic!("runtime error: {error}"),
    }
}

fn printed_line(outputs: &[RuntimeOutput], index: usize) -> String {
    match outputs.get(index) {
        Some(RuntimeOutput::Print(line)) => line.clone(),
        other => panic!("expected print line {index}, got {other:?}"),
    }
}

#[test]
fn default_double_print_format_matches_mt5() {
    let source = r#"
void Probe()
{
    Print("1.5|1.0|", 1.0 / 3.0, "|", 1e20, "|", -0.0);
    Print(true, "|", false, "|", 42, "|", C'16,32,255');
    Print(1e16, "|", 1e17, "|", 1e18, "|", 1e19, "|", 1e20, "|", 1e21, "|", 1.2345678901234567e16, "|", 1.2345678901234567e17, "|", 1.2345678901234567e18, "|", 1.2345678901234567e19, "|", 1.2345678901234567e20, "|", 9.999999999999999e19, "|", 1.7976931348623157e308);
    Print(1e-7, "|", 1e-8, "|", 1e-9, "|", 1e-10, "|", 1e-15, "|", 1e-16, "|", 1e-20, "|", 1.2345678901234567e-7, "|", 1.2345678901234567e-8, "|", 1.2345678901234567e-10, "|", 1.2345678901234567e-20, "|", 5e-324);
    Print(123.0, "|", 1e6, "|", 1e7, "|", 1e8, "|", 1.5e16, "|", 1.5e19, "|", 1.5e20);
    Print(1.2e-7, "|", 1.23e-7, "|", 1.234e-7, "|", 1.2345e-7, "|", 1.23456789e-7, "|", 1.23456789012345e-7, "|", 0.0000012345, "|", 0.00000012345, "|", 0.000000012345, "|", 0.0000000012345, "|", 0.00000000012345);
    Print(1.2345678901234567e-1, "|", 1.2345678901234567e-2, "|", 1.2345678901234567e-3, "|", 1.2345678901234567e-4, "|", 1.2345678901234567e-5, "|", 1.2345678901234567e-6, "|", 1.2345678901234567e-7);
    Print(99999999999999980.0, "|", 99999999999999990.0, "|", 100000000000000000.0, "|", 123456789012345680.0, "|", 123456789012345670.0);
    double z = StringToDouble("0.0");
    Print(MathSqrt(-1.0), "|", 1.0 / z, "|", -1.0 / z);
}
"#;
    let (_, outputs) = run_outputs(source, "Probe", 1_798_000_000_000);
    assert!(matches!(outputs.first(), Some(RuntimeOutput::Print(_))));
    // The first line's leading "1.5|1.0|" is literal text in this probe.
    assert_eq!(
        printed_line(&outputs, 0),
        "1.5|1.0|0.3333333333333333|1e+20|-0.0"
    );
    assert_eq!(printed_line(&outputs, 1), "true|false|42|16,32,255");
    assert_eq!(
        printed_line(&outputs, 2),
        "10000000000000000.0|1e+17|1e+18|1e+19|1e+20|1e+21|12345678901234568.0|1.2345678901234566e+17|1.2345678901234568e+18|1.2345678901234567e+19|1.2345678901234567e+20|9.999999999999998e+19|1.7976931348623157e+308"
    );
    assert_eq!(
        printed_line(&outputs, 3),
        "0.0000001|0.00000001|0.000000001|1e-10|1e-15|1e-16|1e-20|1.2345678901234566e-07|1.2345678901234567e-08|1.2345678901234568e-10|1.2345678901234567e-20|5e-324"
    );
    assert_eq!(
        printed_line(&outputs, 4),
        "123.0|1000000.0|10000000.0|100000000.0|15000000000000000.0|1.5e+19|1.5e+20"
    );
    assert_eq!(
        printed_line(&outputs, 5),
        "0.00000012|0.000000123|1.234e-07|1.2345e-07|1.23456789e-07|1.23456789012345e-07|0.0000012345|1.2345e-07|1.2345e-08|1.2345e-09|1.2345e-10"
    );
    assert_eq!(
        printed_line(&outputs, 6),
        "0.12345678901234566|0.012345678901234567|0.0012345678901234567|0.00012345678901234567|0.000012345678901234568|0.0000012345678901234567|1.2345678901234566e-07"
    );
    assert_eq!(
        printed_line(&outputs, 7),
        "99999999999999980.0|99999999999999980.0|1e+17|1.2345678901234568e+17|1.2345678901234566e+17"
    );
    assert_eq!(printed_line(&outputs, 8), "-nan|inf|-inf");
}

#[test]
fn double_to_string_and_normalize_match_mt5() {
    let source = r#"
string Dts()
{
    return DoubleToString(1.5, 0) + "|" + DoubleToString(1.5, 2) + "|" + DoubleToString(1.23456789, 8) + "|" + DoubleToString(1.23456789, 3) + "|" + DoubleToString(2.5, 0) + "|" + DoubleToString(-2.5, 0) + "|" + DoubleToString(1.005, 2) + "|" + DoubleToString(1e-7, 8) + "|" + DoubleToString(1e20, 8) + "|" + DoubleToString(-0.0, 2);
}
string DtsMore()
{
    return DoubleToString(1.2345, -2) + "|" + DoubleToString(1.25, 1) + "|" + DoubleToString(1.35, 1) + "|" + DoubleToString(1.015, 2) + "|" + DoubleToString(2.675, 2) + "|" + DoubleToString(0.5, 0) + "|" + DoubleToString(-0.5, 0) + "|" + DoubleToString(0.0, 2) + "|" + DoubleToString(1.2345, -1) + "|" + DoubleToString(0.0012345, -4) + "|" + DoubleToString(123456789.0, -2) + "|" + DoubleToString(0.0, -2) + "|" + DoubleToString(-1.2345, -2);
}
string DtsTies()
{
    return DoubleToString(1.25, -1) + "|" + DoubleToString(1.35, -1) + "|" + DoubleToString(1.005, -2) + "|" + DoubleToString(2.675, -2) + "|" + DoubleToString(0.5, -1) + "|" + DoubleToString(-0.5, -1) + "|" + DoubleToString(1.0 / 3.0, 17) + "|" + DoubleToString(1.0 / 3.0, -17);
}
string Norm()
{
    return DoubleToString(NormalizeDouble(1.005, 2), 8) + "|" + DoubleToString(NormalizeDouble(1.015, 2), 8) + "|" + DoubleToString(NormalizeDouble(1.055, 2), 8) + "|" + DoubleToString(NormalizeDouble(2.675, 2), 8) + "|" + DoubleToString(NormalizeDouble(0.125, 2), 8) + "|" + DoubleToString(NormalizeDouble(-1.005, 2), 8) + "|" + DoubleToString(NormalizeDouble(0.0049, 2), 8) + "|" + DoubleToString(NormalizeDouble(0.00499999, 2), 8) + "|" + DoubleToString(NormalizeDouble(0.004999999, 2), 8) + "|" + DoubleToString(NormalizeDouble(0.0000000049, 8), 8) + "|" + DoubleToString(NormalizeDouble(0.0000000051, 8), 8);
}
string NormMore()
{
    return DoubleToString(NormalizeDouble(0.125, 0), 8) + "|" + DoubleToString(NormalizeDouble(2.675, 0), 8) + "|" + DoubleToString(NormalizeDouble(-0.0001, 2), 8) + "|" + DoubleToString(NormalizeDouble(-0.0, 2), 8) + "|" + DoubleToString(NormalizeDouble(999999.999, 2), 8) + "|" + DoubleToString(NormalizeDouble(1.234567895, 8), 8) + "|" + DoubleToString(NormalizeDouble(1.234567894999, 8), 8) + "|" + DoubleToString(NormalizeDouble(1.234567891, -1), 9) + "|" + DoubleToString(NormalizeDouble(-0.5, 0), 8) + "|" + DoubleToString(NormalizeDouble(1.235, 3), 8);
}
"#;
    assert_eq!(
        run_text(source, "Dts", 1_798_000_000_000),
        "2|1.50|1.23456789|1.235|3|-3|1.00|0.00000010|100000000000000000000.00000000|-0.00"
    );
    assert_eq!(
        run_text(source, "DtsMore", 1_798_000_000_000),
        "1.23e+00|1.3|1.4|1.01|2.67|1|-1|0.00|1.2e+00|1.2345e-03|1.23e+08|0.00e+00|-1.23e+00"
    );
    assert_eq!(
        run_text(source, "DtsTies", 1_798_000_000_000),
        "1.2e+00|1.4e+00|1.00e+00|2.67e+00|5.0e-01|-5.0e-01|0.3333333333333333|3.3333333333333331e-01"
    );
    assert_eq!(
        run_text(source, "Norm", 1_798_000_000_000),
        "1.01000000|1.02000000|1.06000000|2.68000000|0.13000000|-1.01000000|0.00000000|0.00000000|0.01000000|0.00000000|0.00000001"
    );
    assert_eq!(
        run_text(source, "NormMore", 1_798_000_000_000),
        "0.00000000|3.00000000|0.00000000|0.00000000|1000000.00000000|1.23456790|1.23456789|1.234567891|-1.00000000|1.23500000"
    );
}

#[test]
fn print_format_matches_mt5() {
    let source = r#"
void Fmt()
{
    PrintFormat("%d|%i|%u|%.2f|%s|%x|%X|%%", 42, -7, 12, 1.235, "hi", 255, 255);
    PrintFormat("%g|%e|%.3e|%5d|%-5d|%05d|%+d|%5.2f|%c|%s", 1.23456789, 1.23456789, 1.23456789, 42, 42, 42, 42, 1.235, 65, "hi");
    PrintFormat("%.0f|%.0f|%.1f|%.1f|%8.3f|%-8.3f|%g|%g", 2.5, -2.5, 1.25, 1.35, 1.2345, 1.2345, 0.00001, 1e20);
    PrintFormat("%o|%#x|%G|%.3g|%.3g|%.3g|% d|%+f|%8.2f|%-8.2f|%08d|%d|%x", 8, 255, 0.00001, 1234.5678, 0.000123456, 9.99999, 42, 1.5, 12.345, 12.345, -42, -42, -1);
    PrintFormat("[%10s]|[%-10s]|[%.3s]|%e|%E", "abc", "abc", "abcdef", -0.00012345, 12345.6789);
}
"#;
    let (_, outputs) = run_outputs(source, "Fmt", 1_798_000_000_000);
    assert_eq!(printed_line(&outputs, 0), "42|-7|12|1.24|hi|ff|FF|%");
    assert_eq!(
        printed_line(&outputs, 1),
        "1.23457|1.234568e+00|1.235e+00|   42|42   |00042|+42| 1.24|A|hi"
    );
    assert_eq!(
        printed_line(&outputs, 2),
        "2|-2|1.2|1.4|   1.234|1.234   |1e-05|1e+20"
    );
    assert_eq!(
        printed_line(&outputs, 3),
        "10|0xff|1E-05|1.23e+03|0.000123|10| 42|+1.500000|   12.35|12.35   |-0000042|-42|ffffffff"
    );
    assert_eq!(
        printed_line(&outputs, 4),
        "[       abc]|[abc       ]|[abc]|-1.234500e-04|1.234568E+04"
    );
}

#[test]
fn strings_and_methods_match_mt5() {
    let source = r#"
string Conversions()
{
    return IntegerToString(StringToInteger("  -42abc")) + "|" + IntegerToString(StringToInteger("abc")) + "|" + IntegerToString(StringToInteger("42.9")) + "|" + IntegerToString(StringToInteger("0x10")) + "|" + IntegerToString(StringToInteger("9223372036854775808")) + "|" + IntegerToString(StringToInteger("-9223372036854775809")) + "|" + DoubleToString(StringToDouble(" 1.5e2xyz"), 2) + "|" + DoubleToString(StringToDouble("0x10"), 2) + "|" + DoubleToString(StringToDouble(".5"), 2) + "|" + DoubleToString(StringToDouble("5."), 2);
}
string Mutating()
{
    string a = "  Abc  ";
    int t1 = StringTrimLeft(a);
    string b = "  Abc  ";
    int t2 = StringTrimRight(b);
    string c = "AbC123";
    bool o1 = StringToLower(c);
    string d = "AbC123";
    bool o2 = StringToUpper(d);
    string e = "hello";
    bool f1 = StringFill(e, 'y');
    string f = "hello";
    bool f2 = StringInit(f, 3, 'x');
    string g = "abc";
    int sc = StringSetCharacter(g, 1, 'Z');
    int gc = StringGetCharacter(g, 1);
    return IntegerToString(t1) + "|" + a + "|" + IntegerToString(t2) + "|" + b + "|" + (o1 ? "1" : "0") + c + "|" + (o2 ? "1" : "0") + d + "|" + (f1 ? "1" : "0") + e + "|" + (f2 ? "1" : "0") + f + "|" + IntegerToString(sc) + g + "|" + IntegerToString(gc);
}
string CompareAndSplit()
{
    string parts[];
    string src = "a,b,,c";
    int count = StringSplit(src, ',', parts);
    string sep = "";
    string a = "Abc";
    string b = "abc";
    int c1 = StringCompare(a, b);
    int c2 = StringCompare(a, b, false);
    int c3 = StringCompare("abc", "abd");
    int c4 = StringCompare("abd", "abc");
    int c5 = StringCompare("B", "a");
    int c6 = StringCompare("B", "a", false);
    int c7 = StringCompare("Abc", "abd");
    int c8 = StringCompare("abc", "Abd");
    int c9 = StringCompare("AB", "ab");
    string low = "aB";
    string up = "Ab";
    int c10 = low.Compare(up);
    string formatted = StringFormat("%d|%.2f|%s|%x", 42, 1.235, "hi", 255);
    return IntegerToString(count) + parts[0] + parts[1] + "[" + parts[2] + "]" + parts[3] + "|" + IntegerToString(c1) + "|" + IntegerToString(c2) + "|" + IntegerToString(c3) + "|" + IntegerToString(c4) + "|" + IntegerToString(c5) + "|" + IntegerToString(c6) + "|" + IntegerToString(c7) + "|" + IntegerToString(c8) + "|" + IntegerToString(c9) + "|" + IntegerToString(c10) + "|" + formatted;
}
string Methods()
{
    string sm = "  Abcabc  ";
    int len = sm.Length();
    string sub = sm.Substr(2, 3);
    string sub2 = sm.Substr(2, -1);
    int f1 = sm.Find("bc");
    int f2 = sm.Find("bc", 4);
    int f3 = sm.Find("zz");
    string r = "abcabc";
    int rc = r.Replace("bc", "X");
    string tl = "  Abc  ";
    int tc = tl.TrimLeft();
    string tr = "  Abc  ";
    int trc = tr.TrimRight();
    string ini = "hello";
    bool bi = ini.Init(3, 'x');
    string fil = "hello";
    bool bf = fil.Fill('y');
    string cmp1 = "Abc";
    string cmp2 = "abc";
    int c1 = cmp1.Compare(cmp2);
    int c2 = cmp1.Compare(cmp2, false);
    string parts[];
    string split_src = "a,b,,c";
    int pc = split_src.Split(',', parts);
    return IntegerToString(len) + "|" + sub + "|" + sub2 + "|" + IntegerToString(f1) + "|" + IntegerToString(f2) + "|" + IntegerToString(f3) + "|" + IntegerToString(rc) + "|" + r + "|" + IntegerToString(tc) + "|" + tl + "|" + IntegerToString(trc) + "|" + tr + "|" + (bi ? "1" : "0") + ini + "|" + (bf ? "1" : "0") + fil + "|" + IntegerToString(c1) + "|" + IntegerToString(c2) + "|" + IntegerToString(pc) + parts[0] + parts[1] + "[" + parts[2] + "]" + parts[3];
}
"#;
    assert_eq!(
        run_text(source, "Conversions", 1_798_000_000_000),
        "-42|0|42|0|9223372036854775807|-9223372036854775808|150.00|16.00|0.50|5.00"
    );
    assert_eq!(
        run_text(source, "Mutating", 1_798_000_000_000),
        "2|Abc  |2|  Abc|1abc123|1ABC123|1yyyyy|1xxx|1aZc|90"
    );
    assert_eq!(
        run_text(source, "CompareAndSplit", 1_798_000_000_000),
        "4ab[]c|1|0|-1|1|1|1|-1|-1|1|-1|42|1.24|hi|ff"
    );
    assert_eq!(
        run_text(source, "Methods", 1_800_000_000_000),
        "10|Abc|Abcabc  |3|6|-1|2|aXaX|2|Abc  |2|  Abc|1xxx|1yyyyy|1|0|4ab[]c"
    );
}

#[test]
fn colors_match_mt5() {
    let source = r#"
string Core()
{
    return ColorToString(C'16,32,255', false) + "|" + ColorToString(C'16,32,255', true) + "|" + ColorToString(clrRed, false) + "|" + ColorToString(clrRed, true) + "|" + ColorToString(clrDodgerBlue, true) + "|" + ColorToString(clrTomato, true) + "|" + ColorToString(clrCyan, true) + "|" + ColorToString(clrMagenta, true) + "|" + ColorToString(clrWhite, true) + "|" + ColorToString(clrBlack, true);
}
string Parsing()
{
    string red = clrRed;
    return ColorToString(StringToColor("255,0,0"), true) + "|" + ColorToString(StringToColor("clrRed"), true) + "|" + ColorToString(StringToColor("clrdodgerblue"), true) + "|" + ColorToString(StringToColor(" 16 , 32 , 255 "), false) + "|" + ColorToString(StringToColor("1 2 3"), false) + "|" + ColorToString(StringToColor("0x00FF2010"), false) + "|" + ColorToString(StringToColor("0x000000FF"), false) + "|" + ColorToString(StringToColor("0x10,0x20,0xFF"), false) + "|" + ColorToString(StringToColor("300,2,3"), false) + "|" + ColorToString(StringToColor("clrNope"), false) + "|" + red;
}
"#;
    assert_eq!(
        run_text(source, "Core", 1_798_000_000_000),
        "16,32,255|16,32,255|255,0,0|clrRed|clrDodgerBlue|clrTomato|clrAqua|clrFuchsia|clrWhite|clrBlack"
    );
    assert_eq!(
        run_text(source, "Parsing", 1_798_000_000_000),
        "clrRed|clrRed|clrDodgerBlue|16,32,255|1,0,0|16,0,0|255,0,0|16,32,255|44,2,3|0,0,0|clrRed"
    );
}

#[test]
fn arrays_and_times_match_mt5() {
    let source = r#"
string ArrayCore()
{
    double fixed3[3] = {1, 2, 3};
    double dyn_init[] = {4, 5, 6, 7};
    double dyn_empty[];
    ResetLastError();
    int r1 = ArrayResize(fixed3, 5);
    int e1 = GetLastError();
    ResetLastError();
    int r2 = ArrayResize(dyn_empty, 3);
    int e2 = GetLastError();
    ResetLastError();
    int r3 = ArrayResize(dyn_empty, -1);
    int e3 = GetLastError();
    ResetLastError();
    ArrayResize(dyn_empty, 0);
    bool s1 = ArraySetAsSeries(fixed3, true);
    bool s2 = ArraySetAsSeries(dyn_empty, true);
    int fixed0 = (int)fixed3[0];
    return (ArrayIsDynamic(fixed3) ? "1" : "0") + (ArrayIsDynamic(dyn_init) ? "1" : "0") + (ArrayIsDynamic(dyn_empty) ? "1" : "0") + "|" + IntegerToString(r1) + "|" + IntegerToString(e1) + "|" + IntegerToString(r2) + "|" + IntegerToString(e2) + "|" + IntegerToString(r3) + "|" + IntegerToString(e3) + "|" + (s1 ? "1" : "0") + "|" + (s2 ? "1" : "0") + "|" + IntegerToString(fixed0) + "|" + IntegerToString(ArraySize(fixed3));
}
string ArrayCopyAndSearch()
{
    int uniq[] = {1, 3, 5, 7};
    int dup[] = {1, 2, 2, 2, 3};
    double src[] = {1, 2, 3, 4};
    double small[3];
    ArrayInitialize(small, 9);
    int c1 = ArrayCopy(small, src);
    double dyn[];
    int c2 = ArrayCopy(dyn, src, 1, 0, 4);
    double dyn_fixed_src[4] = {8, 9, 10, 11};
    double dyn2[2];
    ArrayInitialize(dyn2, 0);
    int c3 = ArrayCopy(dyn2, dyn_fixed_src);
    return IntegerToString(ArrayBsearch(uniq, 2)) + "|" + IntegerToString(ArrayBsearch(uniq, 4)) + "|" + IntegerToString(ArrayBsearch(uniq, 8)) + "|" + IntegerToString(ArrayBsearch(dup, 2)) + "|" + IntegerToString(c1) + "|" + DoubleToString(small[2], 0) + "|" + IntegerToString(c2) + "|" + IntegerToString(ArraySize(dyn)) + "|" + DoubleToString(dyn[0], 0) + "|" + DoubleToString(dyn[4], 0) + "|" + IntegerToString(c3) + "|" + IntegerToString(ArraySize(dyn2));
}
int ArraySizeMethod()
{
    int arr[] = {1, 2, 3, 4};
    double fixed4[3] = {1, 2, 3};
    return arr.Size() * 10 + fixed4.Size();
}
string TimeCore()
{
    datetime stamp = D'2026.12.23 11:30:59';
    string out = TimeToString(stamp);
    for(int mode = 0; mode <= 7; mode++)
    {
        string part = TimeToString(stamp, mode);
        out = out + "|" + part;
    }
    return out;
}
string TimeParsing()
{
    return IntegerToString((long)StringToTime("2026.12.23")) + "|" + IntegerToString((long)StringToTime("2026.12.23 11:30")) + "|" + IntegerToString((long)StringToTime("  2026.12.23   11:30:59  ")) + "|" + IntegerToString((long)StringToTime("")) + "|" + IntegerToString((long)StringToTime("2026/12/23 11:30:59")) + "|" + IntegerToString((long)StringToTime("2026-12-23 11:30:59")) + "|" + IntegerToString((long)StringToTime("2026.12")) + "|" + IntegerToString((long)StringToTime("23.12.2026")) + "|" + IntegerToString((long)StringToTime("20261223")) + "|" + IntegerToString((long)StringToTime("20261223 113059"));
}
string TimeInvalid()
{
    // Invalid dates go through the same month/day arithmetic as the MT5 parser.
    return IntegerToString((long)StringToTime("2026.13.40"));
}
"#;
    assert_eq!(
        run_text(source, "ArrayCore", 1_798_000_000_000),
        "001|-1|4007|3|0|-1|4011|0|1|1|3"
    );
    assert_eq!(
        run_text(source, "ArrayCopyAndSearch", 1_798_000_000_000),
        "0|2|3|1|3|3|4|5|0|4|2|2"
    );
    assert_eq!(run_int(source, "ArraySizeMethod", 1_798_000_000_000), 43);
    assert_eq!(
        run_text(source, "TimeCore", 1_798_000_000_000),
        "2026.12.23 11:30|1798025459|2026.12.23|11:30|2026.12.23 11:30|11:30:59|2026.12.23 11:30:59|11:30:59|2026.12.23 11:30:59"
    );
    assert_eq!(
        run_text(source, "TimeParsing", 1_798_000_000_000),
        "1797984000|1798025400|1798025459|0|1798025459|1798025459|1796083200|1797984000|1797984000|1798025459"
    );
    assert_eq!(
        run_text(source, "TimeInvalid", 1_798_000_000_000),
        "1802131200"
    );
}
