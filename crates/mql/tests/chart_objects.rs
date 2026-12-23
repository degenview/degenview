//! Stage 5 chart-object and chart-property neutral state tests.

use degenview_mql::Diagnostic;
use degenview_mql::runtime::{ChartObject, Host, RuntimeOutput};
use degenview_mql::{Interpreter, Limits, ParseOptions, Value, lower, parse};

struct ChartHost;

impl Host for ChartHost {
    fn now_ms(&self) -> i64 {
        1_798_000_000_000
    }
    fn chart_id(&self) -> i64 {
        123
    }
    fn symbol(&self) -> &str {
        "EURUSD"
    }
    fn period(&self) -> i32 {
        16385
    }
}

fn run(
    source: &str,
    function: &str,
) -> (
    Value,
    Vec<RuntimeOutput>,
    Vec<ChartObject>,
    degenview_mql::runtime::ChartState,
) {
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let host = ChartHost;
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    let value = interp
        .run(function, vec![])
        .unwrap_or_else(|error| panic!("{}: {}", error.code.id(), error.message));
    let outputs = interp.take_outputs();
    let objects = interp.chart_objects().to_vec();
    let state = interp.chart_state().clone();
    (value, outputs, objects, state)
}

#[test]
fn object_lifecycle_properties_and_chart_functions() {
    let source = r#"
int Objects()
{
    long chart = ChartID();
    bool ok1 = ObjectCreate(chart, "Trend", OBJ_TREND, 0, 1000, 1.2, 2000, 1.3);
    bool okdup = ObjectCreate(chart, "Trend", OBJ_TREND, 0, 0, 0);
    bool ok2 = ObjectCreate("HLine", OBJ_HLINE, 0, 0, 1.5);
    ObjectSetInteger(chart, "Trend", OBJPROP_COLOR, 255);
    ObjectSetInteger(chart, "Trend", OBJPROP_WIDTH, 2);
    ObjectSetDouble(chart, "Trend", OBJPROP_PRICE, 0, 1.25);
    ObjectSetString(chart, "Trend", OBJPROP_TEXT, "hello");
    int col = (int)ObjectGetInteger(chart, "Trend", OBJPROP_COLOR);
    int width = (int)ObjectGetInteger(chart, "Trend", OBJPROP_WIDTH);
    double price = ObjectGetDouble(chart, "Trend", OBJPROP_PRICE, 0);
    string text = ObjectGetString(chart, "Trend", OBJPROP_TEXT);
    int found = ObjectFind(chart, "Trend");
    int total = ObjectsTotal(chart, -1);
    string first = ObjectName(chart, 0);
    bool moved = ObjectMove(chart, "Trend", 1, 3000, 1.7);
    datetime tmid = ObjectGetTimeByValue(chart, "Trend", 1.45);
    double vmid = ObjectGetValueByTime(chart, "Trend", 2000);
    ChartSetInteger(chart, CHART_SHOW, 1);
    ChartSetDouble(chart, 5, 4.0);
    ChartSetString(chart, 999, "cfg");
    int ci = (int)ChartGetInteger(chart, CHART_SHOW);
    double cd = ChartGetDouble(chart, 5);
    string cs = ChartGetString(chart, 999);
    ChartRedraw(chart);
    int deleted = 0;
    if(ObjectDelete(chart, "HLine")) deleted = 1;
    int total2 = ObjectsTotal(chart, -1);
    int removed = ObjectsDeleteAll(chart, "T");
    int total3 = ObjectsTotal(chart, -1);
    if(!ok1 || okdup || !ok2 || col != 255 || width != 2 || found != 0 || total != 2 || first != "Trend" || !moved || tmid != 2000 || ci != 1 || cd != 4.0 || cs != "cfg" || deleted != 1 || total2 != 1 || removed != 1 || total3 != 0)
        return -1;
    return ((int)(price * 100.0) * 1000 + (int)(vmid * 100.0)) * 100 + (int)StringLen(text);
}
"#;
    let (value, outputs, objects, state) = run(source, "Objects");
    // price 1.25 -> 125; vmid 1.45 -> 145; text length 5 => ((125*1000+145)*100+5)=12_514_505
    assert_eq!(value, Value::Int(12_514_505));
    assert!(objects.is_empty());
    assert_eq!(state.chart_integers.get(&(123, 46, 0)), Some(&1));
    assert_eq!(state.chart_doubles.get(&(123, 5, 0)), Some(&4.0));
    assert_eq!(
        state.chart_strings.get(&(123, 999, 0)).map(String::as_str),
        Some("cfg")
    );
    assert_eq!(state.redraws, 1);
    assert!(
        outputs
            .iter()
            .any(|output| matches!(output, RuntimeOutput::ChartRedraw))
    );
    assert!(outputs.iter().any(
        |output| matches!(output, RuntimeOutput::ChartObjectDeleted(name) if name == "Trend")
    ));
}

#[test]
fn object_properties_are_stored_and_modifiable() {
    let source = r#"
void Setup()
{
    ObjectCreate(0, "Rect", OBJ_RECTANGLE, 0, 1000, 1.1, 2000, 1.4);
    ObjectSetInteger(0, "Rect", OBJPROP_LEVELCOLOR, 0, 111);
    ObjectSetInteger(0, "Rect", OBJPROP_LEVELCOLOR, 1, 222);
    ObjectSetInteger(0, "Rect", OBJPROP_LEVELWIDTH, 1, 3);
    ObjectSetDouble(0, "Rect", OBJPROP_LEVELVALUE, 1, 1.25);
    ObjectSetString(0, "Rect", OBJPROP_LEVELTEXT, 0, "level0");
    ObjectSetString(0, "Rect", OBJPROP_LEVELTEXT, 1, "level1");
}
"#;
    let (_, _, objects, _) = run(source, "Setup");
    assert_eq!(objects.len(), 1);
    let object = &objects[0];
    assert_eq!(object.name, "Rect");
    assert_eq!(object.chart_id, 123);
    assert_eq!(object.object_type, 20);
    assert_eq!(object.points, vec![(1000, 1.1), (2000, 1.4)]);
    assert_eq!(object.integer_property(201, 0), Some(111));
    assert_eq!(object.integer_property(201, 1), Some(222));
    assert_eq!(object.integer_property(203, 1), Some(3));
    assert_eq!(object.double_property(204, 1), Some(1.25));
    assert_eq!(object.string_property(205, 0), Some("level0"));
    assert_eq!(object.string_property(205, 1), Some("level1"));
}

#[test]
fn invalid_names_duplicates_and_missing_objects_fail_cleanly() {
    let source = r#"
int Validate()
{
    string empty = "";
    bool a = ObjectCreate(123, empty, OBJ_HLINE, 0, 0, 1.0);
    string tooLong = "1234567890123456789012345678901234567890123456789012345678901234";
    bool b = ObjectCreate(123, tooLong, OBJ_HLINE, 0, 0, 1.0);
    bool c = ObjectCreate(123, "Good", OBJ_HLINE, 0, 0, 1.0);
    bool d = ObjectCreate(123, "Good", OBJ_HLINE, 0, 0, 2.0);
    bool e = ObjectDelete(123, "Missing");
    bool f = ObjectMove(123, "Missing", 0, 1, 2.0);
    bool g = ObjectSetInteger(123, "Missing", OBJPROP_WIDTH, 1);
    int h = ObjectFind(123, "Missing");
    if(a || b || !c || d || e || f || g || h != -1)
        return -1;
    return ObjectsTotal(123, -1) * 10 + ObjectFind(123, "Good");
}
"#;
    let (value, _, objects, _) = run(source, "Validate");
    assert_eq!(value, Value::Int(10));
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].name, "Good");
}

#[test]
fn unmapped_objects_and_properties_emit_named_warnings_with_fallback() {
    let source = r#"
void Build()
{
    ObjectCreate(123, "Mapped", OBJ_TREND, 0, 1000, 1.2, 2000, 1.3);
    ObjectCreate(123, "Unmapped", OBJ_BUTTON, 0, 0, 1.0);
    ObjectSetInteger(123, "Unmapped", 9999, 7);
    int value = (int)ObjectGetInteger(123, "Unmapped", 9999);
    ObjectSetInteger(123, "Unmapped", OBJPROP_WIDTH, 2);
}
"#;
    let (_, outputs, objects, _) = run(source, "Build");
    assert_eq!(objects.len(), 2);
    assert_eq!(objects[1].name, "Unmapped");
    assert_eq!(objects[1].object_type, 103);
    assert_eq!(objects[1].integer_property(9999, 0), Some(7));
    assert_eq!(objects[1].integer_property(2, 0), Some(2));
    let warnings: Vec<&Diagnostic> = outputs
        .iter()
        .filter_map(|output| match output {
            RuntimeOutput::Warning(diagnostic) => Some(diagnostic),
            _ => None,
        })
        .collect();
    assert_eq!(warnings.len(), 3);
    assert!(
        warnings
            .iter()
            .all(|warning| warning.code.id().starts_with("MQL7"))
    );
    assert!(warnings[0].message.contains("OBJ_BUTTON"));
    assert!(warnings[1].message.contains("OBJPROP_OTHER"));
    assert!(warnings[2].message.contains("OBJPROP_OTHER"));
    assert!(
        outputs
            .iter()
            .any(|output| matches!(output, RuntimeOutput::Warning(_)))
    );
}
