//! Stage 7 hardening: bounds, memory/instruction limits and deterministic stress cases.

use std::fs;
use std::path::Path;

use degenview_mql::runtime::{Bar, Host};
use degenview_mql::{Interpreter, Limits, ParseOptions, Value, lower, parse};

struct StressHost {
    bars: Vec<Bar>,
}

impl Host for StressHost {
    fn now_ms(&self) -> i64 {
        1_798_000_000_000
    }
    fn symbol(&self) -> &str {
        "EURUSD"
    }
    fn period(&self) -> i32 {
        16385
    }
    fn digits(&self) -> i32 {
        5
    }
    fn point(&self) -> f64 {
        0.00001
    }
    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if symbol == "EURUSD" && period == 16385 {
            Some(&self.bars)
        } else {
            None
        }
    }
}

fn run(source: &str, function: &str, limits: Limits) -> Result<Value, String> {
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let host = StressHost { bars: Vec::new() };
    let mut interp = Interpreter::new(lowered, &host, limits);
    interp
        .run(function, Vec::new())
        .map_err(|error| error.code.id().to_owned())
}

#[test]
fn out_of_bounds_array_is_named_error() {
    let source = "int Bad() { int values[2] = {1, 2}; return values[2]; }";
    assert_eq!(
        run(source, "Bad", Limits::default()),
        Err("MQL4002".to_owned())
    );
}

#[test]
fn small_memory_limit_refuses_large_array_and_strings() {
    let source = r#"
int Grow()
{
    int values[];
    int r = ArrayResize(values, 1000000);
    if(r != -1 || GetLastError() != 4004)
        return -1;
    return ArraySize(values);
}
bool BigString()
{
    string s = "abc";
    return StringFill(s, 'x');
}
"#;
    let limits = Limits::SMALL;
    assert_eq!(run(source, "Grow", limits.clone()), Ok(Value::Int(0)));
    // `StringFill` keeps the existing length, so use `StringInit` for allocation growth.
    let source = "bool BigString() { string s = \"abc\"; return StringInit(s, 2000000, 'x'); }";
    assert_eq!(run(source, "BigString", limits), Ok(Value::Bool(false)));
}

#[test]
fn instruction_limit_stops_long_loop_cleanly() {
    let source = "int Spin() { int i = 0; while(i < 1000000) i++; return i; }";
    let limits = Limits {
        max_instructions: 2_000,
        ..Limits::default()
    };
    assert_eq!(run(source, "Spin", limits), Err("MQL4008".to_owned()));
}

#[test]
fn indicator_average_is_deterministic_and_bounded_on_large_history() {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/valid/indicator_average.mq5"),
    )
    .unwrap();
    let parsed = parse(&source, &ParseOptions::default());
    let checked = parsed.check();
    assert!(checked.is_ok());
    let lowered = lower(checked.program);
    let bars: Vec<Bar> = (0..500)
        .map(|i| {
            let price = 1.0 + i as f64 * 0.0001;
            Bar {
                time: 1_700_000_000 + i as i64 * 3600,
                open: price,
                high: price + 0.0002,
                low: price - 0.0002,
                close: price + 0.0001,
                tick_volume: 100,
                real_volume: 0,
                spread: 1,
            }
        })
        .collect();
    let host = StressHost { bars };
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    assert_eq!(result.return_value, 500);
    let last = result.buffers[0].values[499];
    assert!(last.is_finite());
    let second = interp.run_on_calculate(500).unwrap();
    assert_eq!(second.return_value, 500);
    assert_eq!(second.buffers[0].values[499], last);
}
