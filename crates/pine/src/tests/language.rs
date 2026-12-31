//! End-to-end checks of language features that real scripts lean on: each test compiles a small
//! original script, runs it over a few bars and reads the variables the last bar left behind.

use std::collections::HashMap;

use crate::compiler::program::SymbolInfo;
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;
use degenview_market_core::Kline;

pub(crate) fn bars(count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let price = 100.0 + index as f64;
            Kline {
                open_time: index as i64 * 60_000,
                close_time: (index as i64 + 1) * 60_000,
                open: price,
                high: price + 2.0,
                low: price - 2.0,
                close: price + 1.0,
                volume: 10.0,
            }
        })
        .collect()
}

/// Compiles and runs `body` (after the version and declaration lines) over `count` bars.
fn run(body: &str, count: usize) -> Session {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    if let Err(error) = session.evaluate(&bars(count)) {
        panic!("{error:?}");
    }
    session
}

fn value(session: &Session, name: &str) -> RuntimeValue {
    session
        .working
        .variables
        .get(name)
        .cloned()
        .unwrap_or_else(|| panic!("no variable {name}"))
}

#[test]
fn a_bool_field_drives_a_condition() {
    let session = run(
        "type Zone\n    float top\n    bool active\n\
         z = Zone.new(5.0, true)\n\
         a = z.active ? 1 : 0\n\
         b = 0\n\
         if z.active\n    b := 2\n\
         c = z.top",
        2,
    );
    assert_eq!(value(&session, "a"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "b"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "c"), RuntimeValue::Float(5.0));
}

#[test]
fn a_dotted_field_can_be_assigned_and_updated() {
    let session = run(
        "type Counter\n    int hits\n    bool on\n\
         var c = Counter.new(0, true)\n\
         c.hits += 1\n\
         c.on := c.hits < 3\n\
         total = c.hits\n\
         still = c.on",
        5,
    );
    assert_eq!(value(&session, "total"), RuntimeValue::Int(5));
    assert_eq!(value(&session, "still"), RuntimeValue::Bool(false));
}

#[test]
fn fields_of_nested_objects_read_and_write_through_the_chain() {
    let session = run(
        "type Inner\n    float level\n\
         type Outer\n    Inner inner\n\
         var o = Outer.new(Inner.new(1.0))\n\
         o.inner.level := o.inner.level + 2.0\n\
         seen = o.inner.level",
        1,
    );
    assert_eq!(value(&session, "seen"), RuntimeValue::Float(3.0));
}

#[test]
fn a_method_runs_on_its_object_in_both_call_styles() {
    let session = run(
        "type Box2\n    float w\n    float h\n\
         method area(Box2 this) =>\n    this.w * this.h\n\
         method grow(Box2 this, float by) =>\n    this.w += by\n    this\n\
         b = Box2.new(2.0, 3.0)\n\
         first = b.area()\n\
         grown = b.grow(1.0)\n\
         again = area(b)\n\
         width = b.w",
        1,
    );
    assert_eq!(value(&session, "first"), RuntimeValue::Float(6.0));
    assert_eq!(value(&session, "again"), RuntimeValue::Float(9.0));
    assert_eq!(value(&session, "width"), RuntimeValue::Float(3.0));
}

#[test]
fn method_overloads_are_chosen_by_the_receiver_type() {
    let session = run(
        "type Dog\n    int legs\n\
         type Bird\n    int legs\n\
         method describe(Dog this) =>\n    \"dog\"\n\
         method describe(Bird this) =>\n    \"bird\"\n\
         method describe(int this) =>\n    \"int\"\n\
         method describe(string this) =>\n    \"string\"\n\
         d = Dog.new(4).describe()\n\
         b = describe(Bird.new(2))\n\
         i = (3).describe()\n\
         s = \"x\".describe()",
        1,
    );
    assert_eq!(value(&session, "d"), RuntimeValue::String("dog".into()));
    assert_eq!(value(&session, "b"), RuntimeValue::String("bird".into()));
    assert_eq!(value(&session, "i"), RuntimeValue::String("int".into()));
    assert_eq!(value(&session, "s"), RuntimeValue::String("string".into()));
}

#[test]
fn a_method_on_a_variable_of_a_builtin_type() {
    let session = run(
        "method twice(float this) =>\n    this * 2.0\n\
         x = close\n\
         y = x.twice()",
        3,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Float(2.0 * 103.0));
}

fn close_to(session: &Session, name: &str, expected: f64) {
    let RuntimeValue::Float(actual) = value(session, name) else {
        panic!("{name} is {:?}", value(session, name));
    };
    assert!(
        (actual - expected).abs() < 1e-9,
        "{name}: {actual} != {expected}"
    );
}

#[test]
fn windowed_statistics_follow_the_reference_formulas() {
    // Five bars: close 101…105, high close+1, low close-3, volume 10.
    let session = run(
        "alma = ta.alma(close, 3, 0.85, 6)\n\
         nearest = ta.percentile_nearest_rank(close, 5, 90)\n\
         linear = ta.percentile_linear_interpolation(close, 5, 90)\n\
         median = ta.percentile_linear_interpolation(close, 5, 50)\n\
         common = ta.mode(close % 2 == 0 ? 1.0 : 2.0, 5)\n\
         gravity = ta.cog(close, 2)\n\
         weighted = ta.vwma(close, 3)\n\
         every = ta.valuewhen(bar_index % 2 == 0, close, 0)\n\
         before = ta.valuewhen(bar_index % 2 == 0, close, 1)",
        5,
    );
    close_to(&session, "alma", 104.685_673_600_238_26);
    close_to(&session, "nearest", 105.0);
    close_to(&session, "linear", 105.0);
    close_to(&session, "median", 103.0);
    // close 101…105: odd values 101, 103, 105 map to 2.0 (three of them), even ones to 1.0.
    close_to(&session, "common", 2.0);
    // -(105 * 1 + 104 * 2) / (105 + 104)
    close_to(&session, "gravity", -(105.0 + 208.0) / 209.0);
    close_to(&session, "weighted", 104.0);
    close_to(&session, "every", 105.0);
    close_to(&session, "before", 103.0);
}

#[test]
fn range_indicators_read_the_bar_range() {
    let session = run(
        "stoch = ta.stoch(close, high, low, 3)\n\
         wpr = ta.wpr(3)\n\
         [basis, upper, lower] = ta.kc(close, 3, 2)\n\
         width = ta.kcw(close, 3, 2)\n\
         strength = ta.tsi(close, 2, 3)\n\
         flow = ta.mfi(close, 3)",
        5,
    );
    // Highs 104…106 → highest 106; lows 98+2…: lowest 100; close 105.
    close_to(&session, "stoch", 100.0 * 5.0 / 6.0);
    close_to(&session, "wpr", -100.0 / 6.0);
    // EMA(3) of close 101…105 seeds at 102 and ends at 104; the true range is 4 on every bar.
    close_to(&session, "basis", 104.0);
    close_to(&session, "upper", 112.0);
    close_to(&session, "lower", 96.0);
    close_to(&session, "width", 16.0 / 104.0);
    // Every change is +1, so the doubly smoothed momentum equals the smoothed magnitude.
    close_to(&session, "strength", 1.0);
    // Only rising closes: no money flows out.
    close_to(&session, "flow", 100.0);
}

#[test]
fn cumulative_volume_variables_catch_up_on_skipped_bars() {
    // Read only on the last bar: the state must still fold in the bars before it.
    let session = run(
        "var float seen_obv = na\n\
         var float seen_acc = na\n\
         var float seen_wvad = na\n\
         if barstate.islast\n    seen_obv := ta.obv\n    seen_acc := ta.accdist\n    seen_wvad := ta.wvad",
        5,
    );
    close_to(&session, "seen_obv", 40.0);
    // (2 * close - low - high) / (high - low) * volume is 2 / 4 * 10 = 5 on every bar, five bars.
    close_to(&session, "seen_acc", 25.0);
    // (close - open) / (high - low) * volume = 1 / 4 * 10 on the last bar.
    close_to(&session, "seen_wvad", 2.5);
}

/// The codes of every diagnostic the compiler reports for `body`, errors and warnings alike.
fn diagnostic_codes(body: &str) -> Vec<String> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    compiler::compile(&source, Limits::default(), &NoLibraries)
        .diagnostics
        .into_iter()
        .map(|d| d.code)
        .collect()
}

#[test]
fn stateless_builtins_return_what_the_app_can_know() {
    let session = run(
        "max_bars_back(close, 500)\n\
         pair = ticker.new(\"BINANCE\", \"BTCUSDT\")\n\
         plain = ticker.standard(\"BINANCE:ETHUSDT\")\n\
         kept = ticker.inherit(\"A:B\", \"C:D\")\n\
         var box slot = box(na)\n\
         empty = na(slot)\n\
         same = request.currency_rate(\"USD\", \"USD\")\n\
         other = request.currency_rate(\"USD\", \"EUR\")\n\
         seed = request.seed(\"repo\", \"SYM\", close)\n\
         log.info(\"hello {0}\", close)",
        2,
    );
    assert_eq!(
        value(&session, "pair"),
        RuntimeValue::String("BINANCE:BTCUSDT".into())
    );
    assert_eq!(
        value(&session, "plain"),
        RuntimeValue::String("BINANCE:ETHUSDT".into())
    );
    assert_eq!(value(&session, "kept"), RuntimeValue::String("C:D".into()));
    assert_eq!(value(&session, "empty"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "same"), RuntimeValue::Float(1.0));
    assert_eq!(value(&session, "other"), RuntimeValue::Na);
    assert_eq!(value(&session, "seed"), RuntimeValue::Na);
}

#[test]
fn what_cannot_be_honoured_is_warned_about() {
    let codes = diagnostic_codes(
        "a = request.seed(\"repo\", \"SYM\", close)\n\
         b = request.economic(\"US\", \"GDP\")\n\
         log.error(\"x\")\n\
         plot(close)",
    );
    assert_eq!(
        codes.iter().filter(|c| *c == "PINE7005").count(),
        2,
        "{codes:?}"
    );
    // `log.*()` writes messages the Pine logs pane shows, so nothing about it is ignored.
    assert!(!codes.contains(&"PINE7002".to_owned()), "{codes:?}");
    assert!(!codes.contains(&"PINE9003".to_owned()), "{codes:?}");
    // A request the app has no feed for and no stand-in stays a compile error.
    let unknown = diagnostic_codes("f = request.volume_flow(1)\nplot(close)");
    assert!(unknown.contains(&"PINE9003".to_owned()), "{unknown:?}");
}

#[test]
fn strategy_settings_the_broker_ignores_are_warned_about() {
    let diagnostics = |arguments: &str| {
        let source = format!("//@version=6\nstrategy(\"S\"{arguments})\nplot(close)");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        program.diagnostics
    };
    let found = diagnostics(", calc_on_order_fills = true");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "PINE7001");
    assert!(
        found[0].message.contains("calc_on_order_fills"),
        "{}",
        found[0].message
    );
    // The default, written out, changes nothing and is not warned about.
    assert!(diagnostics(", calc_on_order_fills = false, close_entries_rule = \"ANY\"").is_empty());
    // Standard-OHLC fills are a documented no-op on a standard chart (docs/chart-types.md), and the
    // report says so on a price-based chart, so the argument stays quiet.
    assert!(diagnostics(", fill_orders_on_standard_ohlc = true").is_empty());
    // A buffer size cannot be too small here (the whole history is kept), so it stays quiet.
    assert!(diagnostics(", max_bars_back = 500").is_empty());
}

#[test]
fn fillgaps_is_honoured_so_it_is_never_warned_about() {
    let diagnostics = |argument: &str| {
        let source = format!(
            "//@version=6\nindicator(\"F\", overlay = true)\n\
             a = plot(close)\nb = plot(open)\nfill(a, b, color.new(color.green, 90){argument})"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        program.diagnostics
    };
    for argument in ["", ", fillgaps = false", ", fillgaps = true"] {
        assert!(diagnostics(argument).is_empty(), "{argument}");
    }
}

#[test]
fn positional_fill_arguments_are_named_by_the_overload_they_belong_to() {
    // The warnings name an argument by its parameter, which depends on the form of the call.
    let ignored = |call: &str| {
        let source = format!(
            "//@version=6\nindicator(\"F\", overlay = false)\n\
             a = plot(close)\nb = plot(open)\nh1 = hline(10)\nh2 = hline(20)\n{call}"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{call}: {:?}", program.diagnostics);
        program
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.clone())
            .collect::<Vec<_>>()
    };
    // The gradient between plots: its fifth and sixth arguments are colours, not `editable` and
    // `display`, and its ninth is `fillgaps`.
    assert!(
        ignored("fill(a, b, 20.0, 10.0, color.green, color.red, \"g\", display.all, true)")
            .is_empty()
    );
    // The same between hlines.
    assert!(ignored("fill(h1, h2, 20.0, 10.0, color.green, color.red)").is_empty());
    // A flat fill between plots: `editable` fifth, `show_last` sixth, `fillgaps` seventh. Between
    // hlines the sixth is `fillgaps`. All are honoured.
    assert!(ignored("fill(a, b, color.red, \"t\", false, 100, true)").is_empty());
    assert!(ignored("fill(h1, h2, color.red, \"t\", false, true)").is_empty());
}

#[test]
fn a_history_of_a_builtin_variable_reads_the_value_it_had_inside_a_request() {
    // The request asks for the chart's own series, so each history read there is the chart's.
    let session = run(
        "prev_tr = ta.tr[1]\n\
         prev_hlcc4 = hlcc4[1]\n\
         prev_day = dayofweek[1]\n\
         request_tr = request.security(syminfo.tickerid, \"1\", ta.tr[1])\n\
         request_hlcc4 = request.security(syminfo.tickerid, \"1\", hlcc4[1])\n\
         request_day = request.security(syminfo.tickerid, \"1\", dayofweek[1])",
        6,
    );
    for name in ["tr", "hlcc4", "day"] {
        let chart = value(&session, &format!("prev_{name}"));
        assert_ne!(chart, RuntimeValue::Na, "{name} on the chart");
        assert_eq!(value(&session, &format!("request_{name}")), chart, "{name}");
    }
}

#[test]
fn a_history_of_a_builtin_variable_reads_the_value_it_had() {
    // `bars()` rises by one a bar. Each of these is a builtin the engine computes rather than stores.
    let session = run(
        "prev_hlcc4 = hlcc4[1]\n\
         now_hlcc4 = hlcc4\n\
         first_before = barstate.isfirst[1]\n\
         first_now = barstate.isfirst\n\
         prev_tr = ta.tr[1]\n\
         now_tr = ta.tr\n\
         prev_day = dayofweek[1]\n\
         two_back = hlcc4[2]\n\
         period = timeframe.period[3]\n\
         early = timeframe.period[10]",
        6,
    );
    // The last bar is index 5; bar 4 left these values behind.
    let source = bars(6);
    let hlcc4 = |bar: &Kline| (bar.high + bar.low + 2.0 * bar.close) / 4.0;
    assert_eq!(
        value(&session, "prev_hlcc4"),
        RuntimeValue::Float(hlcc4(&source[4]))
    );
    assert_eq!(
        value(&session, "two_back"),
        RuntimeValue::Float(hlcc4(&source[3]))
    );
    assert_eq!(
        value(&session, "now_hlcc4"),
        RuntimeValue::Float(hlcc4(&source[5]))
    );
    assert_eq!(value(&session, "first_before"), RuntimeValue::Bool(false));
    assert_eq!(value(&session, "first_now"), RuntimeValue::Bool(false));
    assert_eq!(
        value(&session, "prev_tr"),
        RuntimeValue::Float(crate::builtins::ta::true_range(
            &source[4],
            Some(source[3].close)
        ))
    );
    assert_eq!(
        value(&session, "now_tr"),
        RuntimeValue::Float(crate::builtins::ta::true_range(
            &source[5],
            Some(source[4].close)
        ))
    );
    assert!(matches!(
        value(&session, "prev_day"),
        RuntimeValue::Int(_) | RuntimeValue::Float(_)
    ));
    // A string series: the current value from the fourth bar on, `na` before it.
    assert!(matches!(value(&session, "period"), RuntimeValue::String(_)));
    assert_eq!(value(&session, "early"), RuntimeValue::Na);
}

#[test]
fn a_library_function_reads_the_history_of_a_builtin_variable() {
    struct Library;
    impl compiler::LibraryResolver for Library {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Mine/1").then(|| {
                "//@version=6\nlibrary(\"Mine\")\n\
                 export before() =>\n    hlcc4[1]\n"
                    .to_owned()
            })
        }
    }
    let source = "//@version=6\nindicator(\"T\")\nimport user/Mine/1 as mine\n\
                  prev = mine.before()\n";
    let program = compiler::compile(source, Limits::default(), &Library);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let candles = bars(4);
    session.evaluate(&candles).unwrap();
    // The script never indexes `hlcc4` itself; the library does, and gets the previous bar's value.
    assert_eq!(
        value(&session, "prev"),
        RuntimeValue::Float((candles[2].high + candles[2].low + 2.0 * candles[2].close) / 4.0)
    );
}

#[test]
fn the_first_bar_flag_has_a_history_too() {
    let session = run(
        "was_first = barstate.isfirst[1]\nplot(was_first ? 1 : 0)",
        2,
    );
    // Bar 1 looks back at bar 0, which was the first bar.
    assert_eq!(value(&session, "was_first"), RuntimeValue::Bool(true));
}

#[test]
fn strategy_counters_have_a_history() {
    let session = run_strategy(
        "was_closed = strategy.closedtrades[1]\nclosed_now = strategy.closedtrades\n\
         was_capital = strategy.initial_capital[1]",
        &STRATEGY_PRICES,
    );
    // The last run closes a trade on bar 12; bar 14 is flat again, so the count is the same there
    // and the day before. A trade closed on the last bar would separate them.
    assert_eq!(value(&session, "was_closed"), value(&session, "closed_now"));
    assert_eq!(value(&session, "was_capital"), RuntimeValue::Float(1000.0));
}

#[test]
fn a_builtin_functions_name_is_free_for_a_declaration() {
    // TradingView compiles each of these without a warning (measured 2026-12-02).
    for body in [
        "plot = 1.0\nindicator_value = plot",
        "indicator = 1\nx = indicator",
        "int = 1\nx = int",
        "float = 1.0\nx = float",
        "color = 1\nx = color",
        "input = 1\nx = input",
        "timestamp = 1\nx = timestamp",
        "s = 0\nfor fill = 0 to 2\n    s += fill",
        "s = 0\nfor nz in array.from(1, 2)\n    s += nz",
        "f() => [1, 2]\n[fill, nz] = f()\nx = fill + nz",
        // TradingView compiles each of these too (2026-12-04): a type's keyword names a counter,
        // an element and a tuple element like any other word.
        "s = 0\nfor int = 0 to 2\n    s += int",
        "s = 0.0\nfor float in array.from(1, 2)\n    s += float",
        "f() => [1, 2]\n[int, b] = f()\nx = int + b",
        "f() => [1, 2]\n[a, string] = f()\nx = a + string",
        "s = 0\nfor int int = 0 to 2\n    s += int",
        "s = 0\nfor [int, color] in array.from(1, 2)\n    s += int + color",
        "int = 1\nfor int i = 0 to 2\n    int += i",
        "type T\n    float int = 1.0\nx = T.new().int",
        "type T\n    int color = 1\nx = T.new(5).color",
        "type T\n    float int\n    int float\nt = T.new(1.0, 2)\nx = t.int + t.float",
        "type T\n    array<int> int\nx = T.new(array.from(1)).int.size()",
        "type T\n    float int = 1.0\nt = T.new()\nt.int := 3.0\nx = t.int",
        "type T\n    float int\nmethod m(T t) => t.int\nx = m(T.new(2.0))",
        "enum E\n    int\n    float\nx = E.int == E.float ? 1 : 0",
        "enum E\n    int = \"I\"\n    a\nx = E.int == E.a ? 1 : 0",
        "int int = 3\nx = int",
        "float int = 3.0\nx = int",
        "var int int = 3\nx = int",
        "int int = 3\nint := int + 1\nx = int",
        "s = 0\nfor int = 0 to 6 by 2\n    s += int",
        "s = 0\nfor label = 0 to 2\n    s += label",
        "s = 0\nfor array = 0 to 2\n    s += array",
        "s = 0\nfor bool in array.from(true, false)\n    s += bool ? 1 : 0",
        "f() => [1, 2]\n[label, line] = f()\nx = label + line",
        "f() => [1, 2]\n[map, matrix] = f()\nx = map + matrix",
        "s = 0\nfor int = 0 to 2\n    s += int(1.5) + int",
        "f(int) => int\nx = f(1)",
        "f(int int) => int\nx = f(1)",
        "f(int = 3) => int\nx = f()",
        "f(float x, int) => x + int\nx = f(1.0, 2)",
        "f(series int int) => int\nx = f(1)",
        "f(array<int> int) => int.size()\nx = f(array.from(1))",
        "method m(float float) => float\nx = close.m()",
        "f() =>\n    int = 2\n    int + 1\nx = f()",
        "f(fill) => fill\nx = f(1)",
        "f(float plot) => plot\nx = f(1.0)",
        "type fill\n    float x\na = fill.new(1.0)\nx = a.x",
        "enum nz\n    a\n    b\nx = nz.a == nz.a ? 1 : 0",
        "type T\n    float plot\nx = T.new(1).plot",
        "f() =>\n    plot = 2\n    plot\nx = f()",
        "fill(x) => x + 1\ny = fill(2)",
        "method fill(float x) => x\ny = close.fill()",
        "na(x) => false\ny = na(close)",
        "method na(float x) => x\ny = close.na()",
        "method int(float x) => x\ny = close.int()",
        "year(x) => x\ny = year(1) + year",
    ] {
        let source = format!("{body}\nplot(close)");
        // A variable named `plot` hides nothing: the call below is still the builtin.
        let codes = diagnostic_codes(&source);
        assert!(codes.is_empty(), "{body:?}: {codes:?}");
    }
    let variable = diagnostic_codes("f(float close) =>\n    close\nplot(f(1.0))");
    assert_eq!(variable, ["PINE7006"]);
}

#[test]
fn a_type_keyword_names_a_loop_counter_and_a_tuple_element() {
    let session = run(
        "f() => [10, 20]\n\
         int total = 0\n\
         for int = 0 to 2\n    total += int\n\
         float sum = 0.0\n\
         for float in array.from(1.5, 2.5)\n    sum += float\n\
         [int, string] = f()\n\
         pair = int * 100 + string\n\
         int typed = 0\n\
         for int k = 1 to 3\n    typed += k\n\
         g(int, float = 2.0) => int * float\n\
         h(int int = 3) => int + 1\n\
         viaparam = g(4) + h()\n\
         stepped = 0\n\
         for int = 0 to 6 by 2\n    stepped += int",
        3,
    );
    assert_eq!(value(&session, "viaparam").number(), Some(12.0));
    assert_eq!(value(&session, "stepped").number(), Some(12.0));
    assert_eq!(value(&session, "total").number(), Some(3.0));
    assert_eq!(value(&session, "sum").number(), Some(4.0));
    assert_eq!(value(&session, "pair").number(), Some(1020.0));
    assert_eq!(value(&session, "typed").number(), Some(6.0));
}

#[test]
fn a_variable_named_like_a_builtin_function_leaves_the_calls_to_the_builtin() {
    let session = run(
        "nz = 5.0\nfloat gap = na\nx = nz(gap, 7) + nz\n\
         fill = 1\np1 = plot(high)\np2 = plot(low)\nfill(p1, p2)\ny = fill",
        3,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Float(12.0));
    assert_eq!(value(&session, "y"), RuntimeValue::Int(1));
}

#[test]
fn a_function_named_like_a_builtin_is_one_more_overload_of_it() {
    // Every value is what TradingView showed for the same lines (2026-12-02).
    let session = run(
        "float gap = na\n\
         before = nz(1)\n\
         nz(x) => 100\n\
         fixnan(string s) => \"user\"\n\
         int(x) => 77\n\
         timestamp(x) => 55\n\
         inner() => nz(2)\n\
         a = nz(1)\n\
         b = nz(gap, 7)\n\
         c = nz(gap)\n\
         d = fixnan(2.0)\n\
         e = fixnan(\"a\")\n\
         f = int(2.9)\n\
         g = inner()\n\
         h = timestamp(1)\n\
         i = timestamp(2020, 1, 1)",
        3,
    );
    for (name, expected) in [
        ("before", 1),
        ("a", 100),
        ("b", 7),
        ("c", 100),
        ("f", 77),
        ("g", 100),
        ("h", 55),
    ] {
        assert_eq!(
            value(&session, name).number(),
            Some(f64::from(expected)),
            "{name}"
        );
    }
    assert_eq!(value(&session, "d").number(), Some(2.0));
    assert_eq!(
        value(&session, "e"),
        RuntimeValue::String("user".to_owned())
    );
    assert_eq!(value(&session, "i").number(), Some(1_577_836_800_000.0));
}

#[test]
fn a_call_inside_a_function_of_its_own_builtin_name_is_the_builtin() {
    let session = run(
        "nz(float x) => nz(x) + 1000\n\
         method abs(float x) => x + 1\n\
         a = nz(2.0)\n\
         b = abs(2.0)\n\
         c = nz(3.0, 4.0)",
        3,
    );
    assert_eq!(value(&session, "a").number(), Some(1002.0));
    assert_eq!(value(&session, "b").number(), Some(3.0));
    assert_eq!(value(&session, "c").number(), Some(3.0));
}

#[test]
fn a_builtins_parameter_names_reach_a_function_of_its_name_by_their_place() {
    // Every value but the last two is what TradingView showed for the same call (2026-12-25).
    let one = run(
        "nz(x) => na(x) ? -1 : x * 10\n\
         a = nz(source = 3)\n\
         b = nz(source = 3, replacement = 4)\n\
         c = nz(x = 3)",
        3,
    );
    let two = run(
        "nz(a, b) => na(b) ? -a : na(a) ? -b * 100 : a * 10 + b\n\
         d = nz(source = 1, replacement = 2)\n\
         e = nz(replacement = 2, source = 1)\n\
         f = nz(1, replacement = 2)\n\
         g = nz(b = 2, a = 1)\n\
         h = nz(source = 1)",
        3,
    );
    // The function takes no number, so the builtin has the call and reads its own names.
    let other = run(
        "nz(string s) => 100\nk = nz(replacement = 2, source = 1)",
        3,
    );
    for (session, name, expected) in [
        (&one, "a", 30.0),
        (&one, "b", 3.0),
        (&one, "c", 30.0),
        (&two, "d", 12.0),
        (&two, "e", 12.0),
        (&two, "f", 12.0),
        (&two, "g", 12.0),
        (&two, "h", 1.0),
        (&other, "k", 1.0),
    ] {
        assert_eq!(value(session, name).number(), Some(expected), "{name}");
    }
}

/// A call that names the parameters of a builtin that draws, alerts or makes an input is that
/// builtin's (TradingView, measured 2026-12-27), though the script declares the name.
#[test]
fn a_drawing_or_input_builtin_keeps_a_call_with_its_parameter_names() {
    let session = run(
        "plot(q) => -1\n\
         hline(q) => -1\n\
         input(q) => -1\n\
         alert(q) => -1\n\
         fill(a, b) => -1\n\
         timestamp(a, b, c) => -1\n\
         p = plot(series = close)\n\
         h = hline(price = 3)\n\
         i = input(defval = 3)\n\
         alert(message = \"x\")\n\
         fill(plot1 = p, plot2 = plot(series = open))\n\
         own = input(3)\n\
         t = timestamp(year = 2020, month = 1, day = 2)",
        3,
    );
    assert_eq!(value(&session, "i").number(), Some(3.0));
    assert_eq!(value(&session, "own").number(), Some(-1.0));
    assert_eq!(value(&session, "t").number(), Some(1_577_923_200_000.0));
    assert!(matches!(value(&session, "p"), RuntimeValue::Ref(..)));
    assert!(matches!(value(&session, "h"), RuntimeValue::Ref(..)));
}

#[test]
fn nz_is_a_float_when_either_argument_is() {
    for call in [
        "nz(replacement = 0, source = 7.5)",
        "nz(replacement = 0.5, source = 3)",
        "nz(3, 0.5)",
        "nz(source = 3, replacement = 0.5)",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\nint v = {call}");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(!program.is_valid(), "{call}");
    }
    let session = run(
        "f(int a) => 1\n\
         f(float a) => 2\n\
         a = f(nz(replacement = 0, source = 7.5))\n\
         int b = nz(replacement = 0, source = 3)",
        3,
    );
    assert_eq!(value(&session, "a").number(), Some(2.0));
    assert_eq!(value(&session, "b").number(), Some(3.0));
}

/// Where only the value tells whose the call is, both of them get the arguments by place.
#[test]
fn a_builtins_parameter_names_work_where_the_run_chooses() {
    let session = run(
        "nz(string a, float b) => 100\n\
         pick(v) => nz(replacement = 2.0, source = v)\n\
         a = pick(\"text\")\n\
         b = pick(5.0)",
        3,
    );
    assert_eq!(value(&session, "a").number(), Some(100.0));
    assert_eq!(value(&session, "b").number(), Some(5.0));
}

#[test]
fn a_function_named_like_a_drawing_builtin_leaves_other_calls_to_it() {
    let session = run(
        "fill(x) => x\np1 = plot(high)\np2 = plot(low)\nfill(p1, p2)\ny = 0.0\n\
         if bar_index > 0\n    y := fill(3.0)",
        3,
    );
    assert_eq!(value(&session, "y").number(), Some(3.0));
    assert_eq!(session.output().fills.len(), 1);
}

#[test]
fn fillgaps_reaches_the_output_with_the_gap_and_the_colours_it_bridges() {
    let session = run(
        "k = bar_index % 4\n\
         p1 = plot(k == 2 ? na : 10.0)\n\
         p2 = plot(0.0)\n\
         fill(p1, p2, k < 2 ? color.green : color.red, fillgaps = true)\n\
         fill(p1, p2, color.blue)",
        6,
    );
    let output = session.output();
    assert_eq!(
        output
            .fills
            .iter()
            .map(|fill| fill.fill_gaps)
            .collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(
        output.plots[0].values[2], None,
        "the gap is kept for the renderer to bridge"
    );
    assert_eq!(output.plots[0].values[3], Some(10.0));
    let colours = &output.fills[0].colors;
    assert_eq!(colours.len(), 6);
    assert_ne!(colours[1], colours[2], "the colour changes after bar 1");
}

#[test]
fn an_argument_of_unknown_type_picks_the_overload_by_its_value() {
    // `same` has an untyped parameter, so nothing tells what it returns before it runs.
    let session = run(
        "same(x) => x\n\
         fixnan(string s) => 123.0\n\
         a = fixnan(same(close))\n\
         b = fixnan(same(\"text\"))\n\
         var calls = array.new_int()\n\
         counted(x) =>\n    array.push(calls, 1)\n    x\n\
         c = fixnan(counted(close))\n\
         d = array.size(calls)",
        3,
    );
    assert_eq!(value(&session, "a"), value(&session, "c"));
    assert_eq!(value(&session, "a").number(), Some(103.0));
    assert_eq!(value(&session, "b").number(), Some(123.0));
    // Whichever takes the call, its argument is read once on each bar.
    assert_eq!(value(&session, "d").number(), Some(3.0));
}

#[test]
fn a_function_of_an_input_or_alert_name_is_not_held_to_the_builtins_rules() {
    let session = run(
        "input() => 5\n\
         alert(a, b, c) => a + b + c\n\
         plotshape(x) => x\n\
         x = input()\n\
         y = alert(1, 2, 3)\n\
         z = 0\n\
         if bar_index > 0\n    z := plotshape(4)",
        3,
    );
    assert_eq!(value(&session, "x").number(), Some(5.0));
    assert_eq!(value(&session, "y").number(), Some(6.0));
    assert_eq!(value(&session, "z").number(), Some(4.0));
    assert!(session.program.input_schema.inputs.is_empty());
}

#[test]
fn a_library_function_of_a_builtins_name_calls_the_builtin_inside() {
    struct One;
    impl compiler::LibraryResolver for One {
        fn source_for_library(&self, _: &str) -> Option<String> {
            Some(
                "//@version=6\nlibrary(\"L\")\n\
                 nz(float x) => nz(x) + 10\n\
                 export wrap(float x) => nz(x)\n"
                    .to_owned(),
            )
        }
    }
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nimport u/L/1 as l\nfloat gap = na\n\
         a = l.wrap(2.0)\nb = nz(gap, 7)",
        Limits::default(),
        &One,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(2)).expect("runs");
    assert_eq!(value(&session, "a").number(), Some(12.0));
    assert_eq!(value(&session, "b").number(), Some(7.0));
}

#[test]
fn an_earlier_call_never_reaches_an_overload_declared_below_it() {
    let session = run(
        "same(x) => x\n\
         nz(string s) => 1.0\n\
         early = nz(same(close))\n\
         nz(float x) => 999.0\n\
         late = nz(same(close))",
        3,
    );
    assert_eq!(value(&session, "early").number(), Some(103.0));
    assert_eq!(value(&session, "late").number(), Some(999.0));
}

#[test]
fn a_librarys_earlier_call_stays_with_the_overloads_above_it_too() {
    struct One;
    impl compiler::LibraryResolver for One {
        fn source_for_library(&self, _: &str) -> Option<String> {
            Some(
                "//@version=6\nlibrary(\"L\")\n\
                 same(x) => x\n\
                 nz(string s) => 1.0\n\
                 export early(float x) => nz(same(x))\n\
                 nz(float x) => 999.0\n"
                    .to_owned(),
            )
        }
    }
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nimport u/L/1 as l\na = l.early(2.0)",
        Limits::default(),
        &One,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(2)).expect("runs");
    assert_eq!(value(&session, "a").number(), Some(2.0));
}

#[test]
fn a_constructor_is_not_a_method_however_the_value_is_reached() {
    for body in [
        "x = line.all.from()",
        "array<line> drawings = line.all\nx = drawings.from()",
        "x = line.all.copy().from()",
        "a = array.from(1)\nx = a.new_float()",
        "m = map.new<string, int>()\nx = m.new()",
        "var l = line.new(0, 1.0, 1, 2.0)\nx = l.new(0, 1.0, 1, 2.0)",
    ] {
        let codes = diagnostic_codes(&format!("{body}\nplot(close)"));
        assert!(
            codes.contains(&"PINE3064".to_owned()),
            "{body:?}: {codes:?}"
        );
    }
}

#[test]
fn ta_supertrend_must_be_declared_as_a_tuple() {
    let scalar = diagnostic_codes("st = ta.supertrend(3, 10)\nplot(st)");
    assert!(scalar.contains(&"PINE3069".to_owned()), "{scalar:?}");
    let tuple = diagnostic_codes("[line, direction] = ta.supertrend(3, 10)\nplot(line)");
    assert!(tuple.is_empty(), "{tuple:?}");
    // A script's own method of that name, called on an object called `ta`, is not the builtin.
    let method = diagnostic_codes(
        "type Probe\n    float value = 1.0\n\
         method supertrend(Probe this, float factor, int length) => this.value * factor + length\n\
         ta = Probe.new()\n\
         st = ta.supertrend(3.0, 10)\n\
         plot(st)",
    );
    assert!(!method.contains(&"PINE3069".to_owned()), "{method:?}");
}

/// Every form below is a compile error on TradingView (CE10123, CE10092, CE10163, CE10066 or
/// CE10038, probed on a 5-minute BTCUSDT chart): a builtin that returns a tuple has no value of its
/// own.
#[test]
fn a_tuple_builtin_cannot_stand_for_one_value() {
    let one_value = [
        "plot(ta.supertrend(3, 10))",
        "x = ta.supertrend(3, 10)[0]\nplot(x)",
        "float st = 0.0\nst := ta.supertrend(3, 10)\nplot(st)",
        "x = ta.supertrend(3, 10) + 1\nplot(x)",
        "plot(math.abs(ta.supertrend(3, 10)))",
        "x = close > open ? ta.supertrend(3, 10) : 0.0\nplot(x)",
        "var st = ta.supertrend(3, 10)\nplot(1)",
        "float st = ta.supertrend(3, 10)\nplot(st)",
        "m = ta.macd(close, 12, 26, 9)\nplot(close)",
        "plot(ta.bb(close, 20, 2))",
        "plot(ta.dmi(14, 14))",
        "plot(ta.kc(close, 20, 1.5))",
        // A function that returns the tuple is no different from the builtin.
        "f() =>\n    ta.supertrend(3, 10)\nx = f()\nplot(1)",
        "f() =>\n    ta.supertrend(3, 10)\nplot(f())",
        // A user function's parameter and `array.from` take one value each.
        "g(x) => x\nplot(g(ta.supertrend(3, 10)))",
        "a = array.from(ta.supertrend(3, 10))\nplot(close)",
        "t = [ta.supertrend(3, 10), 1]\nplot(close)",
    ];
    for body in one_value {
        let codes = diagnostic_codes(body);
        assert!(codes.contains(&"PINE3069".to_owned()), "{body}: {codes:?}");
    }
}

#[test]
fn a_tuple_declaration_names_every_value_of_a_tuple_builtin() {
    let wrong = [
        "[a, b, c] = ta.supertrend(3, 10)\nplot(a)",
        "[a] = ta.supertrend(3, 10)\nplot(a)",
        "[a, b] = ta.macd(close, 12, 26, 9)\nplot(a)",
        "[a, b, c, d] = ta.bb(close, 20, 2)\nplot(a)",
    ];
    for body in wrong {
        let codes = diagnostic_codes(body);
        assert!(codes.contains(&"PINE3070".to_owned()), "{body}: {codes:?}");
    }
    let right = [
        "[a, b] = ta.supertrend(3, 10)\nplot(a)\nplot(b)",
        "[a, b, c] = ta.macd(close, 12, 26, 9)\nplot(a + b + c)",
        "[_, upper, lower] = ta.bb(close, 20, 2)\nplot(upper - lower)",
        "[a, b, c] = ta.dmi(14, 14)\nplot(a + b + c)",
        "[a, b, c] = ta.kc(close, 20, 1.5)\nplot(a + b + c)",
    ];
    for body in right {
        let codes = diagnostic_codes(body);
        assert!(codes.is_empty(), "{body}: {codes:?}");
    }
}

#[test]
fn a_tuple_builtin_may_be_returned_and_requested() {
    let allowed = [
        // The expression `request.security` evaluates elsewhere, positional or named.
        "[a, b] = request.security(syminfo.tickerid, \"5\", ta.supertrend(3, 10))\nplot(a + b)",
        "[a, b] = request.security(syminfo.tickerid, \"5\", expression = ta.supertrend(3, 10))\nplot(a + b)",
        // A function whose last statement is the tuple returns it.
        "f() =>\n    ta.supertrend(3, 10)\n[a, b] = f()\nplot(a + b)",
        "[a, b] = request.security_lower_tf(syminfo.tickerid, \"1\", ta.supertrend(3, 10))\nplot(close)",
        // A statement on its own discards the tuple.
        "ta.supertrend(3, 10)\nplot(close)",
        "f() =>\n    [a, b] = ta.supertrend(3, 10)\n    [a, b]\n[x, y] = f()\nplot(x)",
    ];
    for body in allowed {
        let codes = diagnostic_codes(body);
        assert!(codes.is_empty(), "{body}: {codes:?}");
    }
    // Allowed as well, with TradingView's warning for the call a bar can skip.
    let in_a_local_block = [
        // A block that ends in the tuple hands it to the declaration.
        "[x, y] = if close > open\n    ta.supertrend(3, 10)\nelse\n    [1.0, 1]\nplot(x)",
        "[x, y] = switch\n    close > open => ta.supertrend(3, 10)\n    => [1.0, 1]\nplot(x)",
        "for i = 0 to 1\n    [a, b] = ta.supertrend(3, 10)\nplot(close)",
    ];
    for body in in_a_local_block {
        assert_eq!(diagnostic_codes(body), ["CW10003"], "{body}");
    }
}

#[test]
fn int_truncates_toward_zero() {
    let session = run(
        "up = int(2.9)\n\
         down = int(-2.9)\n\
         whole = int(7)\n\
         gone = int(na)\n\
         bucket = math.min(5, int((close - 100.0) / 2.0))",
        4,
    );
    assert_eq!(value(&session, "up"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "down"), RuntimeValue::Int(-2));
    assert_eq!(value(&session, "whole"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "gone"), RuntimeValue::Na);
    // close is 104 on the last bar: (104 - 100) / 2 = 2.
    assert_eq!(value(&session, "bucket"), RuntimeValue::Int(2));
}

#[test]
fn a_string_may_run_over_several_lines() {
    let session = run(
        "tip = \"first line\n second line\"\n\
         after = 1 + 2\n\
         plot(close, title = tip)",
        1,
    );
    assert_eq!(
        value(&session, "tip"),
        RuntimeValue::String("first line\n second line".to_owned())
    );
    assert_eq!(value(&session, "after"), RuntimeValue::Int(3));
    // A quote that is never closed still reports where it started.
    let codes = diagnostic_codes("broken = \"never closed\nplot(close)\nx = 1\ny = 2");
    assert!(codes.contains(&"PINE1003".to_owned()), "{codes:?}");
}

#[test]
fn a_function_declared_twice_is_picked_by_its_argument_types() {
    let session = run(
        "label_of(float value) =>\n    \"number\"\n\
         label_of(string words, bool loud = false) =>\n    loud ? \"SHOUT\" : \"text\"\n\
         label_of(float lower, float upper) =>\n    \"range\"\n\
         a = label_of(1.5)\n\
         b = label_of(\"hi\")\n\
         c = label_of(\"hi\", true)\n\
         d = label_of(1.0, 2.0)\n\
         e = label_of(words = \"named\")",
        1,
    );
    let text = |name: &str| value(&session, name);
    assert_eq!(text("a"), RuntimeValue::String("number".into()));
    assert_eq!(text("b"), RuntimeValue::String("text".into()));
    assert_eq!(text("c"), RuntimeValue::String("SHOUT".into()));
    assert_eq!(text("d"), RuntimeValue::String("range".into()));
    assert_eq!(text("e"), RuntimeValue::String("text".into()));
    // The same signature twice is still an error.
    let codes = diagnostic_codes("f(float x) =>\n    1\nf(float y) =>\n    2\nplot(close)");
    assert!(codes.contains(&"PINE3024".to_owned()), "{codes:?}");
}

#[test]
fn var_inside_a_function_initialises_once_per_call_site() {
    let session = run(
        "counter() =>\n    var int n = 10\n    n += 1\n    n\n\
         first = counter()\n\
         again = counter()",
        3,
    );
    // Each call site keeps its own `n`: 10 + one increment per bar.
    assert_eq!(value(&session, "first"), RuntimeValue::Int(13));
    assert_eq!(value(&session, "again"), RuntimeValue::Int(13));
}

#[test]
fn history_offsets_that_reach_no_bar_are_na() {
    let session = run(
        "gone = close[na]\n\
         far = close[100]\n\
         back = close[1]\n\
         offset = bar_index > 1 ? 2 : na\n\
         dynamic = close[offset]",
        4,
    );
    assert_eq!(value(&session, "gone"), RuntimeValue::Na);
    assert_eq!(value(&session, "far"), RuntimeValue::Na);
    assert_eq!(value(&session, "back"), RuntimeValue::Float(103.0));
    assert_eq!(value(&session, "dynamic"), RuntimeValue::Float(102.0));
}

#[test]
fn drawing_collections_list_what_is_alive() {
    let session = run(
        "var box first = box.new(0, 2.0, 1, 1.0)\n\
         if bar_index == 2\n    box.new(2, 3.0, 3, 2.0)\n\
         if bar_index == 3\n    box.delete(first)\n\
         count = array.size(box.all)\n\
         none = array.size(table.all)",
        4,
    );
    assert_eq!(value(&session, "count"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "none"), RuntimeValue::Int(0));
}

/// TradingView, 2026-12-03: `box.all[1]` holds the boxes there were as the last bar ended.
#[test]
fn the_history_of_a_drawing_collection_is_the_list_as_the_bar_left_it() {
    let session = run(
        "var box first = box.new(0, 2.0, 1, 1.0)\n\
         if bar_index == 2\n    box.new(2, 3.0, 3, 2.0)\n\
         if bar_index == 3\n    box.delete(first)\n\
         now = box.all.size()\n\
         prev = box.all[1]\n\
         before = na(prev) ? -1 : prev.size()\n\
         two = bar_index > 1 ? array.size(box.all[2]) : -1\n\
         sizes(int back) => bar_index >= back ? array.size(box.all[back]) : -1\n\
         three = sizes(3)\n\
         var int at_start = na\n\
         if bar_index == 0\n    at_start := na(box.all[1]) ? 1 : 0",
        4,
    );
    // The bars ended with 1, 1, 2 and 1 boxes.
    for (name, expected) in [
        ("now", 1),
        ("before", 2),
        ("two", 1),
        ("three", 1),
        ("at_start", 1),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }

    let session = run(
        "if bar_index == 0\n\
         \x20   a = line.new(0, 1.0, 1, 2.0)\n\
         \x20   b = line.new(0, 2.0, 1, 3.0)\n\
         \x20   linefill.new(a, b)\n\
         \x20   label.new(0, 1.0, \"a\")\n\
         \x20   table.new(position.top_right, 1, 1)\n\
         \x20   polyline.new(array.from(chart.point.from_index(0, 1.0), chart.point.from_index(1, 2.0)))\n\
         lines = bar_index > 0 ? array.size(line.all[1]) : 0\n\
         labels = bar_index > 0 ? array.size(label.all[1]) : 0\n\
         tables = bar_index > 0 ? array.size(table.all[1]) : 0\n\
         fills = bar_index > 0 ? array.size(linefill.all[1]) : 0\n\
         polys = bar_index > 0 ? array.size(polyline.all[1]) : 0",
        2,
    );
    for (name, expected) in [
        ("lines", 2),
        ("labels", 1),
        ("tables", 1),
        ("fills", 1),
        ("polys", 1),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }

    // TradingView, 2026-12-24: `array.clear(line.all[1])` runs and leaves the past list whole.
    let session = run(
        "line.new(bar_index, 1.0, bar_index + 1, 2.0)\n\
         var int direct = na\nvar int kept = na\nvar int later = na\n\
         if bar_index == 2\n\
         \x20   array.clear(line.all[1])\n\
         \x20   direct := array.size(line.all[1])\n\
         \x20   held = line.all[1]\n\
         \x20   array.clear(held)\n\
         \x20   kept := array.size(line.all[1])\n\
         if bar_index == 3\n\
         \x20   later := array.size(line.all[2])",
        4,
    );
    for name in ["direct", "kept", "later"] {
        assert_eq!(value(&session, name), RuntimeValue::Int(2), "{name}");
    }
}

#[test]
fn array_methods_are_called_on_the_drawing_collections() {
    let session = run(
        "var box first = box.new(0, 7.0, 1, 1.0)\n\
         var line l = line.new(0, 1.0, 1, 2.0)\n\
         var label t = label.new(0, 1.0, \"a\")\n\
         boxes = box.all.size()\nlines = line.all.size()\nlabels = label.all.size()\n\
         tables = table.all.size()\nfills = linefill.all.size()\npolys = polyline.all.size()\n\
         top = box.all.first().get_top()\n\
         copied = box.all.copy().size()\n\
         held = box.all\n\
         held_size = held.size()\n\
         method count(array<box> boxes) => boxes.size() * 10\n\
         own = box.all.count()\n\
         said = \"\"\n\
         for each in label.all\n    said := each.get_text()\n\
         label.all.get(0).delete()\n\
         left = label.all.size()",
        1,
    );
    for (name, expected) in [
        ("boxes", 1),
        ("lines", 1),
        ("labels", 1),
        ("tables", 0),
        ("fills", 0),
        ("polys", 0),
        ("copied", 1),
        ("held_size", 1),
        ("own", 10),
        ("left", 0),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }
    assert_eq!(value(&session, "top"), RuntimeValue::Float(7.0));
    assert_eq!(value(&session, "said"), RuntimeValue::String("a".into()));
}

/// The values are what TradingView gave for the same lines (2026-12-03). A collection read is a
/// copy: clearing or pushing to one leaves the drawings as they were.
#[test]
fn drawing_collection_elements_and_writes_match_tradingview() {
    let session = run(
        "a = line.new(0, 1.0, 1, 2.0)\n\
         b = line.new(0, 3.0, 1, 4.0)\n\
         linefill.new(a, b, color.red)\n\
         t = table.new(position.top_right, 1, 1)\n\
         polyline.new(array.from(chart.point.from_index(0, 1.0), chart.point.from_index(1, 2.0)))\n\
         table.all.first().cell(0, 0, \"d\")\n\
         tables = table.all.size()\nfills = linefill.all.size()\npolys = polyline.all.size()\n\
         fill_y = linefill.all.first().get_line2().get_y1()\n\
         line_y = line.all.get(1).get_y2()\n\
         polyline.all.first().delete()\n\
         table.all.first().delete()\n\
         after = polyline.all.size() + table.all.size()\n\
         box.new(0, 7.0, 1, 1.0)\n\
         box.all.clear()\n\
         cleared = box.all.size()\n\
         array.clear(box.all)\n\
         cleared_by_function = array.size(box.all)\n\
         box.all.push(box.new(0, 2.0, 1, 1.0))\n\
         pushed = box.all.size()",
        1,
    );
    for (name, expected) in [
        ("tables", 1),
        ("fills", 1),
        ("polys", 1),
        ("after", 0),
        ("cleared", 1),
        ("cleared_by_function", 1),
        ("pushed", 2),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }
    assert_eq!(value(&session, "fill_y"), RuntimeValue::Float(3.0));
    assert_eq!(value(&session, "line_y"), RuntimeValue::Float(4.0));
}

/// Where an array of boxes is taken, `box.all` is: TradingView compiles each of these (2026-12-03).
#[test]
fn a_drawing_collection_goes_wherever_an_array_of_its_kind_does() {
    let session = run(
        "type T\n    array<box> items\n\
         f(array<box> a) => a.size()\n\
         g() => box.all\n\
         h() => [box.all, line.all]\n\
         method size_or_99(array<box> a) => a.size() > 0 ? 99 : 0\n\
         k = box.new(0, 7.0, 1, 1.0)\n\
         array<box> declared = box.all\n\
         box[] bracketed = box.all\n\
         swapped = array.new<box>()\n\
         swapped := box.all\n\
         chosen = close > 0 ? box.all : array.new<box>()\n\
         [first, second] = h()\n\
         t = T.new(box.all)\n\
         a = declared.size() + bracketed.size() + swapped.size() + chosen.size()\n\
         b = f(box.all) + g().size() + first.size() + second.size() + t.items.size()\n\
         c = array.new<box>().concat(box.all).size() + box.all.slice(0, 1).size()\n\
         found = box.all.includes(k) and box.all.indexof(k) == 0\n\
         s = 0.0\n\
         for [i, each] in box.all\n    s += i + each.get_top()\n\
         own = box.all.size_or_99()",
        1,
    );
    for (name, expected) in [("a", 4), ("b", 4), ("c", 2), ("own", 99)] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }
    assert_eq!(value(&session, "found"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "s"), RuntimeValue::Float(7.0));
}

#[test]
fn a_method_a_drawing_collection_lacks_is_refused_once() {
    for body in [
        "x = table.all.nosuch()",
        "x = table.all.first().set_x1(1)",
        "for each in box.all\n    each.set_text_size_of_nothing()",
        "x = line.all.first().get_text()",
    ] {
        assert_eq!(diagnostic_codes(body), ["PINE3064"], "{body}");
    }
}

/// TradingView refuses each of these too.
#[test]
fn a_drawing_collection_is_an_array_of_its_own_kind() {
    for body in [
        "method count(array<label> a) => a.size()\nx = box.all.count()",
        "label y = box.all.first()",
    ] {
        assert!(!diagnostic_codes(body).is_empty(), "{body}");
    }
}

#[test]
fn an_unknown_member_of_a_variable_namespace_is_an_error_not_a_string() {
    let source = "//@version=6\nindicator(\"T\")\nx = ta.nonexistent\nplot(close)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(crate::runtime::session::RunError::Script(diagnostic)) = session.evaluate(&bars(2))
    else {
        panic!("expected a script error");
    };
    assert_eq!(diagnostic.code, "PINE4008");
    assert!(diagnostic.message.contains("ta.nonexistent"));
    // Named constants of the other namespaces still read as themselves.
    let session = run("style = label.style_label_up\nplot(close)", 1);
    assert_eq!(
        value(&session, "style"),
        RuntimeValue::String("label.style_label_up".into())
    );
}

#[test]
fn a_method_can_take_an_enum_receiver() {
    let session = run(
        "enum Side\n    long\n    short\n\
         method sign(Side this) =>\n    this == Side.long ? 1 : -1\n\
         up = Side.long.sign()\n\
         down = sign(Side.short)",
        1,
    );
    assert_eq!(value(&session, "up"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "down"), RuntimeValue::Int(-1));
}

#[test]
fn named_time_zones_follow_daylight_saving_time() {
    // The first bar opens at the epoch, 00:00 UTC: 19:00 the day before in New York (standard time).
    let session = run(
        "ny = hour(time, \"America/New_York\")\n\
         tokyo = hour(time, \"Asia/Tokyo\")\n\
         plain = hour(time, \"UTC-5\")\n\
         open930 = timestamp(\"America/New_York\", 2024, 7, 15, 9, 30)\n\
         shown = str.format_time(open930, \"HH:mm\", \"America/New_York\")",
        1,
    );
    assert_eq!(value(&session, "ny"), RuntimeValue::Int(19));
    assert_eq!(value(&session, "tokyo"), RuntimeValue::Int(9));
    assert_eq!(value(&session, "plain"), RuntimeValue::Int(19));
    // 09:30 on a July day in New York is 13:30 UTC.
    assert_eq!(
        value(&session, "open930"),
        RuntimeValue::Int(1_721_050_200_000)
    );
    assert_eq!(
        value(&session, "shown"),
        RuntimeValue::String("09:30".into())
    );
}

#[test]
fn a_name_no_zone_has_is_warned_about() {
    let codes = diagnostic_codes(
        "z = input.string(\"Asia/Olympus\", \"zone\")\nok = hour(time, \"Asia/Jerusalem\")\nplot(close)",
    );
    assert_eq!(codes, ["PINE7007"]);
}

/// Asia/Bahrain is UTC+3. A zone that was missing made `timestamp()` give `na`, and a script that
/// moved its drawings to that time lost them.
#[test]
fn timestamp_in_a_zone_beyond_the_major_exchanges() {
    let session = run(
        "t = timestamp(\"Asia/Bahrain\", 2024, 7, 15, 15, 0)\nh = hour(t, \"Asia/Bahrain\")",
        1,
    );
    assert_eq!(value(&session, "t"), RuntimeValue::Int(1_721_044_800_000));
    assert_eq!(value(&session, "h"), RuntimeValue::Int(15));
}

/// TradingView's RE10133, probed for each function that takes a zone.
#[test]
fn a_name_no_zone_has_stops_the_script() {
    for body in [
        "x = hour(time, \"Asia/Olympus\")",
        "x = year(time, \"\")",
        "x = hour(time, string(na))",
        "x = dayofweek(int(na), \"EST\")",
        "x = minute(time, timezone = \"utc\")",
        "x = timestamp(\"Asia/Olympus\", 2024, 1, 1)",
        "x = timestamp(\"+0200\", 2024, 1, 1, 12, 0)",
        "x = timestamp(\"\", 2024, 1, 1)",
        "x = timestamp(timezone = \"est\", year = 2024, month = 1, day = 1)",
        "x = str.format_time(time, \"HH\", \"\")",
        "x = str.format_time(int(na), \"HH\", \"Asia/Olympus\")",
        "x = time(\"D\", \"0930-1600\", \"Asia/Olympus\")",
        "x = time(\"D\", \"\", \"Asia/Olympus\")",
        "x = time(\"D\", \"junk\", \"Asia/Olympus\")",
        "x = time_close(\"D\", \"0930-1600\", \"Asia/Olympus\")",
    ] {
        assert_eq!(runtime_error_code(body), "PINE4042", "{body}");
    }
}

#[test]
fn a_zone_that_is_omitted_or_meant_as_the_exchange_one_runs() {
    // `time()` and `time_close()` alone take `""` and `na` as the exchange zone; a branch that is
    // not run asks about no zone.
    let session = run(
        "a = time(\"D\", \"0000-0000\", \"\")\n\
         b = time_close(\"D\", \"0000-0000\", string(na))\n\
         c = hour(time)\n\
         d = str.format_time(time, \"HH\")\n\
         e = timestamp(2024, 1, 1)\n\
         if close < 0\n    f = hour(time, \"EST\")",
        1,
    );
    for name in ["a", "b", "c", "d", "e"] {
        assert_ne!(value(&session, name), RuntimeValue::Na, "{name}");
    }
}

#[test]
fn ratios_with_nothing_to_divide_are_na_or_what_tradingview_gives() {
    // A flat market: no money flow in either direction, and a zero-width range.
    let session = run(
        "flat = 100.0\n\
         flow = ta.mfi(flat, 3)\n\
         pos = ta.stoch(flat, flat, flat, 3)\n\
         plain = ta.wpr(3)",
        5,
    );
    // No down flow is 100 whether or not there is an up flow (TradingView, probe P10).
    assert_eq!(value(&session, "flow"), RuntimeValue::Float(100.0));
    // A source sitting on a flat window repeats the previous %K, and there is none yet.
    assert_eq!(value(&session, "pos"), RuntimeValue::Na);
    // The bars themselves still span 4 points, so %R is defined.
    assert!(matches!(value(&session, "plain"), RuntimeValue::Float(_)));
}

#[test]
fn strategy_settings_the_engine_cannot_honour_are_warnings_not_errors() {
    let source = "//@version=6\nstrategy(\"S\", overlay = true, use_bar_magnifier = true, fill_orders_on_standard_ohlc = true, backtest_fill_limits_assumption = 2, risk_free_rate = 1.5)\nplot(close)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut codes: Vec<&str> = program
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    codes.sort_unstable();
    // magnifier and fill limits are warned about; standard-OHLC fills are a no-op here, and the
    // risk-free rate is used.
    assert_eq!(codes, ["PINE7001", "PINE7001"]);
    let session = run(
        "amount = strategy.convert_to_account(12.5)\nsame = strategy.convert_to_symbol(3)",
        1,
    );
    assert_eq!(value(&session, "amount"), RuntimeValue::Float(12.5));
    assert_eq!(value(&session, "same"), RuntimeValue::Int(3));
    let codes = diagnostic_codes(
        "a = strategy.convert_to_symbol(1)\nb = strategy.convert_to_account(1)\nplot(close)",
    );
    assert_eq!(
        codes.iter().filter(|c| *c == "PINE7005").count(),
        2,
        "{codes:?}"
    );
}

#[test]
fn a_block_can_declare_a_name_an_outer_scope_already_has() {
    let session = run(
        "x = 1\n\
         y = 10\n\
         if bar_index >= 0\n    x = 2\n    y := y + x\n\
         for i = 0 to 1\n    x = 100 + i\n\
         i = 7\n\
         for i = 0 to 2\n    y += 1\n",
        2,
    );
    // `x = 2` inside the branch is a new local: the outer `x` is untouched, while `y := …` writes
    // through. The counter `i` is the loop's own, and the outer `i` survives it.
    assert_eq!(value(&session, "x"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "i"), RuntimeValue::Int(7));
    // `y` restarts at 10 on every bar: +2 in the branch (through the local x = 2), +3 in the second loop.
    assert_eq!(value(&session, "y"), RuntimeValue::Int(15));
    let codes = diagnostic_codes("x = 1\nif true\n    x = 2\nplot(close)");
    assert!(codes.is_empty(), "{codes:?}");
    // The same scope still may not declare a name twice, and a parameter is in the function's scope.
    let codes = diagnostic_codes("x = 1\nx = 2\nplot(close)");
    assert!(codes.contains(&"PINE3020".to_owned()), "{codes:?}");
    let codes = diagnostic_codes("f(a) =>\n    a = 2\n    a\nplot(f(1))");
    assert!(codes.contains(&"PINE3020".to_owned()), "{codes:?}");
}

#[test]
fn an_assignment_above_a_blocks_own_declaration_writes_the_outer_variable() {
    // `x := 5.0` runs before the block's own `x = 9.0` hides the outer `x`, so it sticks.
    let session = run(
        "x = 1.0\n\
         if bar_index >= 0\n    x := 5.0\n    x = 9.0\n\
         y = x",
        2,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Float(5.0));
    // Two blocks down, and in a loop: each iteration's `x := x + 1` is the outer `x`'s.
    let session = run(
        "x = 1.0\n\
         if bar_index >= 0\n    x := 5.0\n    if true\n        n = 2.0\n        if true\n            x = 9.0\n\
         y = x\n\
         z = 0.0\n\
         for i = 0 to 2\n    z := z + 1\n    z = 100.0\n",
        2,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "z"), RuntimeValue::Float(3.0));
}

#[test]
fn a_declaration_in_one_branch_does_not_undo_an_assignment_in_the_other() {
    let source = |condition: &str| {
        format!(
            "x = 1.0\n\
             if {condition}\n    x := 5.0\nelse\n    x = 7.0\n\
             y = x"
        )
    };
    let session = run(&source("bar_index >= 0"), 2);
    assert_eq!(value(&session, "y"), RuntimeValue::Float(5.0));
    // The `else` declares its own `x`: the outer one is untouched.
    let session = run(&source("bar_index < 0"), 2);
    assert_eq!(value(&session, "y"), RuntimeValue::Float(1.0));
    // A `switch` arm and its sibling.
    let session = run(
        "x = 1.0\n\
         switch bar_index\n    0 => x := 5.0\n    => x = 7.0\n\
         y = x",
        1,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Float(5.0));
}

#[test]
fn a_collection_assigned_above_a_blocks_own_declaration_is_the_outer_ones() {
    // `c0 := b` hits the outer `c0`; the inner `c0 = c0` is a local that ends with the inner block.
    // The push below goes to `b` while `close > 101` (bars 2 and 3), to `a` before.
    let session = run(
        "var a = array.new_float()\nvar b = array.new_float()\n\
         if bar_index >= 0\n    c0 = a\n    if close > 101\n        c0 := b\n        c0 = c0\n    c0.push(close)\n\
         in_a = array.size(a)\nin_b = array.size(b)",
        3,
    );
    assert_eq!(value(&session, "in_a"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "in_b"), RuntimeValue::Int(2));
    // The same through a sibling branch that declares its own `c0`.
    let session = run(
        "var a = array.new_float()\nvar b = array.new_float()\n\
         c0 = a\n\
         if close > 101\n    c0 := b\nelse\n    c0 = array.new_float()\n\
         c0.push(close)\n\
         in_a = array.size(a)\nin_b = array.size(b)",
        3,
    );
    assert_eq!(value(&session, "in_a"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "in_b"), RuntimeValue::Int(2));
}

#[test]
fn a_block_left_early_still_puts_the_outer_value_back() {
    // `break` leaves the body after its declaration, `continue` before it.
    let session = run(
        "x = 1.0\n\
         for i = 0 to 3\n    x := x + 1\n    if i == 1\n        continue\n    x = 50.0\n    if i == 2\n        break\n\
         y = x",
        2,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Float(4.0));
}

#[test]
fn a_loop_local_keeps_the_value_of_its_last_iteration_in_its_history() {
    // `sample` hides nothing: it is a name of the loop body alone, so the slot the first
    // iteration leaves is not an outer value for the second to save and put back. On the last bar
    // (2), `sample[1]` is the previous bar's last value, 1 * 10 + 2.
    let session = run(
        "f() =>\n    out = 0.0\n    for i = 0 to 2\n        sample = bar_index * 10 + i\n        out := sample[1]\n    out\n\
         r = f()",
        3,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Int(12));
}

#[test]
fn a_loop_counter_keeps_the_value_of_its_last_iteration_in_its_history() {
    // The counter hides nothing, so the slot the previous bar's run leaves is not an outer value
    // to save and put back. The loop is longer on every bar (3, 5, 7); on the last bar `i[1]` is
    // the previous bar's last counter, 5, at every iteration.
    let session = run(
        "f() =>\n    out = 0.0\n    for i = 0 to 3 + bar_index * 2\n        out := i[1]\n    out\n\
         r = f()",
        3,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Int(5));
    // Also at the top level, and for the index and value of a `for ... in`.
    let session = run(
        "var a = array.new_float()\n\
         if bar_index == 0\n    a.push(10.0)\n    a.push(20.0)\n\
         a.push(bar_index)\n\
         out = 0.0\n\
         for i = 0 to 3 + bar_index * 2\n    out := i[1]\n\
         pos = 0.0\n\
         for [k, v] in a\n    pos := k[1]\n",
        3,
    );
    assert_eq!(value(&session, "out"), RuntimeValue::Int(5));
    // `a` holds 10, 20, 0, 1, 2 on the last bar: the previous bar's last index was 3.
    assert_eq!(value(&session, "pos"), RuntimeValue::Int(3));
}

#[test]
fn a_declaration_that_hides_an_outer_name_takes_it_after_its_initializer_ran() {
    // The initializer runs before the block's own `x` exists: its `x := 5` is the outer one's.
    let session = run(
        "x = 1\n\
         if bar_index >= 0\n    x = if bar_index >= 0\n        x := 5\n        9\n    else\n        8\n\
         y = x",
        2,
    );
    assert_eq!(value(&session, "y"), RuntimeValue::Int(5));
}

#[test]
fn a_function_reads_the_global_its_branch_declares_again_outside_that_branch() {
    // `level = 1.0` is a local of its `if` alone: after the branch, taken or not, and above a
    // declaration of the function's own, `level` is the global.
    let session = run(
        "level = close\n\
         skipped() =>\n    if false\n        level = 1.0\n    level\n\
         taken() =>\n    if true\n        level = 1.0\n    level\n\
         looped() =>\n    for i = 0 to 1\n        level = 1.0\n    level\n\
         above() =>\n    first = level\n    level = 2.0\n    first + level\n\
         a = skipped()\n\
         b = taken()\n\
         c = looped()\n\
         d = above()",
        3,
    );
    // The last bar closes at 103.
    assert_eq!(value(&session, "a"), RuntimeValue::Float(103.0));
    assert_eq!(value(&session, "b"), RuntimeValue::Float(103.0));
    assert_eq!(value(&session, "c"), RuntimeValue::Float(103.0));
    assert_eq!(value(&session, "d"), RuntimeValue::Float(105.0));
    assert_eq!(value(&session, "level"), RuntimeValue::Float(103.0));
}

#[test]
fn a_function_reads_the_global_not_its_callers_local_of_that_name() {
    // Functions see their own names and the script's, never their caller's: Pine scopes are lexical.
    let session = run(
        "len = 1\n\
         length = 3\n\
         v = 1\n\
         g() =>\n    len\n\
         f() =>\n    len = 50\n    a = g()\n    a + len\n\
         h() =>\n    length\n\
         k(length) =>\n    h() + length\n\
         inner() =>\n    v\n\
         middle() =>\n    inner()\n\
         outer() =>\n    v = 7\n    middle() + v\n\
         a = f()\n\
         b = k(10)\n\
         c = outer()",
        3,
    );
    // The caller's own `len` is back after the call.
    assert_eq!(value(&session, "a"), RuntimeValue::Int(51));
    // A parameter is a local too.
    assert_eq!(value(&session, "b"), RuntimeValue::Int(13));
    // Two calls down, past a function that has no `v` of its own.
    assert_eq!(value(&session, "c"), RuntimeValue::Int(8));
}

#[test]
fn a_function_reads_the_global_its_callers_var_local_shadows() {
    let session = run(
        "n = 5\n\
         g() =>\n    n\n\
         counter() =>\n    var int n = 10\n    n += 1\n    g() + n\n\
         x = counter()",
        3,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Int(18));
}

#[test]
fn a_var_local_named_like_a_global_keeps_its_own_value() {
    let session = run(
        "n = 5\n\
         counter() =>\n    var int n = 10\n    n += 1\n    n\n\
         first = counter()\n\
         after = n",
        3,
    );
    assert_eq!(value(&session, "first"), RuntimeValue::Int(13));
    assert_eq!(value(&session, "after"), RuntimeValue::Int(5));
}

#[test]
fn a_loop_variable_may_carry_its_type() {
    let session = run(
        "type Zone\n    float top\n\
         zones = array.from(Zone.new(1.0), Zone.new(2.0))\n\
         total = 0\n\
         for int i = 0 to 3\n    total += i\n\
         sum = 0.0\n\
         for Zone z in zones\n    sum += z.top\n\
         last = 0.0\n\
         for [int index, Zone z] in zones\n    last := index + z.top\n\
         plain = 0.0\n\
         for z in zones\n    plain += z.top",
        1,
    );
    assert_eq!(value(&session, "total"), RuntimeValue::Int(6));
    assert_eq!(value(&session, "sum"), RuntimeValue::Float(3.0));
    assert_eq!(value(&session, "last"), RuntimeValue::Float(3.0));
    assert_eq!(value(&session, "plain"), RuntimeValue::Float(3.0));
}

#[test]
fn copy_makes_an_independent_object() {
    let session = run(
        "type Point\n    float x\n    float y\n\
         a = Point.new(1.0, 2.0)\n\
         b = a.copy()\n\
         b.x := 10.0\n\
         ax = a.x\n\
         bx = b.x\n\
         by = b.y",
        1,
    );
    assert_eq!(value(&session, "ax"), RuntimeValue::Float(1.0));
    assert_eq!(value(&session, "bx"), RuntimeValue::Float(10.0));
    assert_eq!(value(&session, "by"), RuntimeValue::Float(2.0));
}

#[test]
fn a_request_may_sit_inside_another_requests_expression() {
    let session = run(
        "inner() =>\n    request.security(syminfo.tickerid, timeframe.period, close)\n\
         outer = request.security(syminfo.tickerid, timeframe.period, inner() + 1)",
        3,
    );
    // The last bar closes at 103 (the helper's bars close at 101 + index).
    assert_eq!(value(&session, "outer"), RuntimeValue::Float(104.0));
    // A request that requests itself is cut off, not run away.
    let source = "//@version=6\nindicator(\"T\")\nf() =>\n    request.security(syminfo.tickerid, timeframe.period, f())\nx = f()";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(crate::runtime::session::RunError::Script(diagnostic)) = session.evaluate(&bars(3))
    else {
        panic!("expected the nesting limit");
    };
    assert_eq!(diagnostic.code, "PINE4023");
}

#[test]
fn the_first_row_added_to_an_empty_matrix_sets_its_width() {
    let session = run(
        "var matrix<float> hist = matrix.new<float>()\n\
         if bar_index < 2\n    hist.add_row(hist.rows(), array.from(1.0 + bar_index, 2.0, 3.0))\n\
         rows = hist.rows()\n\
         columns = hist.columns()\n\
         float corner = bar_index == 2 ? hist.get(1, 0) : na",
        3,
    );
    assert_eq!(value(&session, "rows"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "columns"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "corner"), RuntimeValue::Float(2.0));
}

#[test]
fn calls_on_a_drawing_variable_that_is_still_na_do_nothing() {
    let session = run(
        "var line l = na\n\
         var polyline p = na\n\
         l.delete()\n\
         l.set_x1(3)\n\
         p.delete()\n\
         x = l.get_x1()\n\
         done = true",
        2,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Na);
    assert_eq!(value(&session, "done"), RuntimeValue::Bool(true));
}

#[test]
fn a_script_may_declare_a_name_a_builtin_variable_has() {
    // `low` is the script's from the declaration on, on every bar.
    let session = run(
        "dummy = 1\n\
         low = high - 1000.0\n\
         after = low\n\
         lagged = low[1]",
        3,
    );
    // The bars are low = price - 2 (98 + index): the third bar's builtin low is 100.
    assert_eq!(
        value(&session, "after"),
        RuntimeValue::Float(104.0 - 1000.0)
    );
    // `low[1]` keeps reading the builtin's history (a documented approximation).
    assert_eq!(value(&session, "lagged"), RuntimeValue::Float(99.0));
    let codes = diagnostic_codes("low = high - 1\nplot(low)");
    assert_eq!(codes, ["PINE7006"]);
}

#[test]
fn a_builtin_variable_read_above_its_declaration_cannot_be_shadowed() {
    // As in TradingView: once the script has used the builtin, the name cannot also be its own.
    let source = "//@version=6\nindicator(\"T\")\nx = open\nopen = 1\nplot(x + open)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let error = program
        .diagnostics
        .iter()
        .find(|d| d.code == "CE10190")
        .unwrap_or_else(|| panic!("{:?}", program.diagnostics));
    assert_eq!(
        error.message,
        "Cannot shadow the built-in variable \"open\" because it has already been used as a built-in."
    );
    assert_eq!(
        error.severity,
        crate::syntax::token::DiagnosticSeverity::Error
    );
    assert_eq!(error.range.start.line, 4, "on the declaration");
    // Declared before any read, it stays the warning.
    assert_eq!(diagnostic_codes("open = 1\nplot(open)"), ["PINE7006"]);
}

#[test]
fn a_declaration_whose_own_value_reads_the_builtin_cannot_shadow_it() {
    // TradingView (measured 2026-12-03): the declaration's own value counts as a read above it,
    // for every kind of declaration and in every scope.
    for body in [
        "open = open * 2",
        "var low = low",
        "varip low = low",
        "var close = close[1]",
        "open = math.max(1.0, open)",
        "if barstate.isfirst\n    low = low\n    low := low",
        "f() =>\n    hl2 = hl2 * 2\n    hl2\nx = f()",
        "g(a) => [a, a]\n[high, other] = g(high)",
        "low = if barstate.isfirst\n    low",
    ] {
        assert!(
            diagnostic_codes(body).contains(&"CE10190".to_owned()),
            "{body}: {:?}",
            diagnostic_codes(body)
        );
    }
    // The same through other statements.
    for body in [
        "for close in array.from(close)\n    x = close",
        "for [i, close] in array.from(close)\n    x = close",
        "for [second, v] in array.from(second)\n    x = v",
        "x = second\nfor second = 0 to 3\n    y = second",
        "f() => low\nlow = 1.0\nx = f()",
        "x = if true\n    y = low\n    y\nlow = 1.0",
        "for i = 0 to second\n    x = i\nsecond = 1",
        "if true\n    low = low * 2\nlow = 1.0",
    ] {
        assert!(
            diagnostic_codes(body).contains(&"CE10190".to_owned()),
            "{body}: {:?}",
            diagnostic_codes(body)
        );
    }
    // A read of the script's own variable, parameter or loop counter is no read of the builtin
    // (TradingView compiles all of these, measured 2026-12-03).
    for body in [
        "second = 5\nif barstate.isfirst\n    second = second + 1",
        "f(low) =>\n    if true\n        low = low * 2\n    low\nx = f(close)",
        "for hour = 0 to 2\n    if true\n        hour = hour + 1",
        "for second = 0 to second\n    x = second",
        "low = 1.0\nf() =>\n    low = low + 1\n    low\nx = f()",
        "low = if barstate.isfirst\n    low = 2.0\n    low\nelse\n    1.0",
        "f(float low) => low\nlow = f(low = open)",
        "second = 5\nx = second\nif true\n    second = 2",
        "g(a) => [a, a]\nf(high) =>\n    if true\n        [high, other] = g(high)\n    high\nx = f(close)",
        "if true\n    low = 1.0\n    x = low\nlow = 2.0",
        "f(low) => low\nlow = 1.0\nx = f(low)",
        "x = low\nf(low) => low\ny = f(x)",
        "for hour = 0 to 3\n    x = hour\nhour = 1",
        "second = 5\nf() => second\nif true\n    second = 2",
        "x = dayofweek.monday\ndayofweek = 1",
        // Parameter and function names are never refused for it.
        "x = low\nf(low) => low * 2\ny = f(x)",
        "x = close\nmethod m(float close) => close\ny = x.m()",
        "f(a) => a + low\ng(low) => low\nx = f(1) + g(2)",
        "x = low\nlow(a) => a\ny = low(x)",
    ] {
        assert!(
            !diagnostic_codes(body).contains(&"CE10190".to_owned()),
            "{body}: {:?}",
            diagnostic_codes(body)
        );
    }
    // Reading the name after the declaration reads the script's own: only the warning.
    assert_eq!(
        diagnostic_codes("open = 1\nopen := open + 1\nplot(open)"),
        ["PINE7006"]
    );
}

#[test]
fn a_variable_named_like_a_builtin_keeps_its_value_between_bars() {
    // TradingView (measured 2026-12-03): `var` and `varip` count on, an ordinary one starts over,
    // and `second[1]` reads the script's own previous value.
    let session = run(
        "var second = 0\nsecond += 1\n\
         varip minute = 0\nminute += 1\n\
         hour = 0\nhour += 1\n\
         f() =>\n    var dayofweek = 0\n    dayofweek += 1\n    dayofweek\n\
         inFunction = f()\n\
         var month = 0\nif bar_index % 2 == 0\n    month += 1\n\
         counted = second\nvariped = minute\nordinary = hour\n\
         before = second[1]\nsometimes = month",
        5,
    );
    for (name, expected) in [
        ("counted", 5),
        ("variped", 5),
        ("ordinary", 1),
        ("inFunction", 5),
        ("before", 4),
        ("sometimes", 3),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }
}

#[test]
fn shadowing_a_builtin_variable_follows_the_manual_and_the_published_scripts() {
    // Pine manual, Variable declarations > Scopes > Shadowing: shadowing a built-in variable is a
    // compiler warning, and a compilation error once the script uses the built-in. The corpus shows how
    // far that reaches: `aVFtPnUh` declares a local `hl2` in a function and reads the built-in `hl2` at
    // global scope further down, and TradingView accepts it, so only a read above the declaration counts.
    let warns = |body: &str| diagnostic_codes(body) == ["PINE7006"];
    let errors = |body: &str| diagnostic_codes(body).contains(&"CE10190".to_owned());
    // Never read as the built-in: a warning, in every kind of scope.
    assert!(warns("open = 1"));
    assert!(warns("open = 1\nplot(open)"));
    assert!(warns(
        "f(x) =>\n    float hl2 = x * 2\n    hl2 + 1\nplot(f(close))"
    ));
    assert!(warns("for time = 0 to 1\n    plot(time)"));
    assert!(warns("if barstate.isfirst\n    low = 1.0\n    plot(low)"));
    // A local shadow, then the built-in read below it, outside its block: still a warning.
    assert!(warns(
        "f(x) =>\n    float hl2 = x * 2\n    hl2 + 1\nplot(f(close))\nplot(hl2)"
    ));
    // The built-in read above the declaration, in any scope: an error.
    assert!(errors("x = open\nopen = 1\nplot(x)"));
    assert!(errors("plot(open)\nopen = 1"));
    assert!(errors("f() => open\nopen = 1\nplot(f())"));
    assert!(errors(
        "if barstate.isfirst\n    x = low\nf() =>\n    low = 1.0\n    low\nplot(f())"
    ));
    // A namespace's name is free.
    assert!(diagnostic_codes("barstate = 1\nplot(barstate)").is_empty());
}

fn error_messages(body: &str, code: &str) -> Vec<String> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    compiler::compile(&source, Limits::default(), &NoLibraries)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == code)
        .map(|d| d.message)
        .collect()
}

#[test]
fn a_collection_in_a_collection_type_template_is_ce10025() {
    // TradingView's messages, measured 2026-11-30: an `array`/`matrix` annotation names the kind;
    // `.new<…>` and map templates give the way round.
    let template = "Cannot use a collection in a type template of another collection. Create a user-defined type with that collection as a field and use it instead.";
    for (body, message) in [
        (
            "array<array<float>> a = na",
            "Arrays of type array are not supported.",
        ),
        (
            "array<matrix<float>> a = na",
            "Arrays of type matrix are not supported.",
        ),
        (
            "array<map<string, int>> a = na",
            "Arrays of type map are not supported.",
        ),
        (
            "matrix<array<float>> a = na",
            "Matrix of type array are not supported.",
        ),
        (
            "f(array<array<int>> a) => 1",
            "Arrays of type array are not supported.",
        ),
        (
            "type Row\n    array<array<float>> cells\n",
            "Arrays of type array are not supported.",
        ),
        ("a = array.new<array<float>>()", template),
        ("g = matrix.new<array<float>>(1, 1)", template),
        ("map<string, array<int>> m = na", template),
        ("m = map.new<string, array<float>>()", template),
        ("m = map.new<string, map<string, int>>()", template),
        ("array[] a = na", "\"array\" is not a valid type keyword."),
        ("matrix[] a = na", "\"matrix\" is not a valid type keyword."),
        ("map[] a = na", "\"map\" is not a valid type keyword."),
        (
            "f(array[] a) => 1",
            "\"array\" is not a valid type keyword.",
        ),
    ] {
        assert_eq!(
            error_messages(body, "CE10025").first().map(String::as_str),
            Some(message),
            "{body}"
        );
    }
}

#[test]
fn a_history_offset_drops_its_fraction_toward_zero() {
    // TradingView, measured 2026-11-30: `close[1.5]` and `close[1.9]` read `close[1]`, `close[-0.5]`
    // reads `close`, from a literal or a float variable.
    let session = run(
        "float lag = 1.9\na = close[1.5] - close[1]\nb = close[lag] - close[1]\nc = close[-0.5] - close",
        5,
    );
    for name in ["a", "b", "c"] {
        assert_eq!(value(&session, name), RuntimeValue::Float(0.0), "{name}");
    }
}

#[test]
fn a_collection_of_a_type_with_a_collection_field_compiles() {
    let body = "type Row\n    array<float> cells\nrows = array.new<Row>()\nm = map.new<string, Row>()\nfloat[] plain = array.new_float()\nplot(close)";
    assert!(
        diagnostic_codes(body).is_empty(),
        "{:?}",
        diagnostic_codes(body)
    );
}

#[test]
fn the_reserved_words_cannot_name_a_variable_function_parameter_or_counter() {
    let message = |word: &str| format!("\"{word}\" cannot be used as a variable or function name.");
    for word in [
        "catch", "class", "do", "ellipse", "is", "polygon", "range", "return", "struct", "text",
        "throw", "try",
    ] {
        for body in [
            format!("{word} = 1\nplot({word})"),
            format!("float {word} = 1.0\nplot({word})"),
            format!("{word}(float x) => x\nplot({word}(1))"),
            format!("f(int {word}) => {word}\nplot(f(1))"),
            format!("for {word} = 0 to 2\n    plot({word})"),
            format!("[{word}, other] = ta.macd(close, 12, 26, 9)\nplot({word})"),
        ] {
            assert_eq!(error_messages(&body, "CE10150"), [message(word)], "{body}");
        }
    }
}

#[test]
fn a_reserved_word_in_a_for_in_loop_names_both_counters() {
    let body = "values = array.from(1.0, 2.0)\nfor [range, text] in values\n    plot(text)";
    assert_eq!(error_messages(body, "CE10150").len(), 2);
}

#[test]
fn a_reserved_word_cannot_name_a_method_type_enum_field_or_member() {
    for body in [
        "method text(float this) => this",
        "method range(float this) => this\nrange(int x) => x",
        "type text\n    float a",
        "type S\n    float range",
        "type S\n    float text",
        "enum range\n    a",
        "enum E\n    range",
    ] {
        assert!(!error_messages(body, "CE10150").is_empty(), "{body}");
    }
}

#[test]
fn a_reserved_word_inside_a_block_used_as_a_value_is_ce10150() {
    for body in [
        "x = if close > open\n    range = high - low\n    range\nelse\n    0.0\nplot(x)",
        "x = switch\n    close > open =>\n        text = 1.0\n        text\n    => 0.0\nplot(x)",
        "var x = 0.0\nx := if true\n    range = 1.0\n    range\nplot(x)",
        "f() =>\n    y = if true\n        struct = 1.0\n        struct\n    y\nplot(f())",
        "x = if true\n    for range = 0 to 1\n        1\n    1\nplot(x)",
    ] {
        assert_eq!(error_messages(body, "CE10150").len(), 1, "{body}");
    }
    // A block's own names and the ones around it work as in any other block.
    let body = "var y = 1\nfor i = 0 to 3\n    x = if i > 2\n        break\n    else\n        z = i + y\n        y := z\n        z\n    y := x\nplot(y)";
    assert!(
        diagnostic_codes(body).is_empty(),
        "{:?}",
        diagnostic_codes(body)
    );
}

/// Every form below was compiled on TradingView (2026-12-01).
#[test]
fn fill_takes_two_plots_or_two_hlines() {
    let head = "p = plot(close)\nq = plot(open)\nh = hline(80)\ng = hline(20)\n";
    for (call, parameter) in [
        ("fill(h, p)", "hline2"),
        ("fill(p, h)", "hline1"),
        ("fill(h, p, 80, 20, color.red, color.green)", "plot1"),
        ("fill(h, g, show_last = 5)", "plot1"),
        ("fill(plot1 = h, plot2 = g)", "plot1"),
    ] {
        let found = error_messages(&format!("{head}{call}"), "CE10123");
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert!(
            found[0].contains(&format!("argument \"{parameter}\"")),
            "{call}: {found:?}"
        );
    }
    for call in [
        "fill(p, q)",
        "fill(h, g)",
        "fill(p, q, show_last = 5)",
        "fill(h, g, 80, 20, color.red, color.green)",
        "fill(hline1 = h, hline2 = g, color = close > open ? color.red : color.green)",
        "fill(plot(high), plot(low))",
        "fill(hline(1), h, color.red, \"t\", true)",
    ] {
        // `show_last` still warns that it is not honoured, so only errors count.
        let found = error_messages(&format!("{head}{call}"), "CE10123");
        assert!(found.is_empty(), "{call}: {found:?}");
    }
}

/// What TradingView draws across the whole pane between two hlines, and what bar by bar.
/// Not matched yet, both spanning the pane there: a colour a user function returns (the checker
/// keeps no qualifier for those) and a plain variable reassigned with another constant.
#[test]
fn only_a_const_coloured_fill_is_marked_constant() {
    let head = "//@version=6\nindicator(\"T\")\na = hline(80)\nb = hline(20)\n";
    for (body, constant) in [
        ("fill(a, b)", true),
        ("fill(a, b, color.new(color.blue, 94), \"Range\")", true),
        (
            "c = color.rgb(1, 2, 3)\nfill(a, b, color = c, display = display.all)",
            true,
        ),
        ("fill(a, b, 80, 20, color.red, color.green)", true),
        ("var c = color.rgb(1, 2, 3)\nfill(a, b, color = c)", true),
        ("varip c = color.rgb(1, 2, 3)\nfill(a, b, color = c)", true),
        (
            "c = true ? color.new(color.blue, 0) : color.red\nfill(a, b, c)",
            true,
        ),
        (
            "fill(a, b, input.int(40), 30, color.red, color.green)",
            false,
        ),
        ("fill(a, b, color.new(color.blue, input.int(0)))", false),
        ("fill(a, b, color = input.color(color.blue))", false),
        (
            "fill(a, b, color = syminfo.mintick > 0 ? color.red : color.blue)",
            false,
        ),
        (
            "fill(a, b, color = bar_index >= 0 ? color.red : color.blue)",
            false,
        ),
        ("var c = color.red\nc := color.blue\nfill(a, b, c)", false),
        (
            "fill(a, b, bar_index >= 0 ? 80 : 0, 20, color.red, color.green)",
            false,
        ),
        (
            "fill(a, b, top_value = 80, bottom_value = 20, top_color = input.color(color.red), bottom_color = color.green)",
            false,
        ),
    ] {
        let program = compiler::compile(&format!("{head}{body}"), Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{body}: {:?}", program.diagnostics);
        assert_eq!(!program.constant_fills.is_empty(), constant, "{body}");
    }
}

/// `var` alone does not make a value `series`; compiled on TradingView (2026-12-01).
#[test]
fn a_var_keeps_its_values_qualifier() {
    for body in [
        "var int n = 14\nplot(ta.ema(close, n))",
        "varip int n = 14\nplot(ta.ema(close, n))",
        "var int n = 14\nsimple int m = n",
        "var int n = 14\nn := 15\nsimple int m = n",
    ] {
        assert!(error_messages(body, "PINE3031").is_empty(), "{body}");
    }
    for body in [
        "var int n = bar_index + 1\nsimple int m = n",
        // A `var` that is assigned to is `simple`, no longer `const`.
        "var int n = 14\nn := 15\nconst int m = n",
        // Reassigned inside a block used as a value.
        "var int n = 14\nx = if close > open\n    n := n + 1\n    n\nsimple int m = n",
    ] {
        assert_eq!(error_messages(body, "PINE3031").len(), 1, "{body}");
    }
}

/// The qualifier of `x` where it is read, as TradingView's compiler has it (measured 2026-12-28):
/// `const` if a `const int` takes it, `simple` if a `simple int` does, else `series`.
fn qualifier_of_x(body: &str) -> &'static str {
    let (before, indent) = match body.split_once("<read>") {
        Some((before, _)) => (before, &before[before.rfind('\n').map_or(0, |at| at + 1)..]),
        None => (body, ""),
    };
    let after = body.split_once("<read>").map_or("", |(_, after)| after);
    let read = |qualifier: &str| match body.contains("<read>") {
        true => format!("{before}{qualifier} int y = x{after}"),
        false => format!("{before}{indent}\n{qualifier} int y = x"),
    };
    ["const", "simple"]
        .into_iter()
        .find(|qualifier| error_messages(&read(qualifier), "PINE3031").is_empty())
        .unwrap_or("series")
}

#[test]
fn a_reassignment_raises_a_qualifier_only_as_far_as_what_it_brings() {
    for (body, expected) in [
        ("x = 1\nx := 2", "const"),
        ("x = 1\nx += 2", "const"),
        ("x = 1\nx := x + 1", "const"),
        ("x = 1\nx := true ? 2 : 3", "const"),
        ("x = 1\nif true\n    x := 2", "const"),
        ("x = 1\nswitch\n    true => x := 2\n    => x := 3", "const"),
        ("x = 1\nwhile true\n    x := 2\n    break", "const"),
        (
            "x = 1\nwhile true\n    if close > open\n        break\n    x := 2\n    break",
            "const",
        ),
        ("x = 1\nx := int(syminfo.mintick)", "simple"),
        ("x = 1\nif syminfo.mintick > 0\n    x := 2", "simple"),
        (
            "x = 1\nswitch syminfo.tickerid\n    \"a\" => x := 2\n    => x := 3",
            "simple",
        ),
        ("x = 1\nx := bar_index", "series"),
        ("x = bar_index\nx := 2", "series"),
        ("x = 1\nif close > open\n    x := 2", "series"),
        ("x = 1\nif barstate.islast\n    x := 2", "series"),
        (
            "x = 1\nif close > open\n    if true\n        x := 2",
            "series",
        ),
        (
            "x = 1\nif close > open\n    y = 1\nelse\n    x := 2",
            "series",
        ),
        (
            "x = 1\nif false\n    y = 1\nelse if close > open\n    y = 2\nelse\n    x := 2",
            "series",
        ),
        (
            "x = 1\nswitch\n    close > open => 1\n    true => x := 2\n    => 3",
            "series",
        ),
        // A `for` body is `series` whatever its bounds; a `while` body goes by its condition.
        ("x = 1\nfor i = 0 to 2\n    x := 2", "series"),
        ("x = 1\nfor v in array.from(1, 2)\n    x := 2", "series"),
        ("x = 1\nn = 0\nwhile n < 3\n    n += 1\n    x := 2", "const"),
        (
            "x = 1\nn = 0\nwhile n < bar_index % 3\n    n += 1\n    x := 2",
            "series",
        ),
        ("x = 1\nonce\n    x := 2", "const"),
        ("x = 1\nonce close > open\n    x := 2", "series"),
        // Only the conditions inside the variable's own block count.
        (
            "if close > open\n    x = 1\n    if true\n        x := 2\n    <read>",
            "const",
        ),
        ("for i = 0 to 2\n    x = 1\n    x := 2\n    <read>", "const"),
        ("x = 1\nif close > open\n    x = 5\n    x := 2", "const"),
        // A read sees the assignments written above it, even in a loop.
        ("x = 1\n<read>\nx := bar_index", "const"),
        (
            "x = 1\nfor i = 0 to 2\n    <read>\n    x := bar_index",
            "const",
        ),
        (
            "x = 1\nif close > open\n    x := 2\nelse\n    <read>",
            "series",
        ),
        // An assigned `var` is no longer `const`.
        ("var x = 1", "const"),
        ("var x = 1\n<read>\nx := 2", "const"),
        ("var x = 1\nx := 2", "simple"),
        ("varip x = 1\nx += 2", "simple"),
        ("var x = 1\nif close > open\n    x := 2", "series"),
    ] {
        assert_eq!(qualifier_of_x(body), expected, "{body}");
    }
}

/// An `if`, `switch` or loop used as a value, the other operators, builtins and functions
/// (TradingView's compiler, measured 2026-12-28).
#[test]
fn an_assigned_value_brings_its_own_qualifier() {
    for (body, expected) in [
        ("x = 1\nx := if true\n    2", "const"),
        ("x = 1\nx := if true\n    2\nelse\n    3", "const"),
        (
            "x = 1\nx := if input.bool(true)\n    2\nelse\n    3",
            "simple",
        ),
        (
            "x = 1\nx := if syminfo.mintick > 0\n    2\nelse\n    3",
            "simple",
        ),
        ("x = 1\nx := if close > open\n    2\nelse\n    3", "series"),
        ("x = 1\nx := if true\n    bar_index", "series"),
        ("x = 1\nx := if true\n    input.int(5)", "simple"),
        ("x = 1\nx := if false\n    bar_index\nelse\n    2", "series"),
        (
            "x = 1\nx := if false\n    2\nelse if true\n    3\nelse\n    4",
            "const",
        ),
        (
            "x = 1\nx := if false\n    2\nelse if close > open\n    3\nelse\n    4",
            "series",
        ),
        ("x = 1\nx := if true\n    z = 2\n    z + 1", "const"),
        ("x = 1\nx := if true\n    z = 2\n    z := 3\n    z", "const"),
        ("x = 1\nx := if true\n    if true\n        2", "const"),
        (
            "x = 1\nx := if true\n    if close > open\n        2",
            "series",
        ),
        ("int x = if true\n    2", "const"),
        ("int x = if close > open\n    2", "series"),
        ("int x = if input.bool(true)\n    2", "simple"),
        ("int x = if syminfo.mintick > 0\n    2", "simple"),
        ("int x = switch\n    true => 2\n    => 3", "const"),
        ("x = 1\nx := switch\n    true => 2\n    => 3", "const"),
        ("x = 1\nx := switch\n    true => 2", "const"),
        (
            "x = 1\nx := switch \"a\"\n    \"a\" => 2\n    => 3",
            "const",
        ),
        (
            "x = 1\nx := switch input.string(\"a\")\n    \"a\" => 2\n    => 3",
            "simple",
        ),
        (
            "x = 1\nx := switch syminfo.tickerid\n    \"a\" => 2\n    => 3",
            "simple",
        ),
        (
            "x = 1\nx := switch\n    true => bar_index\n    => 3",
            "series",
        ),
        (
            "x = 1\nx := switch\n    true => 2\n    close > open => 3\n    => 4",
            "series",
        ),
        ("x = 1\nx := for i = 0 to 2\n    3", "series"),
        ("int x = for i = 0 to 2\n    3", "series"),
        (
            "x = 1\nn = 0\nx := while n < 3\n    n += 1\n    3",
            "simple",
        ),
        ("n = 0\nint x = while n < 3\n    n += 1\n    3", "simple"),
        (
            "n = 0\nint x = while n < bar_index % 3\n    n += 1\n    3",
            "series",
        ),
        ("var int x = if true\n    2", "const"),
        ("var x = 1\nx := if true\n    2", "simple"),
        ("x = 1\nx -= 2", "const"),
        ("x = 1\nx *= 2", "const"),
        ("x = 1\nx %= 2", "const"),
        ("x = 1\nx -= bar_index", "series"),
        ("x = 1\nx *= input.int(2)", "simple"),
        ("var x = 1\nx *= 2", "simple"),
        (
            "x = 1\nfor i = 0 to 1\n    for j = 0 to 1\n        x := 2",
            "series",
        ),
        (
            "x = 1\nif input.bool(true)\n    if syminfo.mintick > 0\n        x := 2",
            "simple",
        ),
        (
            "x = 1\nif input.bool(true)\n    while true\n        x := 2\n        break",
            "simple",
        ),
        (
            "x = 1\nfor i = 0 to 1\n    if true\n        x := 2",
            "series",
        ),
        (
            "x = 1\nif close > open\n    switch\n        true => x := 2",
            "series",
        ),
        (
            "x = 1\nif input.bool(true)\n    x := 2\nif true\n    x := 3",
            "simple",
        ),
        ("x = 1\nif true and input.bool(true)\n    x := 2", "simple"),
        ("x = 1\nif not barstate.islast\n    x := 2", "series"),
        (
            "x = 1\na = array.from(1, 2)\nfor [i, v] in a\n    x := 2",
            "series",
        ),
        (
            "type T\n    int v = 1\nt = T.new()\nx = 1\nx := t.v",
            "series",
        ),
        ("f() => 2\nx = 1\nx := f()", "const"),
        ("x = 1\nx := math.max(2, 3)", "const"),
        ("x = 1\nx := input.bool(true) ? 2 : 3", "simple"),
        ("x = 1\nx := na", "const"),
        ("x = 1\ny = 2\nx := y[1]", "series"),
        ("x = 1\nx := int(math.random())", "series"),
        ("x = 1\nx := time(\"D\")", "series"),
        ("x = 1\nx := ta.barssince(true)", "series"),
        ("x = 1\nx := str.length(\"ab\")", "const"),
        ("x = 1\nx := int(2.5)", "const"),
        ("x = 1\nx := math.round(2.5)", "const"),
        (
            "f(a) =>\n    x = a\n    x := 2\n    <read>\n    x\nplot(f(10))",
            "const",
        ),
        (
            "f(a) =>\n    x = a\n    x := 2\n    <read>\n    x\nplot(f(bar_index))",
            "const",
        ),
        (
            "f(a) =>\n    x = 1\n    x := a\n    <read>\n    x\nplot(f(10))",
            "const",
        ),
        (
            "f(a) =>\n    x = 1\n    if a > 0\n        x := 2\n    <read>\n    x\nplot(f(10))",
            "const",
        ),
        (
            "g = 1\ng := 2\nf() =>\n    x = g\n    <read>\n    x\nplot(f())",
            "const",
        ),
        (
            "f(int a) =>\n    x = a\n    x := 2\n    <read>\n    x\nplot(f(10))",
            "series",
        ),
        (
            "f() =>\n    x = 1\n    if close > open\n        x := 2\n    <read>\n    x\nplot(f())",
            "series",
        ),
        (
            "f() =>\n    x = 1\n    for i = 0 to 2\n        x += 1\n    <read>\n    x\nplot(f())",
            "series",
        ),
    ] {
        assert_eq!(qualifier_of_x(body), expected, "{body}");
    }
}

/// A value whose type the checker does not work out still has its qualifier (TradingView refuses
/// each of these, measured 2026-12-28).
#[test]
fn a_value_of_an_unknown_type_keeps_its_qualifier() {
    let branches = "\n    1\nelse\n    2\n";
    for (body, expected) in [
        (
            format!("b = input.bool(true)\nx = if b{branches}"),
            "simple",
        ),
        (format!("x = if close > open{branches}"), "series"),
        ("x = for i = 0 to 2\n    i".to_owned(), "series"),
        (
            format!("x = if close > open{branches}y = x + 1\nx := y"),
            "series",
        ),
        (format!("x = if true{branches}x := bar_index"), "series"),
        (format!("x = if true{branches}x := 3"), "const"),
    ] {
        assert_eq!(qualifier_of_x(&body), expected, "{body}");
    }
}

/// What random scripts turned up (TradingView's compiler, measured 2026-12-28).
#[test]
fn history_na_and_inputs_shape_a_qualifier() {
    let mintick = "int(syminfo.mintick)";
    for (body, expected) in [
        // Reading a variable's history makes the variable `series` from there on.
        ("x = 1\ny = x[1]".to_owned(), "series"),
        ("x = 1\ny = x[0]".to_owned(), "series"),
        ("x = 1\nif false\n    y = x[1]".to_owned(), "series"),
        ("x = 1\n<read>\ny = x[1]".to_owned(), "const"),
        ("x = 1\ny = (x + 1)[1]".to_owned(), "series"),
        // Lines that only give `na` bring nothing, whatever decides them.
        ("x = 1\nx := if close > open\n    na".to_owned(), "const"),
        (
            "x = 1\nx := while barstate.islast\n    na".to_owned(),
            "const",
        ),
        // A scalar type over `na` alone is `simple`.
        ("int x = na".to_owned(), "simple"),
        ("int x = if true\n    na".to_owned(), "simple"),
        (
            "x = request.security(syminfo.tickerid, \"D\", 1)".to_owned(),
            "const",
        ),
        (
            "x = request.security(syminfo.tickerid, \"D\", input.int(1))".to_owned(),
            "series",
        ),
        // An integer division keeps its operands' qualifier, though its type is left open.
        ("x = bar_index / 2".to_owned(), "series"),
        ("x = 1\nx %= x / 2".to_owned(), "const"),
        // An `if` or `switch` value that an input leads stays `input`.
        (format!("x = if input.bool(true)\n    {mintick}"), "simple"),
    ] {
        // `input` reads as `simple` here: it cannot be written on a declaration.
        assert_eq!(qualifier_of_x(&body), expected, "{body}");
    }
}

#[test]
fn an_input_led_value_is_taken_where_an_input_is() {
    let value = "int(syminfo.mintick) > 0 ? plot.linestyle_solid : plot.linestyle_dashed";
    for (head, refused) in [("input.bool(true)", false), ("syminfo.mintick > 0", true)] {
        let source = format!("x = if {head}\n    s = {value}\n    s\nplot(close, linestyle = x)");
        let codes = diagnostic_codes(&source);
        assert_eq!(
            codes.contains(&"PINE3067".to_owned()),
            refused,
            "{source}: {codes:?}"
        );
    }
}

#[test]
fn an_assignment_cannot_pass_a_declared_qualifier() {
    for body in [
        "simple int x = 1\nx := bar_index",
        "simple int x = 1\nif close > open\n    x := 2",
        "simple int x = if close > open\n    2",
        "f(int a) =>\n    simple int y = a\n    y\nplot(f(1))",
    ] {
        assert_eq!(error_messages(body, "PINE3031").len(), 1, "{body}");
    }
    for body in [
        "simple int x = 1\nx := 2",
        "simple int x = 1\nif syminfo.mintick > 0\n    x := 2",
        "series int x = 1\nx := bar_index",
        "f(simple int a) =>\n    simple int y = a\n    y\nplot(f(1))",
    ] {
        assert!(error_messages(body, "PINE3031").is_empty(), "{body}");
    }
}

#[test]
fn a_typed_parameter_handed_to_a_call_may_be_simple() {
    // TradingView types `a` `simple` where the body passes it where only `simple` values fit.
    for body in [
        "simple int y = a\n    ta.ema(close, a)",
        "while close > open\n        simple int y = a\n        break\n    ta.ema(close, a)",
        "n = 10\n    if a > 0\n        n := 20\n    simple int y = a\n    ta.ema(close, n)",
        "n = 10\n    switch a\n        1 => n := 20\n    simple int y = a\n    ta.ema(close, n)",
        "b = math.abs(a) + 1\n    simple int y = a\n    ta.ema(close, b)",
        "simple int y = a\n    if close > open\n        ta.ema(close, a)",
    ] {
        let source = format!("f(int a) =>\n    {body}\nplot(f(1))");
        let found = error_messages(&source, "PINE3031");
        assert!(found.is_empty(), "{source}: {found:?}");
    }
    let source = "f(int a) =>\n    simple int y = a\n    ta.ema(close, 2) + y\nplot(f(1))";
    assert_eq!(error_messages(source, "PINE3031").len(), 1);
}

#[test]
fn a_script_function_is_no_series_for_what_it_is_given() {
    for body in [
        "f(a) => 1\nsimple int x = f(ta.sma(close, 3))",
        "f(float a) => 2\nx = 1\nx := f(ta.sma(close, 3))\nsimple int y = x",
        "type T\n    int i\nmethod f(T this, float a) => 1\nk = T.new(1)\nsimple int x = k.f(ta.sma(close, 3))",
        "x = chart.left_visible_bar_time\nsimple int y = x",
        "simple bool x = request.security(syminfo.tickerid, \"D\", true)",
    ] {
        let found = error_messages(body, "PINE3031");
        assert!(found.is_empty(), "{body}: {found:?}");
    }
}

#[test]
fn values_nested_in_values_are_checked_in_linear_time() {
    // Walking a block once more at every level would take hours here.
    let depth = 40;
    let mut body = String::new();
    for level in 0..depth {
        body += &format!(
            "{}v{level} = if input.bool(true)\n",
            "    ".repeat(level + 1)
        );
    }
    body += &format!("{}a\n", "    ".repeat(depth + 1));
    let source = format!("f(int a) =>\n{body}plot(f(1))");
    assert!(error_messages(&source, "PINE3078").is_empty());
}

#[test]
fn plot_linestyle_takes_a_reassigned_variable_that_stays_fixed() {
    let head = "x = plot.linestyle_solid\n";
    for (body, refused) in [
        ("x := plot.linestyle_dashed", false),
        ("if true\n    x := plot.linestyle_dashed", false),
        ("if input.bool(true)\n    x := plot.linestyle_dashed", false),
        (
            "if syminfo.mintick > 0\n    x := plot.linestyle_dashed",
            true,
        ),
    ] {
        let source = format!("{head}{body}\nplot(close, linestyle = x)");
        let codes = diagnostic_codes(&source);
        assert_eq!(
            codes.contains(&"PINE3067".to_owned()),
            refused,
            "{source}: {codes:?}"
        );
    }
}

#[test]
fn array_from_cannot_be_given_a_collection() {
    for body in [
        "a = array.from(array.from(1))",
        "a = array.new_float(1, 1.0)\nb = array.from(a)",
        "b = array.from(map.new<string, int>())",
        "f(array<float> a) => array.from(a)",
    ] {
        assert_eq!(error_messages(body, "CE10123").len(), 1, "{body}");
    }
    assert!(error_messages("a = array.from(1.0, close)", "CE10123").is_empty());
}

#[test]
fn a_decimal_offset_reads_a_history_of_a_call_like_a_whole_one() {
    for offset in ["1", "1.0", "1.5"] {
        let session = run(
            &format!("c = bar_index % 2 == 1\nx = c ? ta.sma(close[{offset}], 2)[1] : -1.0"),
            6,
        );
        assert_eq!(value(&session, "x"), RuntimeValue::Float(103.5), "{offset}");
    }
}

#[test]
fn an_offset_a_whole_bar_or_more_into_the_future_stops_the_script() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nplot(close[-1.5])",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(1)) else {
        panic!("a negative offset fails");
    };
    assert!(format!("{error:?}").contains("PINE4006"), "{error:?}");
}

#[test]
fn a_reserved_word_cannot_be_an_import_alias() {
    struct Lib;
    impl compiler::LibraryResolver for Lib {
        fn source_for_library(&self, _path: &str) -> Option<String> {
            Some("//@version=6\nlibrary(\"L\")\nexport f(float y) =>\n    y\n".to_owned())
        }
    }
    for import in ["user/L/1 as range", "user/L/1 as text", "user/range/1"] {
        let source = format!("//@version=6\nindicator(\"T\")\nimport {import}\nplot(close)");
        let program = compiler::compile(&source, Limits::default(), &Lib);
        let codes: Vec<&str> = program
            .diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect();
        assert_eq!(codes, ["CE10150"], "{import}");
    }
}

#[test]
fn reserved_words_stay_usable_where_they_are_not_declared_names() {
    // A named argument, the `text.*` namespace, `ta.range`.
    let body = "t = label.new(bar_index, close, text = \"x\", textcolor = color.white, textalign = text.align_left)\n\
                plot(ta.range(close, 3))";
    assert!(
        error_messages(body, "CE10150").is_empty(),
        "{:?}",
        error_messages(body, "CE10150")
    );
}

#[test]
fn a_plot_offset_shifts_the_values_and_keeps_those_past_the_last_bar() {
    let source =
        "//@version=6\nindicator(\"T\")\nplot(close, offset = 2)\nplot(close, offset = -1)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let warnings: Vec<_> = program
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Ok(result) = session.evaluate(&bars(4)) else {
        panic!("the script runs");
    };
    let output = result.output;
    // close is 101, 102, 103, 104. Two bars later: the first two bars are empty, the last two hold
    // 101 and 102, and 103 and 104 stand past the last bar.
    assert_eq!(
        output.plots[0].values,
        [None, None, Some(101.0), Some(102.0)]
    );
    // One bar earlier: bar 0's value is gone, the rest move left.
    assert_eq!(output.plots[0].ahead.values, [Some(103.0), Some(104.0)]);
    assert_eq!(
        output.plots[1].values,
        [Some(102.0), Some(103.0), Some(104.0), None]
    );
    assert!(output.plots[1].ahead.values.is_empty());
}

#[test]
fn show_last_counts_the_bars_the_script_ran_on_before_offset_moves_them() {
    // As on TradingView: the last two bars' colours, wherever `offset` then puts them.
    let session = run(
        "bgcolor(color.red, offset = -3, show_last = 2)\n\
         bgcolor(color.red, offset = 2, show_last = 2)",
        6,
    );
    let shown = |colors: &[Option<u32>]| colors.iter().map(Option::is_some).collect::<Vec<_>>();
    let backgrounds = session.output().backgrounds;
    assert_eq!(
        shown(&backgrounds[0].colors),
        [false, true, true, false, false, false]
    );
    assert_eq!(shown(&backgrounds[1].colors), [false; 6]);
    assert_eq!(shown(&backgrounds[1].ahead), [true, true]);
}

#[test]
fn a_fill_is_coloured_as_far_as_its_shifted_plots_reach() {
    // The fill's colours move by the smaller of the two offsets, as measured on TradingView.
    let session = run(
        "a = plot(close, offset = 3)\n\
         b = plot(open, offset = 1)\n\
         fill(a, b, color = bar_index == 3 ? color.red : color.blue)",
        4,
    );
    let fill = &session.output().fills[0];
    assert_eq!(fill.colors[0], None);
    assert_eq!(fill.ahead.colors.len(), 1);
    assert_ne!(fill.ahead.colors[0], fill.colors[3]);
}

#[test]
fn a_variable_may_have_the_name_of_a_function() {
    let session = run(
        "twice(x) =>\n    x * 2\n\
         twice = twice(close)\n\
         plain = twice + 1",
        2,
    );
    assert_eq!(value(&session, "twice"), RuntimeValue::Float(2.0 * 102.0));
    assert_eq!(
        value(&session, "plain"),
        RuntimeValue::Float(2.0 * 102.0 + 1.0)
    );
    let codes = diagnostic_codes("f(float a) =>\n    a\nf(float b) =>\n    b\nplot(f(1.0))");
    assert!(codes.contains(&"PINE3024".to_owned()), "{codes:?}");
}

#[test]
fn every_builtin_variable_the_catalog_lists_can_be_read() {
    let mut unreadable = Vec::new();
    for name in crate::compiler::symbol_catalog::VARIABLES {
        let source = format!("//@version=6\nindicator(\"T\")\nvalue = {name}\nplot(close)");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        if let Err(crate::runtime::session::RunError::Script(diagnostic)) =
            session.evaluate(&bars(3))
            && diagnostic.code == "PINE4008"
        {
            unreadable.push(*name);
        }
    }
    assert!(unreadable.is_empty(), "{unreadable:?}");
}

#[test]
fn a_function_local_keeps_a_history_per_call_site() {
    let session = run(
        "step() =>\n    v = bar_index * 2\n    v[1]\n\
         grow(float src) =>\n    var total = 0.0\n    total += src\n    total\n\
         edge(int period) =>\n    stamp = time(\"60\")\n    not na(stamp[1]) and stamp != stamp[1]\n\
         reads_chart() =>\n    close[1] + high[2]\n\
         a = step()\n\
         b = grow(1.0)\n\
         c = grow(10.0)\n\
         d = reads_chart()",
        5,
    );
    // v[1] is the value the previous bar's call left: bar_index 3 * 2 on the last bar (index 4).
    assert_eq!(value(&session, "a"), RuntimeValue::Int(6));
    // Each call site accumulates on its own: 1 + 1 + 1 + 1 + 1 and 10 * 5.
    assert_eq!(value(&session, "b"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "c"), RuntimeValue::Float(50.0));
    // A series that is not the function's own is still the chart's: close[1] = 104, high[2] = 104.
    assert_eq!(value(&session, "d"), RuntimeValue::Float(104.0 + 104.0));
}

#[test]
fn floats_within_a_ten_billionth_are_equal_and_ordering_agrees() {
    // `zero` is a series, so the comparisons run on the interpreter; the `folded_*` ones are
    // literals and are folded at compile time. Both must give what TradingView gives.
    let session = run(
        "zero = bar_index * 0.0\n\
         eq = zero + 0.1 + 0.2 == 0.3\n\
         ne = zero + 0.1 + 0.2 != 0.3\n\
         tiny = zero + 0.0000000001 == 0.0\n\
         gt = zero + 1.0 + 0.0000000004 > 1.0\n\
         ge = 1.0 >= zero + 1.0 + 0.0000000004\n\
         le = zero + 1.0 + 0.0000000004 <= 1.0\n\
         far = zero + 1.0 + 0.0000000006 == 1.0\n\
         edge = zero == zero + 0.0000000001\n\
         beyond = zero == zero + 0.000000000101\n\
         not_less = zero + 0.0000000001 < zero + 0.0000000002\n\
         not_greater = zero + 0.1 + 0.2 > 0.3\n\
         infinite_ne = zero + math.pow(10.0, 400.0) != 1.0\n\
         infinite = zero + math.pow(10.0, 400.0) == math.pow(10.0, 400.0)\n\
         infinite_le = zero + math.pow(10.0, 400.0) <= math.pow(10.0, 400.0)\n\
         infinite_ge = zero + math.pow(10.0, 400.0) >= math.pow(10.0, 400.0)\n\
         folded_eq = 0.1 + 0.2 == 0.3\n\
         folded_ne = 0.1 + 0.2 != 0.3\n\
         folded_gt = 1.0 + 0.0000000004 > 1.0\n\
         picked = switch zero + 0.1 + 0.2\n    0.3 => 1\n    => 0",
        2,
    );
    for (name, expected) in [
        ("eq", true),
        ("ne", false),
        ("tiny", true),
        ("gt", true),
        ("ge", false),
        ("le", false),
        ("far", false),
        ("edge", true),
        ("beyond", false),
        ("not_less", false),
        ("not_greater", false),
        ("infinite_ne", false),
        ("infinite", false),
        ("infinite_le", false),
        ("infinite_ge", false),
        ("folded_eq", true),
        ("folded_ne", false),
        ("folded_gt", true),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::Bool(expected),
            "{name}"
        );
    }
    assert_eq!(value(&session, "picked"), RuntimeValue::Int(1));
}

/// TradingView, same bars (probes P09 S5, P10 A, P11 S3): a quotient with a zero divisor is an IEEE
/// infinity in arithmetic and ordering, and na to `na()`, `nz()`, `bool()`, `str.tostring()` and `==`.
#[test]
fn a_zero_divisor_quotient_is_an_infinity_to_arithmetic_and_na_to_the_na_functions() {
    // `zero` is a series, so nothing is folded at compile time.
    let session = run(
        "zero = close - close\n\
         x = close / zero\n\
         a1 = na(x)\n\
         a1text = str.tostring(x)\n\
         a2 = 1 / x\n\
         a2na = na(1 / x)\n\
         a3 = 1 / (-close / zero)\n\
         a3na = na(1 / (-close / zero))\n\
         a4gt = x > 1e300\n\
         a4eq = x == x\n\
         a4bool = bool(x)\n\
         a5nz = nz(x, 7)\n\
         a5max = math.max(x, 5)\n\
         a5sub = x - x\n\
         a5subna = na(x - x)\n\
         a5subtext = str.tostring(x - x)\n\
         a6 = zero / zero\n\
         a6na = na(zero / zero)\n\
         a6text = str.tostring(zero / zero)\n\
         a6inv = na(1 / (zero / zero))\n\
         down = zero\n\
         up = 3.0\n\
         rsi = 100 - 100 / (1 + up / down)\n\
         s3 = math.max(x, 5)\n\
         s3na = na(math.max(x, 5))\n\
         s3inv = 1 / math.max(x, 5)\n\
         s3invna = na(1 / math.max(x, 5))",
        3,
    );
    let expected = [
        ("x", RuntimeValue::Float(f64::INFINITY)),
        ("a1", RuntimeValue::Bool(true)),
        ("a1text", RuntimeValue::String("NaN".into())),
        ("a2", RuntimeValue::Float(0.0)),
        ("a2na", RuntimeValue::Bool(false)),
        ("a3", RuntimeValue::Float(0.0)),
        ("a3na", RuntimeValue::Bool(false)),
        ("a4gt", RuntimeValue::Bool(true)),
        ("a4eq", RuntimeValue::Bool(false)),
        ("a4bool", RuntimeValue::Bool(false)),
        ("a5nz", RuntimeValue::Int(7)),
        ("a5max", RuntimeValue::Float(f64::INFINITY)),
        ("a5sub", RuntimeValue::Na),
        ("a5subna", RuntimeValue::Bool(true)),
        ("a5subtext", RuntimeValue::String("NaN".into())),
        ("a6", RuntimeValue::Na),
        ("a6na", RuntimeValue::Bool(true)),
        ("a6text", RuntimeValue::String("NaN".into())),
        ("a6inv", RuntimeValue::Bool(true)),
        ("rsi", RuntimeValue::Float(100.0)),
        ("s3", RuntimeValue::Float(f64::INFINITY)),
        ("s3na", RuntimeValue::Bool(true)),
        ("s3inv", RuntimeValue::Float(0.0)),
        ("s3invna", RuntimeValue::Bool(false)),
    ];
    for (name, want) in expected {
        assert_eq!(value(&session, name), want, "{name}");
    }
}

/// TradingView (probes V7 U1 and P18, BTCUSDT 4h; the variable and call rows 2026-12-01): a divisor
/// that folds to zero does not compile ("Division by zero", CE10224), whatever the dividend and in
/// `/=` too, also when the zero comes through variables set in straight-line code or `math.abs` /
/// `int` of a constant; `%`, a zero that depends on a branch, an input or a call's argument, and
/// a divisor that is zero only at run time do.
#[test]
fn a_constant_zero_divisor_is_a_compile_error() {
    let errors = |body: &str| -> Vec<String> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        compiler::compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .iter()
            .filter(|d| d.code == "CE10224")
            .map(|d| d.message.clone())
            .collect()
    };
    for body in [
        "plot(1 / 0)",
        "float k = 1.0 / 0.0\nplot(k)",
        "plot(close / 0)",
        "plot(close / 0.0)",
        "plot(close / -0.0)",
        "f(x) => x / 0\nplot(f(close))",
        "if close > 0\n    plot(close / 0)",
        "plot(close / (1 - 1))",
        "plot(close / (true ? 0 : 1))",
        "x = close\nx /= 0\nplot(x)",
        "x = close\nif close > 0\n    x /= 0.0\nplot(x)",
        "type P\n    float v = 1.0\np = P.new()\np.v /= 0\nplot(p.v)",
        "z = 0\nplot(close / z)",
        "const int z = 0\nplot(close / z)",
        "float z = 0.0\nplot(close / z)",
        "var z = 0\nplot(close / z)",
        "z = 0\ny = z * 5\nplot(close / y)",
        "z = 1\nz := 0\nplot(close / z)",
        "z = 0\nx = close\nx /= z",
        "plot(close / math.abs(0))",
        "plot(close / int(0.5))",
        "plot(close / math.abs(-0.0))",
        "plot(close / int(-0.5))",
        "z = 5\nz -= 5\nplot(close / z)",
        "z = 0\nplot(close / math.abs(z))",
        "z = 0\ny = close / z\nplot(y)",
        // Explicit qualifiers and a later reassignment do not stop it (2026-12-20).
        "series float z = 0\nplot(close / z)",
        "simple int z = 0\nplot(close / z)",
        "z = 0\nplot(close / z)\nz := 1\nplot(z)",
        "z = 0\nif close / z > 0\n    z = 1\nplot(close)",
        // A condition that certainly runs the division.
        "z = 0\nplot(true ? close / z : close)",
        "z = 0\nplot(z == 0 ? close / z : close)",
        "z = 0\ny = z != 0 ? close : close / z\nplot(y)",
        "z = 0\nb = close / z > 1 and close > 0\nplot(b ? 1 : 0)",
        // A literal zero is refused wherever it stands.
        "plot(false ? close / 0 : close)",
        "z = 0\nplot(z != 0 ? close / 0 : close)",
    ] {
        assert_eq!(errors(body), vec!["Division by zero".to_string()], "{body}");
    }
    for body in [
        "plot(close % 0)",
        "x = close\nx %= 0\nplot(x)",
        "f(d) => close / d\nplot(f(0))",
        "z = input.int(0, \"z\")\nplot(close / z)",
        "x = close\nx /= 2\nplot(x)",
        "plot(close / (close - close))",
        "var float z = 0.0\nif bar_index > 5\n    z := 1.0\nplot(close / z)",
        "plot(close / 2)",
        "plot(0 / close)",
        // A reassignment inside a branch makes the name unknown, wherever it is read from.
        "z = 0\nif close > 0\n    z := 1\nplot(close / z)",
        "z = 1\nif close > 0\n    z := 0\nplot(close / z)",
        "z = 0\nplot(close / z)\nif close > 0\n    z := 1\nplot(z)",
        "z = 0\nwhile z < 3\n    z += 1\nplot(close / z)",
        "z = 0\nfor i = 0 to 3\n    z := i\nplot(close / z)",
        // A variable that keeps its value between bars, once it can change.
        "var z = 0\nz := 1\nplot(close / z)",
        "varip z = 0\nplot(close / z)",
        // Not measured on TradingView: the names of a block, a function, a tuple or a field.
        "z = 0\nif close > 0\n    plot(close / z)",
        "z = 0\nf() => close / z\nplot(f())",
        "[z, w] = [0, 1]\nplot(close / z)",
        "type P\n    float v = 0.0\np = P.new()\nplot(close / p.v)",
        "z = 0\nz := close\nplot(close / z)",
        "z = 0\nz += close\nplot(close / z)",
        "plot(close / math.abs(close))",
        "plot(close / int(close))",
        "plot(close / int(1.5))",
        "plot(close / math.floor(0.5))",
        // A constant condition rules the division out (TradingView, 2026-12-20).
        "z = 0\ny = z != 0 ? close / z : 0.0\nplot(y)",
        "z = 0\nplot(z == 0 ? close : close / z)",
        "z = 0\nb = z != 0 and close / z > 1\nplot(b ? 1 : 0)",
        "z = 0\nb = z == 0 or close / z > 1\nplot(b ? 1 : 0)",
        "z = 0\nb = close > 0 and z != 0 and close / z > 1\nplot(b ? 1 : 0)",
        "z = 0\nplot(z != 0 ? close > 0 ? close / z : 1 : close)",
        "z = 0\nok = z != 0\nplot(ok ? close / z : close)",
        "z = 0\nplot(math.floor(z) != 0 ? close / z : close)",
        "plot(false ? close / math.abs(0) : close)",
        "x = close\nif false\n    x := close / math.abs(0)\nplot(x)",
        // Not certain to run, so left to the run although TradingView refuses some of these.
        "z = 0\nplot(close > 0 ? close / z : 0.0)",
        "z = 0\nswitch\n    z == 0 => 1\n    close / z > 1 => 2\nplot(close)",
    ] {
        assert!(errors(body).is_empty(), "{body}");
    }
}

#[test]
fn a_not_a_number_result_is_na_everywhere() {
    let session = run(
        "zero = close - close\n\
         root = math.sqrt(zero - 1)\n\
         rootna = na(math.sqrt(zero - 1))\n\
         rooted = nz(math.sqrt(zero - 1), 7)\n\
         power = na(math.pow(zero - 8, 0.5))\n\
         logzero = math.log(zero)\n\
         logna = na(math.log(zero))\n\
         logpositive = math.log(zero) < -1e300\n\
         fixed = fixnan(close / zero)",
        3,
    );
    assert_eq!(value(&session, "root"), RuntimeValue::Na);
    assert_eq!(value(&session, "rootna"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "rooted"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "power"), RuntimeValue::Bool(true));
    assert_eq!(
        value(&session, "logzero"),
        RuntimeValue::Float(f64::NEG_INFINITY)
    );
    assert_eq!(value(&session, "logna"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "logpositive"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "fixed"), RuntimeValue::Na);
}

#[test]
fn builtins_that_take_numbers_see_an_infinity_as_na_but_the_math_functions() {
    let session = run(
        "zero = close - close\n\
         x = close / zero\n\
         mean = ta.sma(x, 2)\n\
         floor = math.floor(x)\n\
         whole = int(x)\n\
         kept = float(x)\n\
         shifted = x[1]",
        4,
    );
    assert_eq!(value(&session, "mean"), RuntimeValue::Na);
    assert_eq!(
        value(&session, "floor"),
        RuntimeValue::Float(f64::INFINITY),
        "math.floor keeps an infinity (probe V7 U5a)"
    );
    assert_eq!(value(&session, "whole"), RuntimeValue::Na);
    assert_eq!(value(&session, "kept"), RuntimeValue::Float(f64::INFINITY));
    assert_eq!(
        value(&session, "shifted"),
        RuntimeValue::Float(f64::INFINITY),
        "a history keeps the value"
    );
}

#[test]
fn an_infinite_series_reaches_no_output_as_a_non_finite_number() {
    // The chart renderer does not check what it draws: nothing non-finite may leave the run.
    let session = run(
        "zero = close - close\n\
         x = close / zero\n\
         huge = math.pow(10.0, 400.0)\n\
         plot(x, \"x\")\n\
         plot(huge, \"huge\")\n\
         plot(close, \"base\", histbase = x)\n\
         hline(huge)\n\
         plotshape(x)\n\
         plotarrow(huge)\n\
         plotcandle(open, x, low, close)\n\
         fill(plot(x), plot(close))\n\
         line.new(bar_index, x, bar_index + 1, huge)\n\
         label.new(bar_index, x)\n\
         box.new(bar_index, x, bar_index + 1, -x)",
        3,
    );
    let output = session.output();
    let finite = |values: &[Option<f64>]| values.iter().flatten().all(|v| v.is_finite());
    assert!(!output.plots.is_empty());
    for plot in &output.plots {
        assert!(finite(&plot.values), "plot {:?}", plot.title);
        assert!(plot.hist_base.is_finite());
    }
    assert!(output.hlines.iter().all(|line| line.value.is_finite()));
    for marker in &output.markers {
        assert!(finite(&marker.prices));
        assert!(marker.values.iter().all(|shown| !shown));
    }
    for arrow in &output.arrows {
        assert!(finite(&arrow.values));
    }
    for bar in output.candles.iter().flat_map(|c| c.bars.iter().flatten()) {
        assert!(
            [bar.open, bar.high, bar.low, bar.close]
                .iter()
                .all(|v| v.is_finite())
        );
    }
    // A drawing's missing price is NaN (the renderer tests `price_is_known`); an infinity is not.
    assert!(!output.lines.is_empty() && !output.labels.is_empty() && !output.boxes.is_empty());
    assert!(
        output
            .lines
            .iter()
            .all(|l| !l.y1.is_infinite() && !l.y2.is_infinite())
    );
    assert!(output.labels.iter().all(|l| !l.y.is_infinite()));
    assert!(
        output
            .boxes
            .iter()
            .all(|b| !b.top.is_infinite() && !b.bottom.is_infinite())
    );
}

#[test]
fn a_loop_bound_that_is_not_finite_runs_no_iterations() {
    // A loop up to an infinity must not hang; it is treated as na, as before.
    let session = run(
        "zero = close - close\n\
         var up = 0\n\
         var down = 0\n\
         var from = 0\n\
         for i = 0 to math.pow(10.0, 400.0)\n\
         \x20   up += 1\n\
         for i = 0 to 1 / zero\n\
         \x20   up += 1\n\
         for i = 0 to -1 / zero\n\
         \x20   down += 1\n\
         for i = 1 / zero to 5\n\
         \x20   from += 1\n\
         bounded = 0\n\
         for i = 0 to 3\n\
         \x20   bounded += 1",
        2,
    );
    assert_eq!(value(&session, "up"), RuntimeValue::Int(0));
    assert_eq!(value(&session, "down"), RuntimeValue::Int(0));
    assert_eq!(value(&session, "from"), RuntimeValue::Int(0));
    assert_eq!(value(&session, "bounded"), RuntimeValue::Int(4));
}

#[test]
fn the_history_of_a_local_in_a_block_carries_over_the_bars_the_block_did_not_run() {
    // `u` is set on even bars only. `u[1]` is its last committed value as of the bar before: on
    // bar 2 that is the value bar 0 left (bar 1 did not run the block), not `na`.
    let session = run(
        "f() =>\n    out = -1.0\n    if bar_index % 2 == 0\n        u = bar_index * 10.0\n        out := nz(u[1], -5.0)\n    out\n\
         r = f()",
        5,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(20.0));
    let first = run(
        "f() =>\n    out = -1.0\n    if bar_index % 2 == 0\n        u = bar_index * 10.0\n        out := nz(u[1], -5.0)\n    out\n\
         r = f()",
        1,
    );
    assert_eq!(
        value(&first, "r"),
        RuntimeValue::Float(-5.0),
        "no earlier value on the first bar"
    );
}

// MARK: `for [x, y] in` and names of outer variables
//
// Values measured on TradingView (2026-11-28). A name of a `for [x, y] in` reads the outer variable
// when the nearest `=` declaration or loop variable of that name, parameters aside, is an `=`
// declaration; the loop's own value otherwise.

fn assert_values(session: &Session, expected: &[(&str, f64)]) {
    for (name, number) in expected {
        let found = value(session, name).number();
        assert_eq!(found, Some(*number), "{name}");
    }
}

#[test]
fn a_pair_loop_name_of_a_declared_variable_reads_that_variable() {
    let session = run(
        "k = 7.0\nn = 8.0\na = 0.0\nfor [k, n] in array.from(1.0, 2.0)\n    a += k * 100 + n\n\
         key = \"G\"\nval = 9.0\nsk = \"\"\nb = 0.0\nm = map.new<string, float>()\nm.put(\"x\", 1.0)\nm.put(\"y\", 2.0)\n\
         for [key, val] in m\n    sk += key\n    b += val\n\
         q = 3.0\nfd() =>\n    s = 0.0\n    for [i, q] in array.from(1.0, 2.0)\n        s += i * 100 + q\n    s\nd = fd()\n\
         fe() =>\n    w = 50.0\n    s = 0.0\n    for [i, w] in array.from(1.0, 2.0)\n        s += w\n    s * 1000 + w\ne = fe()\n\
         g = 0.0\nif bar_index >= 0\n    y = 60.0\n    if bar_index >= 0\n        for [i, y] in array.from(1.0, 2.0)\n            g += y\n\
         var v = 4.0\nf = 0.0\nfor [i, v] in array.from(1.0, 2.0)\n    f += v\n\
         pr() =>\n    [3.0, 4.0]\n[t1, t2] = pr()\nh = 0.0\nfor [t1, t2] in array.from(1.0, 2.0)\n    h += t1 * 100 + t2\n\
         l = 0.0\nfor c = 0 to 0\n    z = 50.0\n    for [i, z] in array.from(1.0, 2.0)\n        l += z\n\
         n2 = 3.0\nvv = 0.0\nfor [n2, w2] in array.from(10.0, 20.0)\n    vv += n2 * 1000 + w2\n\
         after = k + val",
        2,
    );
    assert_values(
        &session,
        &[
            ("a", 1416.0),
            ("b", 18.0),
            ("d", 106.0),
            ("e", 100_050.0),
            ("g", 120.0),
            ("f", 8.0),
            ("h", 608.0),
            ("l", 100.0),
            ("vv", 6030.0),
            // The loop wrote nothing into the variables it read.
            ("after", 16.0),
        ],
    );
    assert_eq!(value(&session, "sk"), RuntimeValue::String("GG".into()));
}

#[test]
fn a_pair_loop_name_reads_the_loops_value_where_no_declared_variable_is_nearest() {
    let session = run(
        "ff(float z) =>\n    s = 0.0\n    for [i, z] in array.from(1.0, 2.0)\n        s += z\n    s\nf = ff(40.0)\n\
         b = 0.0\nfor [i, close] in array.from(1.0, 2.0)\n    b += close\n\
         early() =>\n    s = 0.0\n    for [i, late] in array.from(1.0, 2.0)\n        s += late\n    s\n\
         r = 0.0\nfor [i, later] in array.from(1.0, 2.0)\n    r += later\nlate = 500.0\nlater = 900.0\nt = early()\n\
         j = 700.0\nc = 0.0\nfor j = 5 to 5\n    for [i, j] in array.from(1.0, 2.0)\n        c += j\n\
         x = 900.0\nd = 0.0\nfor x in array.from(30.0)\n    for [i, x] in array.from(1.0, 2.0)\n        d += x\n\
         n = 8.0\nh = 0.0\nfor n in array.from(1.0, 2.0)\n    h += n",
        2,
    );
    assert_values(
        &session,
        &[
            ("f", 3.0),
            ("b", 3.0),
            ("r", 3.0),
            ("t", 3.0),
            ("c", 3.0),
            ("d", 3.0),
            ("h", 3.0),
        ],
    );
}

#[test]
fn a_global_wins_over_a_parameter_for_a_pair_loop_name() {
    let session = run(
        "p = 500.0\nfa(float p) =>\n    s = 0.0\n    for [i, p] in array.from(1.0, 2.0)\n        s += p\n    s\na = fa(40.0)",
        2,
    );
    assert_values(&session, &[("a", 1000.0)]);
}

#[test]
fn a_pair_loop_name_reads_the_outer_variable_whatever_type_the_loop_holds() {
    // TradingView: "G;G;", "5;5;", "2.5;2.5;" and "true;".
    let session = run(
        "name = \"G\"\na = \"\"\nfor [i, name] in array.from(1.0, 2.0)\n    a += str.tostring(name) + \";\"\n\
         v = 5.0\nb = \"\"\nfor [i, v] in array.from(\"x\", \"y\")\n    b += str.tostring(v) + \";\"\n\
         g = 2.5\nc = \"\"\nfor [i, g] in array.from(1, 2)\n    c += str.tostring(g) + \";\"\n\
         flag = true\nd = \"\"\nfor [i, flag] in array.from(7.0)\n    d += str.tostring(flag) + \";\"",
        2,
    );
    for (name, text) in [("a", "G;G;"), ("c", "2.5;2.5;"), ("d", "true;")] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
    assert_eq!(value(&session, "b"), RuntimeValue::String("5;5;".into()));
}

#[test]
fn a_pair_loop_name_is_type_checked_as_the_variable_it_reads() {
    // TradingView refuses these at compile time: the name is the outer variable, whose type cannot
    // do what the loop's element type could.
    for body in [
        "name = \"G\"\nx = 100.0\nfor [i, name] in array.from(1.0)\n    x += name * 2",
        "name = \"G\"\ns = 0.0\nfor [i, name] in array.from(1.0)\n    s += name",
        "f() =>\n    label = \"G\"\n    s = 0.0\n    for [i, label] in array.from(1.0)\n        s := s - label\n    s\nplot(f())",
        "p = \"G\"\nf(float p) =>\n    s = 0.0\n    for [i, p] in array.from(1.0)\n        s := s - p\n    s\nplot(f(1.0))",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(!program.is_valid(), "{body}");
    }
    // The outer variable's own members are there.
    let session = run(
        "lv = array.from(9.0, 8.0, 7.0)\nc = 0\nfor [i, lv] in array.from(1.0)\n    c += lv.size()",
        2,
    );
    assert_eq!(value(&session, "c"), RuntimeValue::Int(3));
}

#[test]
fn a_for_in_variable_cannot_be_assigned() {
    // TradingView: CE10174 "Variable cannot be mutable".
    for body in [
        "s = 0.0\nfor v in array.from(1.0)\n    v := 2.0\n    s += v",
        "s = 0.0\nfor [i, v] in array.from(1.0)\n    v += 2.0\n    s += v",
        "g = 5.0\nfor [i, g] in array.from(1.0)\n    g += 1.0",
        "s = 0.0\nfor [i, v] in array.from(1.0)\n    if true\n        i := 3",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(
            program
                .diagnostics
                .iter()
                .any(|d| d.message.contains("cannot be mutable")),
            "{body}: {:?}",
            program.diagnostics
        );
    }
    // A variable a block declares under the loop variable's name is its own.
    run(
        "s = 0.0\nfor v in array.from(1.0)\n    if true\n        v = 2.0\n        v := 3.0\n        s += v",
        1,
    );
}

// MARK: Locals that share a name with something else (`syntax::rename`)

#[test]
fn a_function_locals_history_is_its_own_when_a_global_has_the_name() {
    // The `u[1]` of the local is the local's last value (bar 2's 20.0), never the global's -99.0.
    let session = run(
        "u = -99.0\nf() =>\n    out = -1.0\n    if bar_index % 2 == 0\n        u = bar_index * 10.0\n        out := nz(u[1], -5.0)\n    out\n\
         r = f()",
        5,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(20.0));
    assert_eq!(value(&session, "u"), RuntimeValue::Float(-99.0));
}

#[test]
fn sibling_blocks_with_a_name_in_common_keep_a_history_each() {
    // Block 1 runs on even bars, block 2 on odd ones (`a` and `b` start every bar at 0). Block 1's
    // `x[1]` on bar 2 is what it left on bar 0 (101.0); block 2's on bar 3, what it left on bar 1
    // (1010.0).
    let body = "a = 0.0\nb = 0.0\n\
                if bar_index % 2 == 0\n    x = close\n    a := nz(x[1], -1.0)\n\
                if bar_index % 2 == 1\n    x = open * 10\n    b := nz(x[1], -1.0)";
    assert_eq!(value(&run(body, 3), "a"), RuntimeValue::Float(101.0));
    assert_eq!(value(&run(body, 4), "b"), RuntimeValue::Float(1010.0));
}

#[test]
fn a_block_locals_history_is_not_the_globals_of_the_same_name() {
    // On bar 4 the block local is 11.0 and was 10.0 on bar 3; the global is the close.
    let session = run(
        "x = close\nr = 0.0\nif bar_index > 1\n    x = 7.0 + bar_index\n    r := nz(x[1], -1.0)",
        5,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(10.0));
    assert_eq!(value(&session, "x"), RuntimeValue::Float(105.0));
}

#[test]
fn another_variable_of_the_name_does_not_keep_a_call_off_the_bars_its_branch_skips() {
    // The first arm reads the global `a`, the second declares an `a` of its own. The `[1]` of the
    // call is the value it has on every bar: bar 3's close on bar 4, not bar 2's, the last bar
    // that arm ran on.
    let session = run(
        "a = close\n\
         r = switch\n    bar_index % 2 == 0 =>\n        math.abs(a)[1]\n    =>\n        a = 0.0\n        a",
        5,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(104.0));
}

#[test]
fn a_function_called_from_a_block_that_hides_a_global_reads_the_global() {
    let session = run(
        "x = 5.0\nf() =>\n    x * 2\nr = 0.0\nif close > 0\n    x = 1.0\n    r := f() + x",
        3,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(11.0));
}

#[test]
fn a_parameter_named_like_a_global_is_its_own_in_a_nested_call() {
    let session = run(
        "x = 3.0\nf(x) =>\n    x + 1\ng(y) =>\n    f(y * 2) + x\nr = g(1.0)",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(6.0));
}

#[test]
fn a_named_argument_finds_a_parameter_that_was_renamed() {
    let session = run(
        "len = 10\nf(len, shift) =>\n    len * 10 + shift\nr = f(shift = 2, len = 5)",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Int(52));
    assert_eq!(value(&session, "len"), RuntimeValue::Int(10));
}

#[test]
fn a_var_in_a_functions_block_initializes_the_first_time_the_block_runs() {
    // Measured on TradingView: the calls before the block first runs leave the variable
    // undeclared, so the declaration still initializes it then. `var` and `varip` count on the
    // odd bars (1, 3, 5); the array is made on bar 3 and holds that bar's value.
    let session = run(
        "f() =>\n    r = 0.0\n    if bar_index % 2 == 1\n        var float d = 6.0\n        d += 1\n        r := d\n    r\n\
         g() =>\n    r = 0.0\n    if bar_index % 2 == 1\n        varip float d = 6.0\n        d += 1\n        r := d\n    r\n\
         h() =>\n    r = 0.0\n    if bar_index >= 3\n        var array<float> a = array.from(bar_index * 100.0)\n        r := a.get(0)\n    r\n\
         x = f()\ny = g()\nz = h()",
        6,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Float(9.0));
    assert_eq!(value(&session, "y"), RuntimeValue::Float(9.0));
    assert_eq!(value(&session, "z"), RuntimeValue::Float(300.0));
}

#[test]
fn each_call_site_initializes_a_blocks_var_on_its_own_first_run() {
    let session = run(
        "f(bool on) =>\n    r = -1\n    if on\n        var int n = bar_index\n        r := n\n    r\n\
         late = f(bar_index >= 4)\nearly = f(bar_index >= 2)",
        6,
    );
    assert_eq!(value(&session, "late"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "early"), RuntimeValue::Int(2));
}

#[test]
fn a_library_functions_and_a_methods_late_block_initialize_their_var() {
    struct Lib;
    impl compiler::LibraryResolver for Lib {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Late/1").then(|| {
                "//@version=6\nlibrary(\"Late\")\nexport first() =>\n    r = -1\n    if bar_index >= 2\n        var int n = bar_index\n        r := n\n    r\n"
                    .to_owned()
            })
        }
    }
    let source = "//@version=6\nindicator(\"T\")\nimport user/Late/1 as late\n\
        method since(int from) =>\n    r = -1\n    if bar_index >= from\n        var int n = bar_index\n        r := n\n    r\n\
        start = 3\na = late.first()\nb = start.since()\n";
    let program = compiler::compile(source, Limits::default(), &Lib);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(6)).expect("runs");
    assert_eq!(value(&session, "a"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "b"), RuntimeValue::Int(3));
}

#[test]
fn a_var_in_a_block_named_like_a_global_is_not_the_global() {
    let session = run(
        "var g = 0.0\nif close > 0\n    var g = 10.0\n    g += 1\nafter = g",
        4,
    );
    assert_eq!(value(&session, "after"), RuntimeValue::Float(0.0));
}

#[test]
fn a_loop_counter_named_like_a_global_leaves_the_global_alone() {
    let session = run(
        "i = 100\ntotal = 0\nfor i = 0 to 3\n    total += i\nafter = i",
        2,
    );
    assert_eq!(value(&session, "total"), RuntimeValue::Int(6));
    assert_eq!(value(&session, "after"), RuntimeValue::Int(100));
}

#[test]
fn a_library_local_is_not_the_scripts_global_of_the_same_name() {
    struct Lib;
    impl compiler::LibraryResolver for Lib {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Twice/1").then(|| {
                "//@version=6\nlibrary(\"Twice\")\nexport twice(float y) =>\n    x = y * 2\n    x\n"
                    .to_owned()
            })
        }
    }
    let source = "//@version=6\nindicator(\"T\")\nimport user/Twice/1 as t\nx = 100.0\ny = 7.0\nr = t.twice(3.0)\n";
    let program = compiler::compile(source, Limits::default(), &Lib);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(3)).expect("runs");
    assert_eq!(value(&session, "r"), RuntimeValue::Float(6.0));
    assert_eq!(value(&session, "x"), RuntimeValue::Float(100.0));
    assert_eq!(value(&session, "y"), RuntimeValue::Float(7.0));
}

#[test]
fn a_library_never_reads_the_scripts_declarations() {
    struct Lib;
    impl compiler::LibraryResolver for Lib {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "u/L/1").then(|| {
                "//@version=6\nlibrary(\"L\")\n\
                 OFFSET = 100\n\
                 add(x) => x + OFFSET\n\
                 export worked(float x) =>\n    add(x * 10)\n\
                 export before() =>\n    OFFSET[1]\n\
                 export weighted_before() =>\n    hlcc4[1]\n\
                 export defaulted(int x = OFFSET) =>\n    x\n\
                 size(int x) =>\n    x + 1\n\
                 export sized() =>\n    size(1)\n\
                 export held() =>\n    a = array.from(1, 2)\n    a.first()\n"
                    .to_owned()
            })
        }
    }
    let source = "//@version=6\nindicator(\"T\")\nimport u/L/1 as lib\n\
                  OFFSET = 7\n\
                  hlcc4 = 5.0\n\
                  method size(int x) => x + 50\n\
                  method size(float x) => x + 60\n\
                  method first(array<int> a) => 99\n\
                  worked = lib.worked(bar_index)\n\
                  before = lib.before()\n\
                  weighted_before = lib.weighted_before()\n\
                  defaulted = lib.defaulted()\n\
                  sized = lib.sized()\n\
                  held = lib.held()\n\
                  own = OFFSET[1] + hlcc4[1]\n";
    let program = compiler::compile(source, Limits::default(), &Lib);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let candles = bars(12);
    session.evaluate(&candles).expect("runs");
    assert_eq!(value(&session, "worked"), RuntimeValue::Int(210));
    assert_eq!(value(&session, "before"), RuntimeValue::Int(100));
    assert_eq!(
        value(&session, "weighted_before"),
        RuntimeValue::Float((candles[10].high + candles[10].low + 2.0 * candles[10].close) / 4.0)
    );
    assert_eq!(value(&session, "defaulted"), RuntimeValue::Int(100));
    assert_eq!(value(&session, "sized"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "held"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "own"), RuntimeValue::Float(12.0));
}

/// The message of the error `body` fails with at run time, under `limits`.
fn failure_message(body: &str, limits: Limits) -> String {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, limits, &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        limits,
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    match session.evaluate(&bars(3)) {
        Err(crate::runtime::session::RunError::Script(diagnostic)) => diagnostic.message,
        Ok(_) => panic!("expected a run-time error"),
        Err(other) => panic!("expected a script error, got {other:?}"),
    }
}

#[test]
fn a_message_names_a_renamed_local_as_the_script_does() {
    // `b` in the function hides the global `b`, so the interpreter holds it as `b#…`. The call that
    // runs out of depth on it names it as written. (The checker refuses a script whose calls could
    // reach the other messages that hold a call's name.)
    let message = failure_message(
        "type B\n    float v = 1.0\nmethod area(B self) => self.v\nb = B.new()\n\
         f() =>\n    b = B.new()\n    b.area()\nr = f()",
        Limits {
            call_depth: 1,
            ..Limits::default()
        },
    );
    assert!(!message.contains('#'), "{message}");
    assert!(message.contains("b.area"), "{message}");
}

// MARK: A local that is called like a builtin's namespace

/// A session over `body`, run over `count` bars with its logs on.
fn run_logging(body: &str, count: usize) -> Session {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.logs.enable();
    if let Err(error) = session.evaluate(&bars(count)) {
        panic!("{error:?}");
    }
    session
}

#[test]
fn a_call_of_a_builtin_works_where_a_local_is_called_like_its_namespace() {
    let mut session = run_logging(
        "log = 1.0\nf() =>\n    log = 2.0\n    log.info(\"hello\")\n    log\nr = f()",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(2.0));
    let messages: Vec<String> = session
        .logs
        .take()
        .events
        .into_iter()
        .map(|event| event.message)
        .collect();
    assert_eq!(messages, ["hello", "hello"]);
}

#[test]
fn a_request_replays_the_bars_it_skipped_where_a_local_is_called_request() {
    // Both requests sit under a local `request`, so the interpreter holds that as `request#…`; the
    // gated one runs on every second bar and must read what the ungated one does (it replays the
    // chart bars it skipped, which only a script that calls `request.security` by its name does).
    let body = "always = 0.0\ngated = 0.0\n\
                if true\n    request = 1.0\n    always := request.security(syminfo.tickerid, timeframe.period, ta.sma(close, 3))\n\
                if bar_index % 2 == 0\n    request = 2.0\n    gated := request.security(syminfo.tickerid, timeframe.period, ta.sma(close, 3))\n\
                plot(always, \"always\")\nplot(gated, \"gated\")";
    let always = plot_values(body, 12, "always");
    let gated = plot_values(body, 12, "gated");
    assert!(always.iter().flatten().count() > 6, "{always:?}");
    for bar in (2..12).step_by(2) {
        assert_eq!(gated[bar], always[bar], "bar {bar}");
    }
}

#[test]
fn a_named_constant_is_read_by_its_written_name_where_a_local_has_its_namespace() {
    let session = run(
        "color = 1\nf() =>\n    color = 2\n    color.red\nr = f()",
        2,
    );
    assert_eq!(
        value(&session, "r"),
        RuntimeValue::Color(crate::builtins::color("color.red").expect("a colour"))
    );
}

#[test]
fn a_field_of_a_local_wins_over_a_constant_of_the_same_spelling() {
    let session = run(
        "type P\n    int red = 7\ncolor = 1\nf() =>\n    color = P.new()\n    color.red\nr = f()",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Int(7));
}

#[test]
fn a_math_function_takes_a_local_called_math_as_its_argument() {
    let session = run(
        "math = 1.0\nf() =>\n    math = -2.0\n    math.abs(math)\nr = f()",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(2.0));
}

/// The values of the plot titled `title` after `body` ran over `count` bars.
fn plot_values(body: &str, count: usize, title: &str) -> Vec<Option<f64>> {
    let session = run(body, count);
    session
        .output()
        .plots
        .iter()
        .find(|plot| plot.title.as_deref() == Some(title))
        .map(|plot| plot.values.clone())
        .unwrap_or_else(|| panic!("no plot {title}"))
}

/// `history` applied to a call under a condition that holds on every second bar, against the same
/// call run on every bar. TradingView returns the every-bar value `offset` bars back wherever the
/// condition holds (measured: `ta.sma`, `ta.ema`, an offset of 2, a user function) and `na` elsewhere.
fn assert_lazy_history_reads_the_every_bar_series(prelude: &str, call: &str, offset: usize) {
    let body = format!(
        "{prelude}\ncond = bar_index % 2 == 0\nevery = {call}\nlazy = cond ? {call}[{offset}] : na\n\
         plot(every, \"every\")\nplot(lazy, \"lazy\")"
    );
    let every = plot_values(&body, 40, "every");
    let lazy = plot_values(&body, 40, "lazy");
    let mut compared = 0;
    for (bar, value) in lazy.iter().enumerate() {
        if bar % 2 != 0 {
            assert_eq!(*value, None, "bar {bar}: the condition is false");
        } else if bar >= offset {
            let expected = every[bar - offset];
            match (value, expected) {
                (Some(got), Some(want)) => {
                    assert!((got - want).abs() < 1e-9, "bar {bar}: {got} vs {want}");
                    compared += 1;
                }
                _ => assert_eq!(*value, expected, "bar {bar} for {call}[{offset}]"),
            }
        }
    }
    assert!(compared > 10, "the run has values to compare for {call}");
}

#[test]
fn a_history_of_a_call_in_a_ternary_arm_reads_the_series_the_call_has_on_every_bar() {
    assert_lazy_history_reads_the_every_bar_series("", "ta.sma(close, 3)", 1);
    assert_lazy_history_reads_the_every_bar_series("", "ta.ema(close, 5)", 1);
    assert_lazy_history_reads_the_every_bar_series("", "ta.sma(close, 3)", 2);
    assert_lazy_history_reads_the_every_bar_series("f() =>\n    ta.sma(close, 3)\n", "f()", 1);
}

#[test]
fn a_call_in_a_ternary_arm_without_a_history_keeps_its_own_state() {
    // Run on even bars only, `ta.sma(close, 3)` averages the closes of bars t, t-2 and t-4: the close
    // of bar t is 101 + t, so the average is 99 + t, not the every-bar 100 + t.
    let lazy = plot_values(
        "cond = bar_index % 2 == 0\nlazy = cond ? ta.sma(close, 3) : na\nplot(lazy, \"lazy\")",
        20,
        "lazy",
    );
    for bar in (4..20).step_by(2) {
        assert_eq!(lazy[bar], Some(99.0 + bar as f64), "bar {bar}");
    }
    // The same call twice, once with a history: the plain site keeps its own state.
    let both = plot_values(
        "cond = bar_index % 2 == 0\nlazy = cond ? ta.sma(close, 3) : na\n\
         ahead = cond ? ta.sma(close, 3)[1] : na\nplot(lazy, \"lazy\")\nplot(ahead, \"ahead\")",
        20,
        "lazy",
    );
    assert_eq!(both, lazy);
}

#[test]
fn a_history_of_a_call_in_the_right_side_of_and_or_reads_the_every_bar_series() {
    // The global `ta.sma(close, 3)` is 100 + j on bar j, so `[1] > 105` holds from bar 7 on.
    let and = plot_values(
        "cond = bar_index % 2 == 0\nhit = cond and ta.sma(close, 3)[1] > 105\n\
         plot(hit ? 1.0 : 0.0, \"hit\")",
        20,
        "hit",
    );
    let or = plot_values(
        "cond = bar_index % 2 == 0\nhit = not cond or ta.sma(close, 3)[1] > 105\n\
         plot(hit ? 1.0 : 0.0, \"hit\")",
        20,
        "hit",
    );
    for bar in 0..20 {
        let even = bar % 2 == 0;
        assert_eq!(
            and[bar],
            Some(if even && bar >= 8 { 1.0 } else { 0.0 }),
            "and, bar {bar}"
        );
        assert_eq!(
            or[bar],
            Some(if !even || bar >= 8 { 1.0 } else { 0.0 }),
            "or, bar {bar}"
        );
    }
}

#[test]
fn a_history_of_a_call_in_a_switch_or_if_expression_arm_reads_the_every_bar_series() {
    let every = plot_values("plot(ta.sma(close, 3), \"every\")", 30, "every");
    for (name, body) in [
        (
            "switch",
            "v = switch\n    bar_index % 2 == 0 => ta.sma(close, 3)[1]\n    => na\nplot(v, \"v\")",
        ),
        (
            "if",
            "v = if bar_index % 2 == 0\n    ta.sma(close, 3)[1]\nelse\n    na\nplot(v, \"v\")",
        ),
    ] {
        let v = plot_values(body, 30, "v");
        for bar in 3..30 {
            let want = if bar % 2 == 0 { every[bar - 1] } else { None };
            assert_eq!(v[bar], want, "{name}, bar {bar}");
        }
    }
}

#[test]
fn a_history_of_a_call_in_a_ternary_arm_inside_a_function_reads_the_every_bar_series() {
    let body = "g(c) =>\n    c ? ta.sma(close, 3)[1] : na\n\
                cond = bar_index % 2 == 0\nr = g(cond)\nplot(r, \"r\")\nplot(ta.sma(close, 3), \"every\")";
    let r = plot_values(body, 30, "r");
    let every = plot_values(body, 30, "every");
    for bar in 3..30 {
        let want = if bar % 2 == 0 { every[bar - 1] } else { None };
        assert_eq!(r[bar], want, "bar {bar}");
    }
}

#[test]
fn a_history_of_a_call_in_a_ternary_arm_inside_a_loop_is_read_on_every_iteration() {
    let body = "cond = bar_index % 2 == 0\ntotal = 0.0\nfor i = 0 to 0\n    \
                total += cond ? ta.sma(close, 3)[1] : 0.0\nplot(total, \"total\")\n\
                plot(ta.sma(close, 3), \"every\")";
    let total = plot_values(body, 30, "total");
    let every = plot_values(body, 30, "every");
    for bar in 3..30 {
        let want = if bar % 2 == 0 {
            every[bar - 1].unwrap()
        } else {
            0.0
        };
        assert_eq!(total[bar], Some(want), "bar {bar}");
    }
}

#[test]
fn a_call_that_could_fail_is_not_run_ahead_of_its_guard() {
    // `array.get(values, 0)` on an empty array is a run-time error; the guard keeps it from running.
    let session = run(
        "values = array.new_float(0)\nif bar_index > 3\n    array.push(values, close)\n\
         ok = array.size(values) > 0 and array.get(values, 0)[1] > 0\n\
         pick = array.size(values) > 0 ? array.get(values, 0)[1] : -1.0",
        10,
    );
    assert_eq!(value(&session, "ok"), RuntimeValue::Bool(true));
}

#[test]
fn a_history_whose_offset_the_guard_protects_is_not_run_ahead_of_it() {
    // `close[lag]` raises PINE4006 for a negative `lag`: on bar 0 `lag` is -1 and the guard is false,
    // so neither the call nor its argument may run. On bar 1 the branch runs (`close[0]` is that bar's 102) and bar 2 reads it.
    for body in [
        "lag = bar_index - 1\nr = lag >= 0 ? math.abs(close[lag])[1] : na\nplot(r, \"r\")",
        "f(l) =>\n    math.abs(close[l])\nlag = bar_index - 1\nr = lag >= 0 ? f(lag)[1] : na\nplot(r, \"r\")",
    ] {
        let r = plot_values(body, 6, "r");
        assert_eq!(r[..2], [None, None], "{body}");
        assert_eq!(r[2], Some(102.0), "{body}");
    }
}

#[test]
fn a_function_that_changes_state_is_not_run_ahead_of_its_condition() {
    let session = run(
        "var seen = array.new_float(0)\nf() =>\n    array.push(seen, close)\n    array.size(seen)\n\
         cond = bar_index % 2 == 0\nr = cond ? f()[1] : na\ncount = array.size(seen)",
        10,
    );
    assert_eq!(value(&session, "count"), RuntimeValue::Int(5));
}

#[test]
fn a_request_reading_a_variable_with_a_lazy_history_replays_the_hoisted_call() {
    // `x` reads the moved call; the slice of the request has to run it too, or `y` would be `na`.
    let source = "x = int(close) % 2 == 1 ? ta.sma(close, 3)[1] : na\n\
                  y = request.security(syminfo.tickerid, timeframe.period, x)\nplot(x, \"x\")\nplot(y, \"y\")";
    let x = plot_values(source, 30, "x");
    let y = plot_values(source, 30, "y");
    assert!(x.iter().flatten().count() > 10, "the script ran");
    assert_eq!(x, y);
}

#[test]
fn a_request_replays_a_write_through_a_slice_that_has_no_name() {
    for write in [
        "array.set(array.slice(samples, 0, 1), 0, close)",
        "array.slice(samples, 0, 1).set(0, close)",
        "store(array.slice(samples, 0, 1))",
    ] {
        let source = format!(
            "store(array<float> a) =>\n    a.set(0, close)\nsamples = array.new_float(2, 0.0)\n{write}\n\
             y = request.security(syminfo.tickerid, timeframe.period, array.sum(samples))\n\
             plot(close, \"x\")\nplot(y, \"y\")"
        );
        let x = plot_values(&source, 20, "x");
        assert_eq!(plot_values(&source, 20, "y"), x, "{write}");
    }
}

#[test]
fn a_request_replays_a_write_through_a_named_slice_of_a_field() {
    for (slice, read) in [
        ("holder.items.slice(0, 1)", "holder.items"),
        ("array.slice(holder.items, 0, 1)", "holder.items"),
        ("holder.items.slice(0, 2).slice(0, 1)", "holder.items"),
        ("outer.holder.items.slice(0, 1)", "outer.holder.items"),
        (
            "array.slice(outer.holder.items, 0, 1)",
            "outer.holder.items",
        ),
    ] {
        let source = format!(
            "type Holder\n    array<float> items\ntype Outer\n    Holder holder\n\
             holder = Holder.new(array.new_float(2, 0.0))\n\
             outer = Outer.new(Holder.new(array.new_float(2, 0.0)))\n\
             view = {slice}\nview.set(0, close)\n\
             y = request.security(syminfo.tickerid, timeframe.period, array.sum({read}))\n\
             plot(close, \"x\")\nplot(y, \"y\")"
        );
        let x = plot_values(&source, 20, "x");
        assert_eq!(plot_values(&source, 20, "y"), x, "{slice}");
    }
}

#[test]
fn a_lazy_history_inside_a_request_expression_still_runs() {
    let source = "y = request.security(syminfo.tickerid, timeframe.period, int(close) % 2 == 1 ? ta.sma(close, 3)[1] : na)\nplot(y, \"y\")";
    assert_eq!(plot_values(source, 12, "y").len(), 12);
}

#[test]
fn a_lazy_history_directly_inside_a_request_expression_is_not_run_ahead() {
    // Supported scope: the hoist works on the chart's own statements. A request's expression runs on
    // the requested series, so a lazy `call[]` written inside it keeps the pre-hoist reading (`na` on
    // the bars the branch skips, which is every bar here). The same expression on the chart is hoisted.
    let guarded = "int(close) % 2 == 1 ? ta.sma(close, 3)[1] : na";
    let source = format!(
        "y = request.security(syminfo.tickerid, timeframe.period, {guarded})\n\
         x = {guarded}\nplot(x, \"x\")\nplot(y, \"y\")"
    );
    assert!(plot_values(&source, 30, "x").iter().flatten().count() > 10);
    assert!(plot_values(&source, 30, "y").iter().all(Option::is_none));
}

// What may run ahead of its guard: a hoisted call runs on bars its branch skips, so it must not be
// able to fail there. Each script keeps a call that fails behind a guard that never holds; the run
// panics on the first error, so these pass only when the call stays where it is.

#[test]
fn a_function_that_raises_is_not_run_ahead_of_its_guard() {
    let body = "f() =>\n    runtime.error(\"unreachable\")\n    1.0\n\
                never = bar_index < 0\nr = never ? f()[1] : na\nplot(r, \"r\")";
    assert_eq!(plot_values(body, 6, "r"), vec![None; 6]);
}

#[test]
fn a_timeframe_the_guard_keeps_out_is_not_read_ahead_of_it() {
    // `time` and `time_close` raise PINE4021 for a timeframe they cannot read.
    for call in ["time(tf)", "time_close(tf)"] {
        let body = format!(
            "tf = \"nonsense\"\nnever = bar_index < 0\nr = never ? {call}[1] : na\nplot(r, \"r\")"
        );
        assert_eq!(plot_values(&body, 6, "r"), vec![None; 6], "{call}");
    }
}

#[test]
fn a_loop_that_cannot_run_is_not_run_ahead_of_its_guard() {
    // A zero step raises, and a bound the guard keeps out exhausts the per-bar instruction budget
    // (PINE8004); neither may run on a bar whose branch is skipped.
    for (name, helper, call) in [
        (
            "zero step",
            "f() =>\n    s = 0.0\n    for i = 0 to 3 by 0\n        s += 1.0\n    s\n",
            "f()",
        ),
        (
            "bound the guard keeps out",
            "f(n) =>\n    s = 0.0\n    for i = 0 to n\n        s += 1.0\n    s\n",
            "f(2000000000)",
        ),
        (
            "literal bound past the budget",
            "f() =>\n    s = 0.0\n    for i = 0 to 30000000\n        s += 1.0\n    s\n",
            "f()",
        ),
        (
            "loops that multiply",
            "f() =>\n    s = 0.0\n    for i = 0 to 10000\n        for j = 0 to 10000\n            s += 1.0\n    s\n",
            "f()",
        ),
    ] {
        let body =
            format!("{helper}never = bar_index < 0\nr = never ? {call}[1] : na\nplot(r, \"r\")");
        assert_eq!(plot_values(&body, 6, "r"), vec![None; 6], "{name}");
    }
}

#[test]
fn a_default_that_cannot_run_is_not_run_ahead_of_its_guard() {
    // A call that leaves a parameter out evaluates its default, so the default is part of the
    // function: `array.get` of an empty array raises, `math.random` moves every later draw.
    let body = "values = array.new_float(0)\nf(v = array.get(values, 0)) =>\n    v\n\
                never = bar_index < 0\nr = never ? f()[1] : na\nplot(r, \"r\")";
    assert_eq!(plot_values(body, 6, "r"), vec![None; 6]);
}

#[test]
fn a_loop_with_a_known_trip_count_is_still_run_ahead() {
    let body = "f() =>\n    s = 0.0\n    for i = 0 to 3\n        s += close\n    s\n\
                cond = bar_index % 2 == 0\nr = cond ? f()[1] : na\nplot(r, \"r\")\nplot(f(), \"every\")";
    let r = plot_values(body, 20, "r");
    let every = plot_values(body, 20, "every");
    for bar in 2..20 {
        let want = if bar % 2 == 0 { every[bar - 1] } else { None };
        assert_eq!(r[bar], want, "bar {bar}");
    }
}

#[test]
fn trade_properties_read_the_closed_and_open_trades() {
    let source = "//@version=6\nstrategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 2)\n\
         if bar_index == 1\n    strategy.entry(\"L\", strategy.long)\n\
         if bar_index == 3\n    strategy.close(\"L\")\n\
         if bar_index == 5\n    strategy.entry(\"S\", strategy.short)\n\
         closedCount = strategy.closedtrades\n\
         exitPrice = strategy.closedtrades.exit_price(0)\n\
         entryId = strategy.closedtrades.entry_id(0)\n\
         size = strategy.closedtrades.size(0)\n\
         profit = strategy.closedtrades.profit(0)\n\
         missing = strategy.closedtrades.exit_price(7)\n\
         openSize = strategy.opentrades.size(0)\n\
         openProfit = strategy.opentrades.profit(0)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    assert!(session.evaluate(&bars(8)).is_ok());
    assert_eq!(value(&session, "closedCount"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "entryId"), RuntimeValue::String("L".into()));
    assert_eq!(value(&session, "size"), RuntimeValue::Float(2.0));
    assert_eq!(value(&session, "missing"), RuntimeValue::Na);
    // Entered at bar 2's open (102), closed at bar 4's open (104): two units, +2 each.
    assert_eq!(value(&session, "exitPrice"), RuntimeValue::Float(104.0));
    assert_eq!(value(&session, "profit"), RuntimeValue::Float(4.0));
    // The short opened on bar 6 at 106 and the last close is 108: 2 units losing 2 each.
    assert_eq!(value(&session, "openSize"), RuntimeValue::Float(-2.0));
    assert_eq!(value(&session, "openProfit"), RuntimeValue::Float(-4.0));
}

#[test]
fn the_chart_colours_are_the_themes() {
    let source = "//@version=6\nindicator(\"T\")\nbg = chart.bg_color\nfg = chart.fg_color\n\
                  light = color.r(chart.bg_color) > 128\nplot(close)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    assert!(session.evaluate(&bars(1)).is_ok());
    assert_eq!(value(&session, "light"), RuntimeValue::Bool(false));
    session.theme = crate::compiler::program::ChartTheme::LIGHT;
    assert!(session.evaluate(&bars(1)).is_ok());
    assert_eq!(value(&session, "bg"), RuntimeValue::Color(0xffff_ffff));
    assert_eq!(value(&session, "fg"), RuntimeValue::Color(0x1317_22ff));
    assert_eq!(value(&session, "light"), RuntimeValue::Bool(true));
}

#[test]
fn names_a_block_declares_do_not_leak_out_of_it() {
    let session = run(
        "i = 100\nx = 5.0\ntotal = 0.0\n\
         for i = 0 to 3\n    x = i * 2.0\n    total += x\n\
         if total > 0\n    x = 99.0\n    i = 7\n\
         y = x\nz = i",
        2,
    );
    assert_eq!(value(&session, "total"), RuntimeValue::Float(12.0));
    assert_eq!(value(&session, "x"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "y"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "i"), RuntimeValue::Int(100));
    assert_eq!(value(&session, "z"), RuntimeValue::Int(100));
}

#[test]
fn a_block_that_breaks_or_continues_still_puts_its_names_back() {
    let session = run(
        "n = 1.0\nm = 2.0\nseen = 0\n\
         for k = 0 to 5\n    n = k * 1.0\n    if k == 1\n        continue\n    m = 50.0\n    seen += 1\n    if k == 2\n        break\n\
         r = n\ns = m",
        2,
    );
    assert_eq!(value(&session, "seen"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "r"), RuntimeValue::Float(1.0));
    assert_eq!(value(&session, "s"), RuntimeValue::Float(2.0));
}

#[test]
fn a_block_that_shadows_more_names_than_fit_inline_puts_them_all_back() {
    let session = run(
        "a = 1.0\nb = 2.0\nc = 3.0\nd = 4.0\ne = 5.0\nf = 6.0\n\
         for q = 0 to 1\n    a = 10.0\n    b = 11.0\n    c = 12.0\n    d = 13.0\n    e = 14.0\n    f = 15.0\n\
         sum = a + b + c + d + e + f",
        2,
    );
    assert_eq!(value(&session, "sum"), RuntimeValue::Float(21.0));
}

#[test]
fn a_counter_that_hides_a_global_leaves_it_and_its_history_alone() {
    // `i` is the global's, 7 on every bar; the loop's counter is its own and ends with the loop.
    let session = run(
        "i = 7\n\
         for i = 0 to 2 + bar_index\n    x = i * 2\n\
         after = i\n\
         lagged = i[1]",
        3,
    );
    assert_eq!(value(&session, "after"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "lagged"), RuntimeValue::Int(7));
}

#[test]
fn a_counter_that_hides_an_enclosing_blocks_local_gives_it_back() {
    let session = run(
        "total = 0\n\
         if bar_index >= 0\n    n = 100\n    for n = 0 to 2\n        total += n\n    total += n\n",
        2,
    );
    // 0 + 1 + 2 from the loop, then the block's `n` is 100 again.
    assert_eq!(value(&session, "total"), RuntimeValue::Int(103));
}

#[test]
fn a_for_in_named_like_globals_reads_them_and_leaves_them() {
    let session = run(
        "k = 40\nv = 2.5\n\
         a = array.new_float()\n\
         a.push(1.0)\na.push(2.0)\na.push(3.0)\n\
         sum = 0.0\n\
         for [k, v] in a\n    sum += k * v\n\
         after_k = k\nafter_v = v\n\
         lagged_k = k[1]",
        2,
    );
    // Three passes over the globals, 40 * 2.5 each, as TradingView runs it.
    assert_eq!(value(&session, "sum"), RuntimeValue::Float(300.0));
    assert_eq!(value(&session, "after_k"), RuntimeValue::Int(40));
    assert_eq!(value(&session, "after_v"), RuntimeValue::Float(2.5));
    assert_eq!(value(&session, "lagged_k"), RuntimeValue::Int(40));
}

/// TradingView walks the live array (probed 2026-12-02): removing the element under the cursor
/// skips its successor, a pushed element is visited, and `clear()` ends the loop.
#[test]
fn a_for_in_over_an_array_walks_the_live_array() {
    let session = run(
        "a = array.from(1, 2, 3, 4, 5)\n\
         for v in a\n    if v <= 3\n        a.remove(a.indexof(v))\n\
         removed_size = a.size()\n\
         removed_first = a.get(0)\n\
         removed_second = a.get(1)\n\
         b = array.from(1, 2, 3, 4, 5)\n\
         visits = 0\n\
         for v in b\n    visits += 1\n    if v == 1\n        b.remove(0)\n\
         g = array.from(1, 2)\n\
         grown = 0\n\
         for v in g\n    grown += 1\n    if v <= 2\n        g.push(v + 10)\n\
         c = array.from(1, 2, 3)\n\
         cleared = 0\n\
         for [i, v] in c\n    cleared += 1\n    if i == 0\n        c.clear()\n",
        2,
    );
    assert_eq!(value(&session, "removed_size"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "removed_first"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "removed_second"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "visits"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "grown"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "cleared"), RuntimeValue::Int(1));
}

/// Every expected text was read off TradingView (probed 2026-12-02): the elements a `for ... in`
/// visits while the array changes under it, then the array afterwards. A loop over a slice is in
/// `array_slice.rs`.
#[test]
fn a_for_in_over_a_changing_array_matches_tradingview() {
    let cases = [
        (
            "m01",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if a.size() < 5 and v == 2\n        a.insert(0, 9)\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 2 2 3 | 9,9,1,2,3",
        ),
        (
            "m02",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a.insert(1, 9)\nout = s + \"| \" + array.join(a, \",\")",
            "1 9 2 3 | 1,9,2,3",
        ),
        (
            "m03",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if a.size() < 5\n        a.unshift(0)\nout = s + \"| \" + array.join(a, \",\")",
            "1 1 1 2 3 | 0,0,1,2,3",
        ),
        (
            "m04",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4)\nfor v in a\n    s += str.tostring(v) + \" \"\n    a.shift()\nout = s + \"| \" + array.join(a, \",\")",
            "1 3 | 3,4",
        ),
        (
            "m05",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4)\nfor v in a\n    s += str.tostring(v) + \" \"\n    a.pop()\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 | 1,2",
        ),
        (
            "m06",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a.set(2, 7)\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 7 | 1,2,7",
        ),
        (
            "m07",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(2, 1, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 2\n        a.sort(order.descending)\nout = s + \"| \" + array.join(a, \",\")",
            "2 2 1 | 3,2,1",
        ),
        (
            "m08",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a.reverse()\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 1 | 1,2,3",
        ),
        (
            "m09",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a := array.from(8, 9)\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 3 | 8,9",
        ),
        (
            "m10",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4)\nfor v in a\n    for w in a\n        s += str.tostring(v) + str.tostring(w) + \" \"\n        if w == 2 and a.size() == 4\n            a.remove(0)\nout = s + \"| \" + array.join(a, \",\")",
            "11 12 14 32 33 34 42 43 44 | 2,3,4",
        ),
        (
            "m11",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4, 5)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a.remove(0)\n        continue\n    if v == 4\n        a.push(6)\n        break\nout = s + \"| \" + array.join(a, \",\")",
            "1 3 4 | 2,3,4,5,6",
        ),
        (
            "m12",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4)\nfor v in a\n    s += str.tostring(v) + \" \"\n    drop(a)\nout = s + \"| \" + array.join(a, \",\")",
            "1 3 | 3,4",
        ),
        (
            "m13",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3)\nq = a\nfor v in a\n    s += str.tostring(v) + \" \"\n    if q.size() < 5\n        q.push(v + 10)\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 3 11 12 | 1,2,3,11,12",
        ),
        (
            "m14",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if a.size() < 4\n        a.concat(array.from(5, 6))\nout = s + \"| \" + array.join(a, \",\")",
            "1 2 5 6 | 1,2,5,6",
        ),
        (
            "m15",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4)\nlast = for v in a\n    a.pop()\n    v * 10\ns := str.tostring(last) + \" \"\nout = s + \"| \" + array.join(a, \",\")",
            "20 | 1,2",
        ),
        (
            "m16",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2, 3, 4, 5)\nfor [i, v] in a\n    s += str.tostring(i) + \":\" + str.tostring(v) + \" \"\n    if v == 2\n        a.remove(i)\nout = s + \"| \" + array.join(a, \",\")",
            "0:1 1:2 2:4 3:5 | 1,3,4,5",
        ),
        (
            "m18",
            "drop(array<int> x) =>\n    x.remove(0)\n    x\ns = \"\"\na = array.from(1, 2)\nfor v in a\n    s += str.tostring(v) + \" \"\n    if v == 1\n        a.clear()\n        a.push(5)\n        a.push(6)\nout = s + \"| \" + array.join(a, \",\")",
            "1 6 | 5,6",
        ),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(name, body, expected)| {
            let session = run(body, 1);
            let got = value(&session, "out");
            (got != RuntimeValue::String((*expected).into()))
                .then(|| format!("{name}: {got:?}, expected {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_for_in_over_an_empty_map_does_not_enter_the_body() {
    let session = run(
        "var map<float, float> a = map.new<float, float>()\n\
         visits = 0\n\
         for [ext1, ext2] in a\n    visits += 1\n    continue\n",
        2,
    );
    assert_eq!(value(&session, "visits"), RuntimeValue::Int(0));
}

#[test]
fn a_for_in_reads_float_keys_and_current_values_in_insertion_order() {
    let session = run(
        "a = map.new<float, float>()\n\
         a.put(3, 10)\n\
         a.put(1.5, 20)\n\
         a.put(3.0, 11)\n\
         first_key = 0.0\n\
         first_value = 0.0\n\
         last_key = 0.0\n\
         last_value = 0.0\n\
         for [k, v] in a\n    if k == 3.0\n        first_key := k\n        first_value := v\n        a.put(1.5, 21)\n        continue\n    last_key := k\n    last_value := v\n\
         size = a.size()\n\
         key_from_copy = a.copy().keys().get(0)\n",
        2,
    );
    assert_eq!(value(&session, "first_key"), RuntimeValue::Float(3.0));
    assert_eq!(value(&session, "first_value"), RuntimeValue::Float(11.0));
    assert_eq!(value(&session, "last_key"), RuntimeValue::Float(1.5));
    assert_eq!(value(&session, "last_value"), RuntimeValue::Float(21.0));
    assert_eq!(value(&session, "size"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "key_from_copy"), RuntimeValue::Float(3.0));
}

#[test]
fn a_for_in_rejects_map_key_changes_through_an_alias_even_before_break() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\n\
         a = map.new<string, int>()\n\
         a.put(\"first\", 1)\n\
         alias = a\n\
         for [k, v] in a\n    alias.remove(k)\n    alias.put(\"second\", v)\n    break\n",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(crate::runtime::session::RunError::Script(error)) = session.evaluate(&bars(1)) else {
        panic!("changing keys in the iterated map must fail");
    };
    assert_eq!(error.code, "PINE4039");
}

/// The code of the runtime error a script ends in.
fn runtime_error_code(body: &str) -> String {
    let program = compiler::compile(
        &format!("//@version=6\nindicator(\"T\")\n{body}"),
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(crate::runtime::session::RunError::Script(error)) = session.evaluate(&bars(1)) else {
        panic!("the script must fail: {body}");
    };
    error.code
}

#[test]
fn a_typed_map_refuses_what_the_checker_could_not_see_it_was_given() {
    // `keep` hides the type from the checker, so the map itself has to refuse it.
    let keep = "keep(x) =>\n    x\n";
    for write in [
        "m.put(keep(\"a\"), 1.0)",
        "m.put(1, keep(\"b\"))",
        "m.put(keep(1.5), 1.0)",
    ] {
        let body = format!("{keep}m = map.new<int, float>()\n{write}\n");
        assert_eq!(runtime_error_code(&body), "PINE4040", "{write}");
    }
    let body = format!(
        "{keep}m = map.new<int, float>()\nm.put(1, 1.5)\nn = map.new<string, float>()\n\
         n.put(\"a\", 1.0)\nm.put_all(keep(n))\n"
    );
    assert_eq!(runtime_error_code(&body), "PINE4040");
}

/// TradingView, 27 December 2026 (`mq.put("k", nz(mq.get("k")) + 1)` on a `map<string, int>`).
#[test]
fn nz_of_an_int_that_is_na_is_an_int() {
    let session = run(
        "var m = map.new<string, int>()\n\
         m.put(\"k\", nz(m.get(\"k\")) + 1)\n\
         count = m.get(\"k\")\n\
         bump(map<string, int> of, string key) => of.put(key, nz(of.get(key)) + 1)\n\
         bump(m, \"f\")\n\
         inside = m.get(\"f\")\n\
         int none = na\n\
         zero = nz(none)\n\
         given = nz(none, 7)\n\
         held = nz(bar_index)\n\
         float gap = na\n\
         real = nz(gap)\n\
         neither = nz(none, none)\n\
         nothing = nz(replacement = na, source = none)\n\
         carried = nz(fixnan(none))\n\
         whole = nz(gap, na)\n\
         part = nz(none, 1.5)\n\
         grid = matrix.new<int>(1, 1)\n\
         m.put(\"g\", nz(grid.get(0, 0)) + 1)\n\
         cell = m.get(\"g\")\n\
         m.put(\"r\", nz(grid.row(0).get(0)) + nz(grid.transpose().get(0, 0)) + 1)\n\
         row = m.get(\"r\")",
        3,
    );
    for (name, expected) in [
        ("count", RuntimeValue::Int(3)),
        ("inside", RuntimeValue::Int(3)),
        ("zero", RuntimeValue::Int(0)),
        ("given", RuntimeValue::Int(7)),
        ("held", RuntimeValue::Int(2)),
        ("real", RuntimeValue::Float(0.0)),
        ("neither", RuntimeValue::Int(0)),
        ("nothing", RuntimeValue::Int(0)),
        ("carried", RuntimeValue::Int(0)),
        ("whole", RuntimeValue::Float(0.0)),
        ("part", RuntimeValue::Float(1.5)),
        ("cell", RuntimeValue::Int(1)),
        ("row", RuntimeValue::Int(1)),
    ] {
        assert_eq!(value(&session, name), expected, "{name}");
    }
}

/// TradingView, 30 December 2026 (`translate_light`): what counts bars or places, and what is worked
/// out from ints, is an int. Each of these is `na`, or has nothing to work from.
#[test]
fn nz_of_what_is_worked_out_from_ints_is_an_int() {
    let calls = [
        "ta.barssince(close < 0)",
        "ta.highestbars(30)",
        "ta.lowestbars(30)",
        "ta.valuewhen(close < 0, bar_index, 0)",
        "ta.change(bar_index, 10)",
        "ta.median(bar_index, 10)",
        "ta.mode(bar_index, 10)",
        "ta.range(bar_index, 10)",
        "str.pos(\"abc\", \"z\")",
        "array.sum(none)",
        "none.min()",
        "none.max()",
        "none.median()",
        "none.mode()",
        "none.range()",
        "none.avg()",
        "none.stdev()",
        "none.variance()",
        "none.percentile_nearest_rank(50)",
        "none.percentile_linear_interpolation(50)",
        "none.percentrank(0)",
        "none.abs().get(0)",
        "none.standardize().get(0)",
        "cell.min()",
        "cell.max()",
        "cell.avg()",
        "cell.median()",
        "cell.mode()",
        "cell.trace()",
        "cell.det()",
        "cell.sum(cell).get(0, 0)",
        "cell.diff(1.5).get(0, 0)",
        "matrix.mult(cell, cell).get(0, 0)",
        "cell.mult(array.new<int>(1)).get(0)",
        "cell.pow(2).get(0, 0)",
    ];
    let mut body = "none = array.new<int>(1)\ncell = matrix.new<int>(1, 1)\n".to_owned();
    for (number, call) in calls.iter().enumerate() {
        body += &format!("v{number} = nz({call})\n");
    }
    let session = run(&body, 3);
    for (number, call) in calls.iter().enumerate() {
        let got = value(&session, &format!("v{number}"));
        assert_eq!(got, RuntimeValue::Int(0), "{call}");
    }
}

#[test]
fn nz_of_what_is_worked_out_from_floats_stays_a_float() {
    let session = run(
        "gaps = array.new<float>(1)\n\
         changed = nz(ta.change(close, 10))\n\
         held = nz(ta.valuewhen(close < 0, close, 0))\n\
         middle = nz(ta.median(close, 10))\n\
         total = nz(array.max(gaps))\n\
         mixed = nz(array.from(1, 2.5, na).get(2))\n\
         apart = nz(matrix.new<int>(1, 1).diff(matrix.new<float>(1, 1)).get(0, 0))",
        3,
    );
    for name in ["changed", "held", "middle", "total", "mixed", "apart"] {
        assert_eq!(value(&session, name), RuntimeValue::Float(0.0), "{name}");
    }
}

/// These builtins give a float at run time, which the map takes as the whole number it is.
#[test]
fn a_typed_map_takes_the_ints_that_builtins_count() {
    let session = run(
        "m = map.new<string, int>()\n\
         m.put(\"since\", ta.barssince(bar_index == 0))\n\
         m.put(\"change\", ta.change(bar_index))\n\
         m.put(\"held\", nz(ta.valuewhen(bar_index == 1, bar_index, 0)))\n\
         since = m.get(\"since\")\n\
         change = m.get(\"change\")\n\
         held = m.get(\"held\")",
        3,
    );
    for (name, expected) in [("since", 2), ("change", 1), ("held", 1)] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }
}

/// TradingView refuses a number where a condition is wanted.
#[test]
fn an_int_from_a_builtin_is_no_condition() {
    for call in [
        "ta.barssince(close > open)",
        "ta.change(bar_index)",
        "ta.valuewhen(close > open, bar_index, 0)",
        "str.pos(\"a\", \"b\")",
        "array.from(1, 2).sum()",
        "matrix.new<int>(1, 1).get(0, 0)",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\nif {call}\n    x = 1\n");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(
            program.diagnostics.iter().any(|d| d.code == "PINE3033"),
            "{call}: {:?}",
            program.diagnostics
        );
    }
}

/// A library numbers its calls apart from the script's, so what is known of one call says nothing of
/// the other with the same number.
#[test]
fn a_library_and_its_script_each_know_their_own_int_calls() {
    struct Gaps;
    impl crate::compiler::LibraryResolver for Gaps {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Gaps/1").then(|| {
                "//@version=6\nlibrary(\"Gaps\")\nexport whole() =>\n    int none = na\n    nz(none)\n\
                 export part() =>\n    float gap = na\n    nz(gap)\n"
                    .to_owned()
            })
        }
    }
    for body in [
        "float gap = na\nown = nz(gap)\nlent = g.whole()",
        "int none = na\nown = nz(none)\nlent = g.part()",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\nimport user/Gaps/1 as g\n{body}");
        let program = compiler::compile(&source, Limits::default(), &Gaps);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        session.evaluate(&bars(1)).unwrap();
        let (float, int) = (RuntimeValue::Float(0.0), RuntimeValue::Int(0));
        let (own, lent) = if body.starts_with("float") {
            (float, int)
        } else {
            (int, float)
        };
        assert_eq!(value(&session, "own"), own, "{body}");
        assert_eq!(value(&session, "lent"), lent, "{body}");
    }
}

#[test]
fn put_all_copies_every_pair_of_another_map() {
    let session = run(
        "m = map.new<string, float>()\n\
         n = map.new<string, int>()\n\
         n.put(\"a\", 1)\n\
         n.put(\"b\", 2)\n\
         m.put(\"a\", 0.5)\n\
         m.put_all(n)\n\
         size = m.size()\n\
         a = m.get(\"a\")\n",
        1,
    );
    assert_eq!(value(&session, "size"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "a"), RuntimeValue::Float(1.0));
}

#[test]
fn a_for_in_counters_keep_their_last_values_in_their_history() {
    // Nothing is hidden: the previous bar's last index and element are what `[1]` reads.
    let session = run(
        "a = array.new_float()\n\
         a.push(10.0 + bar_index)\na.push(20.0 + bar_index)\n\
         if bar_index > 0\n    a.push(30.0 + bar_index)\n\
         last_k = -1\nlast_v = 0.0\n\
         for [k, v] in a\n    last_k := k[1]\n    last_v := v[1]",
        3,
    );
    // Bar 1 ran three elements (indexes 0 to 2, last element 31), bar 2 as many.
    assert_eq!(value(&session, "last_k"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "last_v"), RuntimeValue::Float(31.0));
}

#[test]
fn a_counter_in_a_function_named_like_a_global_leaves_the_global_alone() {
    let session = run(
        "i = 7\n\
         f() =>\n    s = 0\n    for i = 0 to 3\n        s += i\n    s\n\
         r = f()\n\
         after = i\n\
         lagged = i[1]",
        3,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Int(6));
    assert_eq!(value(&session, "after"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "lagged"), RuntimeValue::Int(7));
}

#[test]
fn a_counter_named_like_a_builtin_variable_gives_the_builtin_back() {
    let session = run(
        "sum = 0.0\n\
         for low = 1 to 3\n    sum += low\n\
         after = low",
        3,
    );
    assert_eq!(value(&session, "sum"), RuntimeValue::Float(6.0));
    // The last bar's builtin low is 100.
    assert_eq!(value(&session, "after"), RuntimeValue::Float(100.0));
}

#[test]
fn a_loop_left_early_puts_its_counters_back() {
    let session = run(
        "j = 40\nq = 1\n\
         f() =>\n    for q = 0 to 5\n        if q == 2\n            break\n    q\n\
         for j = 0 to 5\n    if j == 3\n        break\n\
         r = f()\n\
         after = j",
        2,
    );
    assert_eq!(value(&session, "after"), RuntimeValue::Int(40));
    assert_eq!(value(&session, "r"), RuntimeValue::Int(1));
}

#[test]
fn a_nested_loop_restores_its_own_counter_each_time_it_runs() {
    let session = run(
        "j = 40\nacc = 0\n\
         for i = 0 to 2\n    for j = 0 to 1\n        acc += 1\n    acc += j\n\
         after = j",
        2,
    );
    // The inner counter is the outer loop's own `j` again after each inner loop: 40 per outer pass.
    assert_eq!(value(&session, "acc"), RuntimeValue::Int(3 * 2 + 3 * 40));
    assert_eq!(value(&session, "after"), RuntimeValue::Int(40));
}

#[test]
fn percent_assign_takes_the_remainder_like_modulo() {
    let session = run(
        "whole = 17\nwhole %= 5\nfraction = 7.5\nfraction %= 2\nwrapped = -7\nwrapped %= 3",
        2,
    );
    assert_eq!(value(&session, "whole"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "fraction"), RuntimeValue::Float(1.5));
    assert_eq!(value(&session, "wrapped"), RuntimeValue::Int(-1));
}

#[test]
fn once_runs_its_block_the_first_time_the_condition_holds() {
    let session = run(
        "var int hits = 0\nvar int at = -1\n\
         once bar_index >= 2\n    hits += 1\n    at := bar_index",
        6,
    );
    assert_eq!(value(&session, "hits"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "at"), RuntimeValue::Int(2));
}

#[test]
fn once_without_a_condition_runs_on_the_first_bar_only() {
    let session = run("var int hits = 0\nonce\n    hits += 1", 5);
    assert_eq!(value(&session, "hits"), RuntimeValue::Int(1));
}

#[test]
fn once_never_runs_when_its_condition_never_holds() {
    let session = run("var int hits = 0\nonce bar_index > 100\n    hits += 1", 5);
    assert_eq!(value(&session, "hits"), RuntimeValue::Int(0));
}

#[test]
fn each_once_structure_keeps_its_own_state() {
    let session = run(
        "var int early = 0\nvar int late = 0\n\
         once bar_index >= 1\n    early += 1\n\
         once bar_index >= 3\n    late += 1",
        6,
    );
    assert_eq!(value(&session, "early"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "late"), RuntimeValue::Int(1));
}

#[test]
fn a_loop_control_inside_once_still_reaches_the_loop() {
    let session = run(
        "var int hits = 0\nvar int seen = 0\n\
         for i = 0 to 4\n    once\n        hits += 1\n        continue\n    seen += 1",
        3,
    );
    // The block runs once in the whole run, so `continue` skips `seen` on one pass of 15.
    assert_eq!(value(&session, "hits"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "seen"), RuntimeValue::Int(14));
}

#[test]
fn a_numeric_once_condition_is_rejected() {
    assert!(!diagnostic_codes("once 1\n    x = 1").is_empty());
}

#[test]
fn once_cannot_be_assigned_to_a_variable() {
    assert!(!diagnostic_codes("x = once\n    1").is_empty());
}

/// TradingView lets `once` name a variable, parameter or function (measured 2026-12-20).
#[test]
fn once_names_a_variable_a_parameter_and_a_function() {
    for body in [
        "once = 1\nout = once",
        "var once = 1\nout = once",
        "var int once = 0\nout = once + 1",
        "int once = 0\nonce := 1\nout = once",
        "once = 0\nonce += 1\nout = once",
        "f(once) => once\nout = f(1)",
        "once() => 1\nout = once()",
    ] {
        let session = run(body, 3);
        assert_eq!(value(&session, "out"), RuntimeValue::Int(1), "{body:?}");
    }
}

/// Where TradingView still reads a block in a script that has a `once` of its own: the word stands
/// alone, or in front of a condition, with a block under it.
#[test]
fn a_once_block_and_a_once_name_live_together() {
    for body in [
        "once = bar_index >= 1\nonce once\n    hits += 1",
        "once = 2\nonce\n    hits += once - 1",
        "once(x) => x\nonce (bar_index >= 1)\n    hits += 1",
        "once(x) => x\nonce(bar_index >= 1)\n    hits += 1",
        "once -1 < 0\n    hits += 1",
        "type once\n    int step = 1\nonce t = once.new()\nonce bar_index >= 1\n    hits += t.step",
        "other = 0, once bar_index >= 1\n    hits += 1",
    ] {
        let session = run(&format!("var int hits = 0\n{body}"), 4);
        assert_eq!(value(&session, "hits"), RuntimeValue::Int(1), "{body:?}");
    }

    // Without a block under it, `once(…)` is a call and `once` on a block's last line its value.
    let session = run(
        "var seen = array.new<int>()\nonce(x) =>\n    seen.push(x)\nonce(1)\n\
         f(once) =>\n    once\nout = f(seen.size())",
        3,
    );
    assert_eq!(value(&session, "out"), RuntimeValue::Int(3));

    // `[` never starts a condition: this reads the history of a `once` nobody declared.
    assert!(!diagnostic_codes("once [1]\n    x = 1").is_empty());

    // A condition that lost its block is still reported as one.
    assert_eq!(diagnostic_codes("once bar_index > 1\nx = 1"), ["PINE2002"]);
}

/// As TradingView's compiler (CE10013): only a statement that opens a block has lines indented
/// under it.
#[test]
fn a_line_indented_under_a_statement_that_opens_no_block_is_refused() {
    for body in [
        "foo = 1\n    x = 1\nplot(1)",
        "plot(1)\n    x = 1",
        "foo = array.new_int()\nfoo.push(1)\n    x = 1\nplot(1)",
        "if close > open\n    a = 1\n        b = 2\nplot(1)",
        "f(x) => x\n    y = 1\nplot(f(1))",
        // The block around it goes on, and so does what belongs to that block.
        "if close > open\n    a = 1\n        b = 2\n    c = 3\nelse\n    d = 4\nplot(1)",
        // One mistake however many lines are indented, and once each time it is made.
        "foo = 1\n    x = 1\n    y = 2\nplot(1)",
    ] {
        assert_eq!(diagnostic_codes(body), ["PINE2018"], "{body:?}");
    }
    assert_eq!(
        diagnostic_codes("a = 1\n    b = 1\nc = 1\n    d = 1"),
        ["PINE2018", "PINE2018"]
    );
    // The block of a statement that did not parse is not a second mistake.
    assert!(!diagnostic_codes("if close >\n    x = 1").contains(&"PINE2018".to_owned()));

    for body in [
        "if close > open\n    a = 1\n\n    b = 2\nplot(1)",
        "if close > open\n    a = 1\n// note\n        // deeper note\n    b = 2\nplot(1)",
        "foo = 1\n    // a comment, not a line\nplot(foo)",
        "foo = close +\n  open\nplot(foo)",
        "for i = 0 to 1\n    if i > 0\n        a = 1\n    b = 2\nplot(1)",
        "x = switch\n    close > open =>\n        a = 1\n        a\n    => 2\nplot(x)",
    ] {
        assert!(diagnostic_codes(body).is_empty(), "{body:?}");
    }
}

/// As TradingView (measured 2026-12-30): outside brackets, a multiple of four marks a block, so a
/// wrapped line takes any other indentation.
#[test]
fn a_wrapped_line_is_not_indented_by_a_multiple_of_four() {
    for body in [
        "a = close +\nopen\nplot(a)",
        "a = close +\n    open\nplot(a)",
        "a = close +\n\topen\nplot(a)",
        "a =\n        close\nplot(a)",
        "a = close > open and\n    volume > 0\nplot(a ? 1 : 0)",
        "a = close\nif close > open\n    a := close +\n    open\nplot(a)",
        "x = switch\n    close > open => close +\n    open\n    => 2\nplot(x)",
    ] {
        assert_eq!(diagnostic_codes(body), ["PINE1006"], "{body:?}");
    }
    for body in [
        "a = close +\n  open\nplot(a)",
        "a =\n     close\nplot(a)",
        "a = close\nif close > open\n    a := close +\n      open\nplot(a)",
        "a = close +\n\n// note\n    // deeper note\n  open\nplot(a)",
        "a = math.max(close +\n    open,\nhigh)\nplot(a)",
        "a = close[\n    1]\nplot(a)",
        "a = \"one\n    two\"\nplot(str.length(a))",
    ] {
        assert!(diagnostic_codes(body).is_empty(), "{body:?}");
    }
}

/// A comma separates statements, so it may end a line: the line under it is one of its own where
/// it is indented as one, and a wrapped one otherwise.
#[test]
fn a_line_may_end_in_the_comma_between_statements() {
    for body in [
        "a = 1, b = 2,\nc = 3\nplot(a + b + c)",
        "a = 1,\n  b = 2\nplot(a + b)",
        "a = 1,\n\n// note\nb = 2\nplot(a + b)",
        "a = 0\nif close > open\n    b = 1,\n    a := b\nplot(a)",
        "a = 0\nif close > open\n    a := 1,\nd = 3\nplot(a + d)",
        "a = close\nplot(a),",
    ] {
        assert!(diagnostic_codes(body).is_empty(), "{body:?}");
    }
    assert_eq!(diagnostic_codes("a = 1,\n    b = 2\nplot(a)"), ["PINE2018"]);
    for body in [
        "m = map.new<string,\nfloat>()\nplot(m.size())",
        "m = map.new<string,\n    float>()\nplot(m.size())",
    ] {
        assert!(!diagnostic_codes(body).is_empty(), "{body:?}");
    }
}

/// As TradingView (measured 2026-12-30): a block is exactly one level under the line that opens it,
/// which also rules out going back to a level that was never opened.
#[test]
fn a_block_is_indented_by_exactly_one_level() {
    for body in [
        "if close > open\n        a = 1\nplot(1)",
        "if close > open\n\t\ta = 1\nplot(1)",
        "if close > open\n        a = 1\n    b = 2\nplot(1)",
        "if close > open\n    a = 1\nelse\n        a = 2\nplot(1)",
        "for i = 0 to 2\n        a = i\nplot(1)",
        "while false\n        a = 1\nplot(1)",
        "f() =>\n        1\nplot(f())",
        "x = switch\n        close > open => 1\n        => 2\nplot(x)",
        "x = switch\n    close > open =>\n            1\n    => 2\nplot(x)",
        "type T\n        int a\nt = T.new()\nplot(1)",
        "enum E\n        x\n        y\nplot(E.x == E.y ? 1 : 0)",
    ] {
        assert_eq!(diagnostic_codes(body), ["PINE2019"], "{body:?}");
    }
    // Under a line that opens no block, how deep does not matter.
    assert_eq!(
        diagnostic_codes("a = 1\n        b = 1\nplot(a)"),
        ["PINE2018"]
    );
}

#[test]
fn the_first_line_of_a_script_is_not_indented_by_a_level() {
    let codes = |source: &str| -> Vec<String> {
        compiler::compile(source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .map(|d| d.code)
            .collect()
    };
    for source in [
        "//@version=6\n    indicator(\"T\")\nplot(1)",
        "//@version=6\n     indicator(\"T\")\nplot(1)",
        "//@version=6\n        indicator(\"T\")\nplot(1)",
        "//@version=6\n\tindicator(\"T\")\n\tplot(1)",
        "    //@version=6\n    indicator(\"T\")\n    plot(1)",
    ] {
        assert_eq!(codes(source), ["PINE1002"], "{source:?}");
    }
    for source in [
        "//@version=6\n  indicator(\"T\")\nplot(1)",
        "//@version=6\n   indicator(\"T\")\nif close > open\n    x = 1\nplot(1)",
        "//@version=6\n  if close > open\n    x = 1\nindicator(\"T\")\nplot(1)",
        "//@version=6\n    // an indented comment is not a line\nindicator(\"T\")\nplot(1)",
    ] {
        assert!(codes(source).is_empty(), "{source:?}");
    }
}

#[test]
fn linefill_and_polyline_annotations_are_typed_handles() {
    let session = run(
        "var line a = na\nvar line b = na\nvar linefill f = na\nvar polyline p = na\n\
         if barstate.isfirst\n    a := line.new(0, 1.0, 2, 3.0)\n    b := line.new(0, 2.0, 2, 4.0)\n    f := linefill.new(a, b, color.red)\n\
         first = f.get_line1() == a\n\
         same = array.size(linefill.all)",
        2,
    );
    assert_eq!(value(&session, "first"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "same"), RuntimeValue::Int(1));
}

#[test]
fn a_function_parameter_may_be_a_linefill() {
    let session = run(
        "var line a = na\nvar line b = na\n\
         if barstate.isfirst\n    a := line.new(0, 1.0, 2, 3.0)\n    b := line.new(0, 2.0, 2, 4.0)\n\
         tint(linefill f, color c) =>\n    f.set_color(c)\n    f.get_line2() == b\n\
         ok = tint(linefill.new(a, b, color.blue), color.green)",
        2,
    );
    assert_eq!(value(&session, "ok"), RuntimeValue::Bool(true));
}

#[test]
fn a_linefill_variable_rejects_a_value_of_another_type() {
    assert!(diagnostic_codes("linefill f = 1.5").contains(&"PINE3030".to_owned()));
    assert!(diagnostic_codes("polyline p = \"x\"").contains(&"PINE3030".to_owned()));
    assert!(
        diagnostic_codes("linefill f = line.new(0, 1.0, 1, 2.0)").contains(&"PINE3030".to_owned())
    );
}

#[test]
fn linefill_and_polyline_names_are_spelled_in_diagnostics() {
    let message = compiler::compile(
        "//@version=6\nindicator(\"T\")\nlinefill f = 1.5",
        Limits::default(),
        &NoLibraries,
    )
    .diagnostics
    .into_iter()
    .find(|d| d.code == "PINE3030")
    .map(|d| d.message)
    .unwrap_or_default();
    assert!(message.contains("linefill"), "{message}");
}

#[test]
fn array_percentrank_every_and_some_work_as_functions_and_methods() {
    let session = run(
        "a = array.from(10, 20, 30, 40)\n\
         flags = array.from(true, false)\n\
         rank = array.percentrank(a, 1)\n\
         method_rank = a.percentrank(3)\n\
         all_flags = flags.every()\n\
         any_flags = array.some(flags)",
        2,
    );
    assert_eq!(value(&session, "rank"), RuntimeValue::Float(50.0));
    assert_eq!(value(&session, "method_rank"), RuntimeValue::Float(100.0));
    assert_eq!(value(&session, "all_flags"), RuntimeValue::Bool(false));
    assert_eq!(value(&session, "any_flags"), RuntimeValue::Bool(true));
}

#[test]
fn matrix_arithmetic_and_structure_work_as_functions_and_methods() {
    let session = run(
        "a = matrix.new<int>(2, 2, 0)\n\
         a.set(0, 0, 1)\na.set(0, 1, 2)\na.set(1, 0, 3)\na.set(1, 1, 4)\n\
         b = a.mult(a)\n\
         c = matrix.sum(a, b)\n\
         sq = matrix.pow(a, 2)\n\
         tr = a.trace()\n\
         top = c.get(0, 0)\n\
         same = sq.get(1, 1)\n\
         a.concat(matrix.copy(a))\n\
         rows = a.rows()\n\
         a.reshape(2, 4)\n\
         wide = a.columns()\n\
         part = a.submatrix(0, 1, 0, 2)\n\
         first = part.get(0, 1)\n\
         a.sort(0, order.descending)\n\
         lead = a.get(0, 0)",
        2,
    );
    assert_eq!(value(&session, "top"), RuntimeValue::Int(8));
    assert_eq!(value(&session, "same"), RuntimeValue::Float(22.0));
    assert_eq!(value(&session, "tr"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "rows"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "wide"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "first"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "lead"), RuntimeValue::Int(1));
}

#[test]
fn a_matrix_runtime_error_names_the_function() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\na = matrix.new<int>(2, 2, 0)\nb = matrix.new<int>(3, 3, 0)\nc = matrix.sum(a, b)",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(2)) else {
        panic!("a mismatched sum must fail");
    };
    assert!(format!("{error:?}").contains("PINE4037"), "{error:?}");
}

#[test]
fn copies_of_a_line_label_and_box_are_independent_objects() {
    let session = run(
        "var line l = na\nvar label t = na\nvar box b = na\n\
         var line lc = na\nvar label tc = na\nvar box bc = na\n\
         if barstate.islast\n\
         \x20   l := line.new(0, 10.0, 4, 18.0)\n\
         \x20   lc := line.copy(l)\n\
         \x20   lc.set_x2(8)\n\
         \x20   t := label.new(1, 5.0, \"hi\")\n\
         \x20   tc := label.copy(t)\n\
         \x20   tc.set_text(\"copy\")\n\
         \x20   b := box.new(0, 9.0, 3, 2.0)\n\
         \x20   bc := box.copy(b)\n\
         \x20   bc.set_right(7)\n\
         original = l.get_x2()\ncopied = lc.get_x2()\n\
         texts = t.get_text() + \"/\" + tc.get_text()\n\
         right_original = b.get_right()\nright_copied = bc.get_right()\n\
         lines = array.size(line.all)\nlabels = array.size(label.all)\nboxes = array.size(box.all)\n\
         gone = line.copy(na)",
        2,
    );
    assert_eq!(value(&session, "original"), RuntimeValue::Int(4));
    assert_eq!(value(&session, "copied"), RuntimeValue::Int(8));
    assert_eq!(
        value(&session, "texts"),
        RuntimeValue::String("hi/copy".into())
    );
    assert_eq!(value(&session, "right_original"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "right_copied"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "lines"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "labels"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "boxes"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "gone"), RuntimeValue::Na);
}

#[test]
fn copying_respects_the_declared_cap_on_drawings() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\", max_lines_count = 2)\n\
         l = line.new(0, 1.0, 1, 2.0)\n\
         line.copy(l)\nline.copy(l)\n\
         n = array.size(line.all)",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(1)).expect("runs");
    assert_eq!(value(&session, "n"), RuntimeValue::Int(2));
}

#[test]
fn a_chart_point_copy_is_a_new_point_with_the_same_fields() {
    let session = run(
        "p = chart.point.from_index(3, 12.5)\n\
         q = chart.point.copy(p)\n\
         same_price = q.price == 12.5\n\
         same_index = q.index == 3\n\
         p.price := 99.0\n\
         kept = q.price",
        2,
    );
    assert_eq!(value(&session, "same_price"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "same_index"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "kept"), RuntimeValue::Float(12.5));
}

#[test]
fn line_get_price_extends_the_line_both_ways() {
    let session = run(
        "l = line.new(0, 10.0, 4, 18.0)\n\
         inside = l.get_price(2)\n\
         ahead = line.get_price(l, 10)\n\
         behind = l.get_price(-2)\n\
         vertical = line.get_price(line.new(3, 1.0, 3, 5.0), 3)",
        2,
    );
    assert_eq!(value(&session, "inside"), RuntimeValue::Float(14.0));
    assert_eq!(value(&session, "ahead"), RuntimeValue::Float(30.0));
    assert_eq!(value(&session, "behind"), RuntimeValue::Float(6.0));
    assert_eq!(value(&session, "vertical"), RuntimeValue::Na);
}

#[test]
fn line_get_price_is_an_error_for_a_line_placed_by_time() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\n\
         l = line.new(0, 1.0, 60000, 2.0, xloc = xloc.bar_time)\n\
         p = l.get_price(1)",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(3)) else {
        panic!("a time-placed line has no price by bar index");
    };
    assert!(format!("{error:?}").contains("PINE4038"), "{error:?}");
}

#[test]
fn set_xloc_changes_how_the_coordinates_are_read() {
    let session = run(
        "var line l = na\nvar box b = na\nvar label t = na\n\
         if barstate.islast\n\
         \x20   l := line.new(0, 1.0, 1, 2.0)\n\
         \x20   b := box.new(0, 9.0, 1, 2.0)\n\
         \x20   t := label.new(0, 5.0, \"x\")\n\
         \x20   l.set_xloc(120000, 240000, xloc.bar_time)\n\
         \x20   b.set_xloc(60000, 180000, xloc.bar_time)\n\
         \x20   t.set_xloc(300000, xloc.bar_time)\n\
         l_from = l.get_x1()\nl_to = l.get_x2()\n\
         b_left = b.get_left()\nb_right = b.get_right()\n\
         t_at = t.get_x()\n\
         if barstate.islast\n\
         \x20   l.set_xloc(1, 3, xloc.bar_index)\n\
         \x20   l.set_x2(4)\n\
         back = l.get_x1()\nend = l.get_x2()",
        6,
    );
    assert_eq!(value(&session, "l_from"), RuntimeValue::Int(120_000));
    assert_eq!(value(&session, "l_to"), RuntimeValue::Int(240_000));
    assert_eq!(value(&session, "b_left"), RuntimeValue::Int(60_000));
    assert_eq!(value(&session, "b_right"), RuntimeValue::Int(180_000));
    assert_eq!(value(&session, "t_at"), RuntimeValue::Int(300_000));
    assert_eq!(value(&session, "back"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "end"), RuntimeValue::Int(4));
    let output = session.output();
    assert_eq!((output.boxes[0].left, output.boxes[0].right), (1, 3));
    assert_eq!(output.labels[0].x, 5);
    assert_eq!((output.lines[0].x1, output.lines[0].x2), (1, 4));
}

/// TradingView's getters return the time a drawing was given, to the millisecond, also for one
/// between two bars or past the last. The run's output has the bar it is drawn at.
#[test]
fn the_getters_of_a_drawing_placed_by_time_return_its_times() {
    let session = run(
        "var line l = na\nvar box b = na\nvar label t = na\nvar line c = na\n\
         var line p = na\n\
         if bar_index == 2\n\
         \x20   l := line.new(time - 59999, 1.0, time + 600001, 2.0, xloc = xloc.bar_time)\n\
         \x20   b := box.new(time, 9.0, time + 60000, 2.0, xloc = xloc.bar_time)\n\
         \x20   t := label.new(time + 1, 5.0, \"x\", xloc.bar_time)\n\
         \x20   c := line.copy(l)\n\
         \x20   p := line.new(chart.point.from_time(60000, 1.0), \
         chart.point.now(2.0), xloc.bar_time)\n\
         l_from = l.get_x1()\nl_to = l.get_x2()\n\
         b_left = b.get_left()\nb_right = b.get_right()\n\
         t_at = t.get_x()\nc_from = c.get_x1()\n\
         p_from = p.get_x1()\np_to = p.get_x2()",
        6,
    );
    for (name, time) in [
        ("l_from", 60_001),
        ("l_to", 720_001),
        ("b_left", 120_000),
        ("b_right", 180_000),
        ("t_at", 120_001),
        ("c_from", 60_001),
        ("p_from", 60_000),
        ("p_to", 120_000),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(time), "{name}");
    }
    let output = session.output();
    let lines: Vec<_> = output.lines.iter().map(|l| (l.x1, l.x2)).collect();
    // The first bar to open at or after 60 001 ms is bar 2, and 720 001 ms is just over 7 bar
    // lengths past the last, bar 5.
    assert_eq!(lines, [(2, 13), (2, 13), (1, 2)]);
    assert_eq!((output.boxes[0].left, output.boxes[0].right), (2, 3));
    assert_eq!(output.labels[0].x, 3);
}

/// A time ahead of the script is only an estimate until its bar is there: on a market with gaps the
/// drawing goes on the bar of its time, not that many bar lengths after the one it was drawn on.
#[test]
fn a_time_ahead_of_the_script_lands_on_its_bar_once_it_is_there() {
    let source = "//@version=6\nindicator(\"T\")\n\
         if bar_index == 0\n\
         \x20   line.new(0, 1.0, 600000, 2.0, xloc = xloc.bar_time)\n\
         \x20   polyline.new(array.from(chart.point.from_time(0, 1.0), \
         chart.point.from_time(600000, 2.0)), xloc = xloc.bar_time)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    // Eight minute bars are missing between the second and the third.
    let mut data = bars(3);
    data[2].open_time = 600_000;
    data[2].close_time = 660_000;
    session.evaluate(&data).expect("runs");
    let output = session.output();
    assert_eq!((output.lines[0].x1, output.lines[0].x2), (0, 2));
    let points: Vec<_> = output.polylines[0].points.iter().map(|p| p.index).collect();
    assert_eq!(points, [0, 2]);
}

/// The bar that has not closed is in no history yet, and after a gap it does not open a bar length
/// after the one before it.
#[test]
fn a_time_on_the_forming_bar_after_a_gap_is_on_that_bar() {
    let source = "//@version=6\nindicator(\"T\")\n\
         if barstate.islast\n\
         \x20   line.new(time, 1.0, time + 59999, 2.0, xloc = xloc.bar_time)\n\
         \x20   label.new(time + 60000, 1.0, \"next\", xloc.bar_time)\n\
         \x20   label.new(time[1], 1.0, \"previous\", xloc.bar_time)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let mut data = bars(3);
    data[2].open_time = 600_000;
    // A provider's close time is the bar's last millisecond.
    data[2].close_time = 659_999;
    // The chart's timeframe, as the app passes it (`with_timeframe`).
    session.configured_timeframe = Some(degenview_market_core::Timeframe::MINUTE_1);
    session
        .load_history(&data[..2], Some(&data[2]), Some(60.0))
        .expect("history");
    session
        .execute(
            crate::compiler::program::BarEvent {
                candle: data[2].clone(),
                phase: crate::compiler::program::BarPhase::RealtimeTick { is_new: true },
            },
            true,
            None,
        )
        .expect("tick");
    let output = session.output();
    // Its open is the forming bar; any later time is the next one, as for a closed bar.
    assert_eq!((output.lines[0].x1, output.lines[0].x2), (2, 3));
    let labels: Vec<_> = output.labels.iter().map(|label| label.x).collect();
    assert_eq!(labels, [3, 1]);
}

/// Measured on TradingView (`NASDAQ:AAPL`, 1D): a time goes on the first bar that opens at or
/// after it, ahead of the data over the sessions to come, which weekends and holidays are not.
#[test]
fn a_time_on_a_stock_chart_is_on_the_session_that_reaches_it() {
    let source = "//@version=6\nindicator(\"T\")\n\
         at(y, m, d) => label.new(timestamp(\"America/New_York\", y, m, d, 9, 30), 1.0, \
         \"\", xloc.bar_time)\n\
         if barstate.islast\n\
         \x20   at(2026, 11, 27)\n\
         \x20   at(2026, 11, 28)\n\
         \x20   at(2026, 12, 2)\n\
         \x20   label.new(time, 1.0, \"\", xloc.bar_time)\n\
         \x20   at(2026, 12, 5)\n\
         \x20   at(2026, 12, 16)\n\
         \x20   at(2026, 12, 25)\n\
         \x20   at(2027, 1, 19)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        kind: "stock".to_owned(),
        grid: degenview_market_core::market::bucket::Grid::UsEquities,
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    session.fixed_bar_seconds = Some(86_400.0);
    // Monday 30 November to Wednesday 2 December 2026, stamped at UTC midnight.
    let monday = crate::time::calendar::make(2026, 11, 30, 0, 0, 0, 0).unwrap();
    let data: Vec<Kline> = bars(3)
        .into_iter()
        .enumerate()
        .map(|(day, bar)| Kline {
            open_time: monday + day as i64 * 86_400_000,
            close_time: monday + (day as i64 + 1) * 86_400_000 - 1,
            ..bar
        })
        .collect();
    session.evaluate(&data).expect("runs");
    let output = session.output();
    let labels: Vec<_> = output.labels.iter().map(|label| label.x).collect();
    // The Friday and Saturday before the data, its last session twice, then 3, 10, 17 and 31
    // sessions ahead.
    assert_eq!(labels, [-1, 0, 2, 2, 5, 12, 19, 33]);
}

/// The last `59s` bar of a day lasts 24 seconds. Its `time_close` is the next bar while it forms,
/// as it is once the bar has closed: a drawing anchored there must not move on the close.
#[test]
fn a_drawing_at_a_short_bars_time_close_stays_put_when_the_bar_closes() {
    use crate::compiler::program::{BarEvent, BarPhase};

    let source = "//@version=6\nindicator(\"T\")\n\
         if barstate.islast\n\
         \x20   label.new(time_close, 1.0, \"end\", xloc.bar_time)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    // The last two bars of a UTC day: 59 seconds, then what is left until midnight.
    let mut data = bars(2);
    data[0].open_time = 86_317_000;
    data[0].close_time = 86_375_999;
    data[1].open_time = 86_376_000;
    data[1].close_time = 86_399_999;
    session.configured_timeframe =
        degenview_market_core::Timeframe::new(59, degenview_market_core::TimeUnit::Second).ok();
    session
        .load_history(&data[..1], Some(&data[1]), Some(59.0))
        .expect("history");
    let mut label_after = |phase| {
        let event = BarEvent {
            candle: data[1].clone(),
            phase,
        };
        session.execute(event, true, None).expect("bar");
        session.output().labels.last().expect("a label").x
    };
    let forming = label_after(BarPhase::RealtimeTick { is_new: true });
    let closed = label_after(BarPhase::RealtimeClose { is_new: false });
    assert_eq!((forming, closed), (2, 2));
}

/// Runs `script` over `data`, a chart of `symbol` whose bars are `seconds` long, and returns where
/// its labels stand.
fn label_places(
    script: &str,
    symbol: SymbolInfo,
    data: &[Kline],
    set_length: impl FnOnce(&mut Session),
) -> Vec<i64> {
    let program = compiler::compile(script, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    set_length(&mut session);
    session.evaluate(data).expect("runs");
    session
        .output()
        .labels
        .iter()
        .map(|label| label.x)
        .collect()
}

/// A price-based chart builds several bars from one candle, a millisecond apart: each is its own
/// time, whatever the market's calendar makes of the date.
#[test]
fn a_time_on_a_price_based_stock_chart_is_on_its_own_bar() {
    let symbol = SymbolInfo {
        kind: "stock".to_owned(),
        grid: degenview_market_core::market::bucket::Grid::UsEquities,
        chart: degenview_bars::ChartKind::Renko,
        ..SymbolInfo::default()
    };
    // Three bricks out of Wednesday 2 December 2026's candle.
    let day = crate::time::calendar::make(2026, 12, 2, 0, 0, 0, 0).unwrap();
    let data: Vec<Kline> = bars(3)
        .into_iter()
        .enumerate()
        .map(|(brick, bar)| Kline {
            open_time: day + brick as i64,
            close_time: day + brick as i64,
            ..bar
        })
        .collect();
    let places = label_places(
        "//@version=6\nindicator(\"T\")\nlabel.new(time, close, \"\", xloc.bar_time)",
        symbol,
        &data,
        |session| session.fixed_bar_seconds = Some(86_400.0),
    );
    assert_eq!(places, [0, 1, 2]);
}

/// A `30D` chart is as long as Pine states a month to be, and is not one: its next bar opens 30
/// days on.
#[test]
fn a_time_ahead_of_a_thirty_day_chart_counts_thirty_day_bars() {
    let open = crate::time::calendar::make(2027, 2, 1, 0, 0, 0, 0).unwrap();
    let thirty = 30 * 86_400_000;
    let data = [Kline {
        open_time: open,
        close_time: open + thirty - 1,
        ..bars(1)[0].clone()
    }];
    let places = label_places(
        "//@version=6\nindicator(\"T\")\n\
         label.new(time + 30 * 86400000, close, \"\", xloc.bar_time)",
        SymbolInfo::default(),
        &data,
        |session| {
            session.configured_timeframe =
                degenview_market_core::Timeframe::new(30, degenview_market_core::TimeUnit::Day)
                    .ok();
        },
    );
    assert_eq!(places, [1]);
}

/// Measured on TradingView: it takes `bar_index - 5 / 2` and draws 3 bars back.
#[test]
fn a_fraction_for_an_x_is_rounded_down() {
    let session = run(
        "var line l = na\nvar line m = na\n\
         if barstate.islast\n\
         \x20   l := line.new(0, 1.0, 1, 2.0)\n\
         \x20   l.set_x2(bar_index - 5 / 2)\n\
         \x20   m := line.new(bar_index - 7 / 2, 1.0, bar_index - 5 / 2, 2.0)\n\
         set = l.get_x2()\nfrom = m.get_x1()\nto = m.get_x2()",
        10,
    );
    assert_eq!(value(&session, "set"), RuntimeValue::Int(6));
    assert_eq!(value(&session, "from"), RuntimeValue::Int(5));
    assert_eq!(value(&session, "to"), RuntimeValue::Int(6));
}

/// Measured on TradingView: a setter given `na` stores it, for an x (bar index or time) as for a
/// price, and so does `*.set_xloc`.
#[test]
fn a_coordinate_setter_given_na_leaves_the_drawing_without_it() {
    let session = run(
        "var line l = na\nvar line m = na\nvar box b = na\nvar box c = na\nvar label t = na\n\
         var label u = na\n\
         if barstate.islast\n\
         \x20   l := line.new(0, 1.0, 1, 2.0)\n\
         \x20   l.set_x1(na)\n\
         \x20   l.set_y1(na)\n\
         \x20   l.set_xy2(na, na)\n\
         \x20   m := line.new(time, 1.0, time, 2.0, xloc = xloc.bar_time)\n\
         \x20   m.set_xloc(na, na, xloc.bar_time)\n\
         \x20   b := box.new(0, 9.0, 1, 2.0)\n\
         \x20   b.set_left(na)\n\
         \x20   b.set_top(na)\n\
         \x20   b.set_rightbottom(na, na)\n\
         \x20   c := box.new(time, 9.0, time, 2.0, xloc = xloc.bar_time)\n\
         \x20   c.set_right(na)\n\
         \x20   c.set_lefttop(na, 3.0)\n\
         \x20   t := label.new(time, 5.0, \"t\", xloc.bar_time)\n\
         \x20   t.set_x(na)\n\
         \x20   u := label.new(0, 5.0, \"u\")\n\
         \x20   u.set_xy(1, na)\n\
         l_x1 = l.get_x1()\nl_y1 = l.get_y1()\nl_x2 = l.get_x2()\nl_y2 = l.get_y2()\n\
         m_x1 = m.get_x1()\nm_x2 = m.get_x2()\n\
         b_left = b.get_left()\nb_top = b.get_top()\nb_right = b.get_right()\n\
         b_bottom = b.get_bottom()\nc_left = c.get_left()\nc_right = c.get_right()\n\
         t_x = t.get_x()\nu_y = u.get_y()",
        3,
    );
    for name in [
        "l_x1", "l_y1", "l_x2", "l_y2", "m_x1", "m_x2", "b_left", "b_top", "b_right", "b_bottom",
        "c_left", "c_right", "t_x", "u_y",
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Na, "{name}");
    }
    let output = session.output();
    assert!(output.lines.iter().all(|line| !line.is_complete()));
    assert!(output.boxes.iter().all(|boxed| !boxed.is_complete()));
    assert!(output.labels.iter().all(|label| !label.is_complete()));
}

/// Measured on TradingView: `chart.point.from_time` has no `index` and `from_index` no `time`, and
/// a drawing does not make one out of the other.
#[test]
fn a_drawing_takes_only_the_half_of_a_chart_point_its_xloc_reads() {
    let session = run(
        "by_time = chart.point.from_time(60000, 1.0)\n\
         by_index = chart.point.from_index(1, 2.0)\n\
         no_index = na(by_time.index)\nno_time = na(by_index.time)\n\
         l = line.new(by_time, by_time)\n\
         m = line.new(by_index, by_index, xloc.bar_time)\n\
         l_x = l.get_x1()\nm_x = m.get_x1()",
        3,
    );
    assert_eq!(value(&session, "no_index"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "no_time"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "l_x"), RuntimeValue::Na);
    assert_eq!(value(&session, "m_x"), RuntimeValue::Na);
}

#[test]
fn a_labels_yloc_is_kept_and_can_be_changed() {
    let session = run(
        "var label a = na\nvar label b = na\n\
         if barstate.islast\n\
         \x20   a := label.new(bar_index, na, \"up\", yloc = yloc.abovebar)\n\
         \x20   b := label.new(bar_index, 7.0, \"price\")\n\
         \x20   b.set_yloc(yloc.belowbar)",
        3,
    );
    let labels = session.output().labels;
    let yloc = |text: &str| labels.iter().find(|l| l.text == text).map(|l| l.yloc);
    assert_eq!(
        yloc("up"),
        Some(crate::outputs::YLocation::AboveBar),
        "a price of na is fine above the bar"
    );
    assert_eq!(yloc("price"), Some(crate::outputs::YLocation::BelowBar));
    assert!(labels.iter().all(|label| label.is_complete()));
}

#[test]
fn the_cell_setters_change_one_property_of_a_cell() {
    let session = run(
        "var table t = na\n\
         if barstate.islast\n\
         \x20   t := table.new(position.top_right, 2, 2)\n\
         \x20   table.cell(t, 0, 0, \"one\", text_color = color.red, bgcolor = color.blue)\n\
         \x20   table.cell_set_text(t, 0, 0, \"first\")\n\
         \x20   table.cell_set_text_color(t, 0, 0, color.green)\n\
         \x20   table.cell_set_bgcolor(t, 0, 0, color.yellow)\n\
         \x20   table.cell_set_width(t, 0, 0, 25)\n\
         \x20   table.cell_set_height(t, 0, 0, 10.5)\n\
         \x20   table.cell_set_text_halign(t, 0, 0, text.align_left)\n\
         \x20   table.cell_set_text_valign(t, 0, 0, text.align_top)\n\
         \x20   table.cell_set_text_size(t, 0, 0, size.large)\n\
         \x20   t.cell_set_text(1, 1, \"made by the setter\")\n\
         \x20   table.cell_set_text_size(t, 1, 1, 20)",
        2,
    );
    let tables = session.output().tables;
    let cells = &tables[0].cells;
    let first = cells.iter().find(|c| (c.column, c.row) == (0, 0)).unwrap();
    assert_eq!(first.text, "first");
    let color = |name: &str| crate::builtins::color(name).unwrap();
    assert_eq!(first.text_color, color("color.green"), "set over red");
    assert_eq!(
        first.background_color,
        Some(color("color.yellow")),
        "set over blue"
    );
    assert_eq!((first.width, first.height), (25.0, 10.5));
    assert_eq!(first.text_horizontal_align, crate::outputs::TextAlign::Left);
    assert_eq!(first.text_vertical_align, crate::outputs::TextAlign::Top);
    assert_eq!(first.text_size, crate::outputs::Size::Large);
    let made = cells.iter().find(|c| (c.column, c.row) == (1, 1)).unwrap();
    assert_eq!(made.text, "made by the setter");
    assert_eq!(made.text_size, crate::outputs::Size::Points(20));
    assert_eq!(cells.len(), 2, "no other cell appears");
}

#[test]
fn a_cell_keeps_its_tooltip_until_table_cell_redefines_it() {
    let session = run(
        "var table t = na\n\
         if barstate.islast\n\
         \x20   t := table.new(position.top_right, 3, 2)\n\
         \x20   table.cell(t, 0, 0, \"a\", tooltip = \"from cell\")\n\
         \x20   table.cell(t, 1, 0, \"b\", tooltip = \"old\")\n\
         \x20   table.cell_set_tooltip(t, 1, 0, \"new\\nline\")\n\
         \x20   table.cell(t, 2, 0, \"c\", tooltip = \"gone\")\n\
         \x20   table.cell(t, 2, 0, \"c\")\n\
         \x20   t.cell_set_tooltip(0, 1, \"by the setter\")\n\
         \x20   table.cell(t, 1, 1, \"d\", tooltip = \"\")\n\
         \x20   table.cell_set_tooltip(t, 1, 1, na)",
        2,
    );
    let tables = session.output().tables;
    let tip = |column: usize, row: usize| {
        tables[0]
            .cells
            .iter()
            .find(|c| (c.column, c.row) == (column, row))
            .unwrap()
            .tooltip
            .clone()
    };
    assert_eq!(tip(0, 0).as_deref(), Some("from cell"));
    assert_eq!(
        tip(1, 0).as_deref(),
        Some("new\nline"),
        "the setter replaces it"
    );
    assert_eq!(
        tip(2, 0),
        None,
        "a repeated table.cell resets every property"
    );
    assert_eq!(
        tip(0, 1).as_deref(),
        Some("by the setter"),
        "the setter creates a blank cell"
    );
    assert_eq!(tip(1, 1), None, "an empty or na tooltip is none");
}

#[test]
fn a_cell_setter_outside_the_grid_is_an_error() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nt = table.new(position.top_left, 2, 2)\ntable.cell_set_text(t, 2, 0, \"x\")",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(2)) else {
        panic!("a cell outside the grid must fail");
    };
    assert!(format!("{error:?}").contains("PINE4013"), "{error:?}");
}

#[test]
fn text_sizes_may_be_numbers_of_points() {
    let session = run(
        "var label a = na\nvar label b = na\nvar box c = na\n\
         if barstate.islast\n\
         \x20   a := label.new(bar_index, 1.0, \"a\", size = 20)\n\
         \x20   b := label.new(bar_index, 1.0, \"b\", size = size.huge)\n\
         \x20   b.set_size(0)\n\
         \x20   c := box.new(0, 2.0, 1, 1.0, text = \"c\", text_size = 8)\n\
         \x20   c.set_text_size(14)",
        2,
    );
    use crate::outputs::Size;
    let output = session.output();
    let size = |text: &str| output.labels.iter().find(|l| l.text == text).unwrap().size;
    assert_eq!(size("a"), Size::Points(20));
    assert_eq!(size("b"), Size::Auto, "0 is size.auto");
    assert_eq!(output.boxes[0].text_size, Size::Points(14));
}

#[test]
fn the_cell_properties_the_chart_cannot_draw_are_warned_about() {
    let codes = diagnostic_codes(
        "t = table.new(position.top_left, 1, 1)\n\
         table.cell(t, 0, 0, \"x\", tooltip = \"tip\", text_formatting = text.format_bold, text_font_family = font.family_monospace)\n\
         table.cell_set_tooltip(t, 0, 0, \"tip\")\n\
         table.cell_set_text_formatting(t, 0, 0, text.format_bold)\n\
         table.cell_set_text_font_family(t, 0, 0, font.family_monospace)",
    );
    // The tooltip and the font family are drawn: only the text formatting is still ignored.
    assert_eq!(codes.iter().filter(|c| *c == "PINE7001").count(), 1);
    assert_eq!(codes.iter().filter(|c| *c == "PINE7005").count(), 1);
}

fn diagnostic_messages(body: &str) -> Vec<String> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    compiler::compile(&source, Limits::default(), &NoLibraries)
        .diagnostics
        .into_iter()
        .filter(|d| d.code.starts_with("PINE7"))
        .map(|d| d.message)
        .collect()
}

#[test]
fn an_ignored_argument_is_warned_about_by_name_and_by_position() {
    let named = diagnostic_messages(
        "label.new(0, 1.0, \"x\", text_formatting = text.format_bold)\n\
         box.new(0, 1.0, 1, 2.0, text_formatting = text.format_bold)",
    );
    // `text_formatting` is the last parameter of both, whichever way it is passed.
    let by_position = diagnostic_messages(
        "label.new(0, 1.0, \"x\", xloc.bar_index, yloc.price, color.red, label.style_label_down, color.white, size.normal, text.align_center, \"tip\", font.family_default, false, text.format_bold)\n\
         box.new(0, 1.0, 1, 2.0, color.red, 1, line.style_solid, extend.none, xloc.bar_index, color.blue, \"t\", size.normal, color.white, text.align_center, text.align_center, text.wrap_none, font.family_default, false, text.format_bold)",
    );
    assert_eq!(named.len(), 2, "{named:?}");
    // The box's positional `text.wrap_none` fills `text_wrap`, which is ignored too.
    assert_eq!(by_position.len(), 3, "{by_position:?}");
    assert!(by_position[1].contains("`text_wrap`"), "{by_position:?}");
    assert_eq!([&by_position[0], &by_position[2]], [&named[0], &named[1]]);
    let point_form = diagnostic_messages(
        "label.new(chart.point.now(1.0), \"x\", xloc.bar_index, yloc.price, color.red, label.style_label_down, color.white, size.normal, text.align_center, \"tip\", font.family_default, false, text.format_bold)",
    );
    assert_eq!(point_form.len(), 1, "{point_form:?}");
    let table_cell = diagnostic_messages(
        "t = table.new(position.top_left, 1, 1)\n\
         table.cell(t, 0, 0, \"x\", 0, 0, color.white, text.align_center, text.align_center, size.normal, color.black, \"tip\", font.family_default, text.format_bold)",
    );
    assert_eq!(table_cell.len(), 1, "{table_cell:?}");
    let plot = diagnostic_messages(
        "plot(close, \"c\", color.red, 1, plot.style_line, true)\nplot(close, \"d\", color.red, 1, plot.style_line, false)",
    );
    assert_eq!(plot.len(), 2, "trackprice is ignored either way: {plot:?}");
}

#[test]
fn an_ignored_setter_is_warned_about_when_called_as_a_method() {
    let function_form = diagnostic_messages(
        "l = label.new(0, 1.0, \"x\")\nlabel.set_text_formatting(l, text.format_italic)",
    );
    let method_form = diagnostic_messages(
        "l = label.new(0, 1.0, \"x\")\nl.set_text_formatting(text.format_italic)",
    );
    assert_eq!(function_form.len(), 1, "{function_form:?}");
    assert_eq!(method_form, function_form);
    let on_a_call = diagnostic_messages(
        "pick() => label.new(0, 1.0, \"x\")\npick().set_text_formatting(text.format_italic)",
    );
    assert_eq!(on_a_call, function_form);
    let table_method = diagnostic_messages(
        "t = table.new(position.top_left, 1, 1)\nt.cell_set_text_formatting(0, 0, text.format_bold)",
    );
    assert_eq!(table_method.len(), 1, "{table_method:?}");
    // What is drawn, and a method the script declares itself, is never warned about.
    let quiet = diagnostic_messages(
        "l = label.new(0, 1.0, \"x\")\nl.set_text_font_family(font.family_monospace)\n\
         method set_text_formatting(label this, int style) => this\n\
         l.set_text_formatting(1)",
    );
    assert!(quiet.is_empty(), "{quiet:?}");
}

#[test]
fn plotarrow_records_a_value_and_both_colors_for_each_bar() {
    let session = run(
        "plotarrow(bar_index % 3 - 1, \"arrows\", color.green, color.maroon, minheight = 8, maxheight = 40)",
        6,
    );
    let output = session.output();
    let arrow = &output.arrows[0];
    assert_eq!(arrow.title.as_deref(), Some("arrows"));
    assert_eq!(
        arrow.values,
        [-1, 0, 1, -1, 0, 1].map(|v| Some(f64::from(v)))
    );
    let color = |name: &str| crate::builtins::color(name);
    assert!(arrow.up_colors.iter().all(|c| *c == color("color.green")));
    assert!(
        arrow
            .down_colors
            .iter()
            .all(|c| *c == color("color.maroon"))
    );
    assert_eq!((arrow.min_height, arrow.max_height), (8.0, 40.0));
}

#[test]
fn plotarrow_without_options_has_the_defaults_and_na_draws_nothing() {
    let session = run("plotarrow(bar_index == 1 ? na : 2.5)", 3);
    let output = session.output();
    let arrow = &output.arrows[0];
    assert_eq!(arrow.values, [Some(2.5), None, Some(2.5)]);
    assert_eq!((arrow.min_height, arrow.max_height), (5.0, 100.0));
    assert_eq!(
        arrow.up_colors[0],
        Some(crate::outputs::drawings::DEFAULT_COLOR)
    );
    assert_eq!(arrow.down_colors[0], crate::builtins::color("color.red"));
    assert!(!arrow.force_overlay);
}

#[test]
fn plotarrow_honours_offset_show_last_and_force_overlay() {
    let session = run(
        "plotarrow(bar_index + 1.0, offset = 1, show_last = 2, force_overlay = true)",
        5,
    );
    let output = session.output();
    // The last two bars keep their arrow, and each is shown one bar later than it was computed.
    assert_eq!(output.arrows[0].values, [None, None, None, None, Some(4.0)]);
    assert_eq!(output.arrows[0].ahead.values, [Some(5.0)]);
    assert!(output.has_forced_overlay());
    let (pane, forced) = output.split_forced_overlay();
    assert_eq!(forced.arrows.len(), 1);
    assert_eq!(
        pane.arrows[0].display & crate::outputs::DISPLAY_PANE,
        0,
        "the pane no longer draws it"
    );
}

#[test]
fn force_overlay_sends_a_drawing_to_the_main_chart_from_a_pane_script() {
    let session = run(
        "if barstate.islast\n    line.new(bar_index - 1, 1.0, bar_index, 2.0, force_overlay = true)\n    label.new(bar_index, 1.0, \"pane\")",
        3,
    );
    let output = session.output();
    assert!(!output.overlay);
    assert!(output.has_forced_overlay());
    let (pane, forced) = output.split_forced_overlay();
    assert!(forced.overlay);
    assert_eq!((forced.lines.len(), forced.labels.len()), (1, 0));
    assert_eq!((pane.lines.len(), pane.labels.len()), (0, 1));
    assert!(forced.lines[0].force_overlay && !pane.labels[0].force_overlay);
}

#[test]
fn plotarrow_is_no_longer_reserved_and_its_ignored_arguments_are_warned_about() {
    assert!(
        !diagnostic_codes("plotarrow(close)")
            .iter()
            .any(|c| c.starts_with("PINE3") || c.starts_with("PINE4"))
    );
    let codes = diagnostic_codes("plotarrow(close, editable = true, format = format.price)");
    assert_eq!(codes.iter().filter(|c| *c == "PINE7001").count(), 1);
    assert!(diagnostic_codes("plotarrow(close, offset = 1)").is_empty());
}

#[test]
fn an_argument_the_function_does_not_have_is_refused() {
    for call in [
        "plot(close, zzz = 1)",
        "plot(close, transp = 50)",
        "plotshape(true, transp = 50)",
        "x = ta.sma(src = close, length = 2)",
        "a = array.new<float>(1)\narray.push(a, val = 1.0)",
        "a = array.new<float>(1)\na.push(val = 1.0)",
    ] {
        assert_eq!(diagnostic_codes(call), ["PINE3077"], "{call}");
    }
    // Every form's names, and a script's own function of a built-in's name.
    for call in [
        "l = label.new(x = bar_index, y = close)",
        "l = label.new(point = chart.point.now(close))",
        "t = timestamp(dateString = \"2024-01-01\")",
        "plotshape(true, editable = false)",
        "plot(x) => x\nv = plot(x = close)",
    ] {
        let codes = diagnostic_codes(call);
        assert!(!codes.contains(&"PINE3077".to_owned()), "{call}: {codes:?}");
    }
}

#[test]
fn plotcandle_and_plotbar_refuse_offset_as_tradingview_does() {
    for function in ["plotcandle", "plotbar"] {
        let codes = diagnostic_codes(&format!("{function}(open, high, low, close, offset = 1)"));
        assert_eq!(codes, ["PINE3077"], "{function}");
        assert!(diagnostic_codes(&format!("{function}(open, high, low, close)")).is_empty());
    }
}

#[test]
fn the_stepline_diamond_style_is_a_style_of_its_own() {
    let session = run("plot(close, style = plot.style_stepline_diamond)", 3);
    assert_eq!(
        session.output().plots[0].style,
        crate::outputs::PlotStyle::SteplineDiamond
    );
    assert!(
        !diagnostic_codes("plot(close, style = plot.style_stepline_diamond)")
            .contains(&"PINE7004".to_owned()),
        "it is no longer drawn as something else"
    );
}

#[test]
fn plot_linestyle_takes_the_three_constants_and_is_not_warned_as_ignored() {
    use crate::outputs::PlotLineStyle::{Dashed, Dotted, Solid};
    for (argument, expected) in [
        ("", Solid),
        (", linestyle = plot.linestyle_solid", Solid),
        (", linestyle = plot.linestyle_dashed", Dashed),
        (", linestyle = plot.linestyle_dotted", Dotted),
    ] {
        let source = format!("plot(close{argument})");
        let session = run(&source, 3);
        assert_eq!(session.output().plots[0].line_style, expected, "{source}");
        assert!(
            !diagnostic_codes(&source)
                .iter()
                .any(|code| code == "PINE7001")
        );
    }
}

/// TradingView refuses these at compile time.
#[test]
fn plot_linestyle_refuses_anything_else() {
    for value in [
        "line.style_dashed",
        "hline.style_dashed",
        "\"dashed\"",
        "na",
    ] {
        let source = format!("plot(close, linestyle = {value})");
        assert_eq!(runtime_error_code(&source), "PINE4047", "{source}");
    }
}

/// `linestyle` is `plot()`'s last parameter: every argument before it keeps its place.
// TradingView's compiler on each of these, measured 2026-12-28.
#[test]
fn plot_linestyle_is_fixed_for_the_run() {
    let dashed = "plot.linestyle_dashed";
    let solid = "plot.linestyle_solid";
    for accepted in [
        format!("b = input.bool(true)\nplot(close, linestyle = b ? {dashed} : {solid})"),
        format!("x = {dashed}\nplot(close, linestyle = x)"),
        format!("var x = {dashed}\nplot(close, linestyle = x)"),
        format!("f() => {dashed}\nplot(close, linestyle = f())"),
        format!(
            "x = switch input.int(1)\n    1 => {dashed}\n    => {solid}\nplot(close, linestyle = x)"
        ),
    ] {
        let codes = diagnostic_codes(&accepted);
        assert!(
            !codes.contains(&"PINE3067".to_owned()),
            "{accepted}: {codes:?}"
        );
    }
    for refused in [
        format!("plot(close, linestyle = close > open ? {dashed} : {solid})"),
        format!("plot(close, linestyle = syminfo.mintick > 0 ? {dashed} : {solid})"),
        format!("x = {solid}\nif close > open\n    x := {dashed}\nplot(close, linestyle = x)"),
    ] {
        let codes = diagnostic_codes(&refused);
        assert!(
            codes.contains(&"PINE3067".to_owned()),
            "{refused}: {codes:?}"
        );
    }
}

#[test]
fn plot_takes_every_argument_by_position() {
    let session = run(
        "plot(close, \"t\", color.red, 2, plot.style_line, false, 5.0, 2, false, false, 2, \
         display.pane, format.price, 2, true, plot.linestyle_dotted)",
        3,
    );
    let plot = &session.output().plots[0];
    assert_eq!((plot.line_width, plot.hist_base), (2, 5.0));
    assert_eq!(
        plot.ahead.values.len(),
        2,
        "offset = 2 reaches past the last bar"
    );
    assert_eq!((plot.editable, plot.show_last), (false, Some(2)));
    assert_eq!(plot.display, crate::outputs::DISPLAY_PANE);
    assert!(plot.force_overlay);
    assert_eq!(plot.line_style, crate::outputs::PlotLineStyle::Dotted);
}

#[test]
fn pivot_point_levels_come_back_as_an_array_in_the_documented_order() {
    // Bars 0 and 1 are the period (O 100, H 103, L 98, C 102); bar 2 is the anchor.
    let session = run(
        "levels = ta.pivot_point_levels(\"Traditional\", bar_index == 2)\n\
         p = array.get(levels, 0)\nr1 = array.get(levels, 1)\ns1 = array.get(levels, 2)\n\
         r5 = array.get(levels, 9)\ns5 = array.get(levels, 10)\n\
         size = array.size(levels)\n\
         dm = ta.pivot_point_levels(\"DM\", bar_index == 2)\n\
         dm_r2 = array.get(dm, 3)\n\
         developing = ta.pivot_point_levels(\"Traditional\", bar_index == 2, true)\n\
         running = array.get(developing, 0)",
        3,
    );
    // P = (103 + 98 + 102) / 3 = 101.
    assert_eq!(value(&session, "p"), RuntimeValue::Float(101.0));
    assert_eq!(value(&session, "r1"), RuntimeValue::Float(104.0));
    assert_eq!(value(&session, "s1"), RuntimeValue::Float(99.0));
    assert_eq!(value(&session, "r5"), RuntimeValue::Float(115.0));
    assert_eq!(value(&session, "s5"), RuntimeValue::Float(90.0));
    assert_eq!(value(&session, "size"), RuntimeValue::Int(11));
    assert_eq!(
        value(&session, "dm_r2"),
        RuntimeValue::Na,
        "DM stops at R1 and S1"
    );
    // The anchor bar alone: H 104, L 100, C 103.
    close_to(&session, "running", (104.0 + 100.0 + 103.0) / 3.0);
}

/// The error a one-statement script stops with over two bars; panics when it runs.
fn failure_of(statement: &str) -> String {
    let program = compiler::compile(
        &format!("//@version=6\nindicator(\"T\")\n{statement}"),
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(2)) else {
        panic!("{statement} must fail");
    };
    format!("{error:?}")
}

#[test]
fn an_unknown_pivot_type_stops_the_script() {
    let error = failure_of("levels = ta.pivot_point_levels(\"Nope\", true)");
    assert!(error.contains("Traditional"), "{error}");
}

#[test]
fn a_developing_woodie_pivot_stops_the_script() {
    // TradingView: "If used together, the indicator will return a runtime error" (RE10128).
    let error = failure_of("levels = ta.pivot_point_levels(\"Woodie\", bar_index == 1, true)");
    assert!(
        error.contains("RE10128") && error.contains("developing"),
        "{error}"
    );
    let other = failure_of("levels = ta.pivot_point_levels(\"Woodie\", true, developing = true)");
    assert!(other.contains("RE10128"), "{other}");
}

#[test]
fn a_woodie_pivot_that_is_not_developing_runs() {
    let session = run(
        "levels = ta.pivot_point_levels(\"Woodie\", bar_index == 2)\n\
         p = array.get(levels, 0)\n\
         flagged = ta.pivot_point_levels(\"Woodie\", bar_index == 2, false)\n\
         q = array.get(flagged, 0)",
        3,
    );
    assert_eq!(value(&session, "p"), value(&session, "q"));
    assert!(matches!(value(&session, "p"), RuntimeValue::Float(_)));
}

#[test]
fn the_rank_correlation_index_follows_a_trend() {
    let session = run(
        "rising = ta.rci(close, 4)\nfalling = ta.rci(-close, 4)\nshort = ta.rci(close, 9)",
        6,
    );
    close_to(&session, "rising", 100.0);
    close_to(&session, "falling", -100.0);
    assert_eq!(value(&session, "short"), RuntimeValue::Na);
}

/// Compiles `body` and runs it over `data` for a symbol of `kind`.
fn run_for(kind: &str, data: &[Kline], body: &str, alert: bool) -> Session {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        kind: kind.to_owned(),
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    session.alert_mode = alert;
    if let Err(error) = session.evaluate(data) {
        panic!("{error:?}");
    }
    session
}

/// Half-hour bars of Tuesday 2024-03-05 from 04:00 to 19:30 New York time.
fn new_york_day() -> Vec<Kline> {
    let start = crate::time::calendar::make(2024, 3, 5, 9, 0, 0, 0).unwrap();
    (0..32)
        .map(|index| {
            let open = start + index * 1_800_000;
            Kline {
                open_time: open,
                close_time: open + 1_799_999,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 1.0,
            }
        })
        .collect()
}

#[test]
fn session_flags_follow_a_us_stocks_hours_in_new_york() {
    let session = run_for(
        "stock",
        &new_york_day(),
        "var int market = 0\nvar int pre = 0\nvar int post = 0\nvar int firsts = 0\nvar int lasts = 0\n\
         var int first_at = -1\nvar int last_at = -1\n\
         if session.ismarket\n    market += 1\n\
         if session.ispremarket\n    pre += 1\n\
         if session.ispostmarket\n    post += 1\n\
         if session.isfirstbar\n    firsts += 1\n    first_at := bar_index\n\
         if session.islastbar\n    lasts += 1\n    last_at := bar_index\n\
         regular_first = session.isfirstbar_regular\nregular_last = session.islastbar_regular",
        false,
    );
    // 04:00 … 09:00 are 11 premarket bars, 09:30 … 15:30 are 13 regular ones, 16:00 … 19:30 are 8.
    assert_eq!(value(&session, "pre"), RuntimeValue::Int(11));
    assert_eq!(value(&session, "market"), RuntimeValue::Int(13));
    assert_eq!(value(&session, "post"), RuntimeValue::Int(8));
    assert_eq!(value(&session, "firsts"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "first_at"), RuntimeValue::Int(11));
    assert_eq!(value(&session, "lasts"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "last_at"), RuntimeValue::Int(23));
    // The regular-session forms agree on the last bar (19:30 is after the close).
    assert_eq!(value(&session, "regular_first"), RuntimeValue::Bool(false));
    assert_eq!(value(&session, "regular_last"), RuntimeValue::Bool(false));
}

#[test]
fn a_crypto_session_is_a_utc_day_that_is_always_open() {
    // One-minute bars from 1970-01-01 00:00 UTC for a day and a quarter.
    let session = run(
        "var int firsts = 0\nvar int lasts = 0\nvar int closed = 0\n\
         if session.isfirstbar\n    firsts += 1\n\
         if session.islastbar\n    lasts += 1\n\
         if not session.ismarket or session.ispremarket or session.ispostmarket\n    closed += 1",
        1_800,
    );
    assert_eq!(value(&session, "firsts"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "lasts"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "closed"), RuntimeValue::Int(0));
}

#[test]
fn every_bar_of_a_daily_chart_is_a_whole_session() {
    let daily: Vec<Kline> = (0..3)
        .map(|index| Kline {
            open_time: index * 86_400_000,
            close_time: (index + 1) * 86_400_000 - 1,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 1.0,
        })
        .collect();
    let session = run_for(
        "stock",
        &daily,
        "var int firsts = 0\nvar int lasts = 0\nvar int pre = 0\n\
         if session.isfirstbar\n    firsts += 1\n\
         if session.islastbar\n    lasts += 1\n\
         if session.ispremarket\n    pre += 1\n\
         market = session.ismarket",
        false,
    );
    assert_eq!(value(&session, "firsts"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "lasts"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "pre"), RuntimeValue::Int(0));
    assert_eq!(value(&session, "market"), RuntimeValue::Bool(true));
}

/// TradingView's texts (`runtime.error(syminfo.session)` on CBOE:VIX prints `regular`).
#[test]
fn the_session_constants_are_the_words_tradingview_prints() {
    let session = run(
        "printed = str.tostring(syminfo.session)\n\
         regular = session.regular\n\
         extended = session.extended\n\
         same = syminfo.session == session.regular\n\
         word = syminfo.session == \"regular\"\n\
         other = syminfo.session == session.extended",
        2,
    );
    for (name, text) in [
        ("printed", "regular"),
        ("regular", "regular"),
        ("extended", "extended"),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
    assert_eq!(value(&session, "same"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "word"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "other"), RuntimeValue::Bool(false));
}

/// A constant folded before the run (an input's default and options) has the same text.
#[test]
fn an_input_of_session_constants_offers_the_same_words() {
    let session = run(
        "picked = input.string(session.regular, \"S\", options = [session.regular, session.extended])\n\
         same = picked == syminfo.session",
        2,
    );
    assert_eq!(
        value(&session, "picked"),
        RuntimeValue::String("regular".into())
    );
    assert_eq!(value(&session, "same"), RuntimeValue::Bool(true));
}

#[test]
fn syminfo_names_the_session_the_zone_and_the_contract() {
    let session = run_for(
        "stock",
        &new_york_day(),
        "zone = syminfo.timezone\nmode = syminfo.session\nmain = syminfo.main_tickerid\n\
         contract = syminfo.current_contract\nexpires = syminfo.expiration_date\n\
         scale = syminfo.pricescale\nmove = syminfo.minmove",
        false,
    );
    assert_eq!(
        value(&session, "zone"),
        RuntimeValue::String("America/New_York".into())
    );
    assert_eq!(
        value(&session, "mode"),
        RuntimeValue::String("regular".into())
    );
    assert_eq!(value(&session, "main"), RuntimeValue::String(String::new()));
    assert_eq!(value(&session, "contract"), RuntimeValue::Na);
    assert_eq!(value(&session, "expires"), RuntimeValue::Na);
    assert_eq!(
        value(&session, "move").number().unwrap() / value(&session, "scale").number().unwrap(),
        session.mintick,
        "minmove / pricescale is the tick"
    );
    let crypto = run("zone = syminfo.timezone", 2);
    assert_eq!(
        value(&crypto, "zone"),
        RuntimeValue::String("Etc/UTC".into())
    );
}

#[test]
fn weekofyear_counts_sunday_to_saturday_weeks_with_the_first_holding_january_1() {
    let session = run(
        "w1 = weekofyear(timestamp(2024, 1, 1))\n\
         w1_sat = weekofyear(timestamp(2024, 1, 6))\n\
         w2 = weekofyear(timestamp(2024, 1, 7))\n\
         last_2023 = weekofyear(timestamp(2023, 12, 31))\n\
         last_2024 = weekofyear(timestamp(2024, 12, 31))\n\
         shifted = weekofyear(timestamp(2024, 1, 6, 23, 0, 0), \"UTC+2\")\n\
         from_bar = weekofyear\n\
         missing = weekofyear(na)",
        2,
    );
    assert_eq!(value(&session, "w1"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "w1_sat"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "w2"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "last_2023"), RuntimeValue::Int(53));
    assert_eq!(value(&session, "last_2024"), RuntimeValue::Int(53));
    assert_eq!(
        value(&session, "shifted"),
        RuntimeValue::Int(2),
        "Sunday 01:00 in UTC+2"
    );
    assert_eq!(
        value(&session, "from_bar"),
        RuntimeValue::Int(1),
        "1970-01-01 is week 1"
    );
    assert_eq!(value(&session, "missing"), RuntimeValue::Na);
}

#[test]
fn runtime_calculation_mode_tells_a_chart_from_an_alert() {
    let chart = run_for("crypto", &bars(2), "mode = runtime.calculation.mode", false);
    assert_eq!(
        value(&chart, "mode"),
        RuntimeValue::String("runtime.calculation.mode.chart".into())
    );
    let alert = run_for("crypto", &bars(2), "mode = runtime.calculation.mode", true);
    assert_eq!(
        value(&alert, "mode"),
        RuntimeValue::String("runtime.calculation.mode.alert".into())
    );
    let compared = run_for(
        "crypto",
        &bars(2),
        "in_alert = runtime.calculation.mode == runtime.calculation.mode.alert",
        true,
    );
    assert_eq!(value(&compared, "in_alert"), RuntimeValue::Bool(true));
}

#[test]
fn the_constants_that_belong_to_the_data_requests_are_known_names() {
    let session = run(
        "a = dividends.net\nb = earnings.estimate\nc = splits.denominator\nd = currency.RSD\ne = currency.VES",
        1,
    );
    assert_eq!(
        value(&session, "a"),
        RuntimeValue::String("dividends.net".into())
    );
    assert_eq!(
        value(&session, "d"),
        RuntimeValue::String("currency.RSD".into())
    );
}

#[test]
fn the_variables_that_need_data_the_app_lacks_read_na_with_a_warning() {
    let body = "a = dividends.future_amount\nb = earnings.future_eps\nc = syminfo.isin\nd = ask\nplot(close)";
    let session = run(body, 1);
    for name in ["a", "b", "c", "d"] {
        assert_eq!(value(&session, name), RuntimeValue::Na, "{name}");
    }
    assert_eq!(
        diagnostic_codes(body)
            .iter()
            .filter(|code| *code == "PINE7003")
            .count(),
        4
    );
}

/// One-minute bars that open and close at `prices` (high and low one off), for strategies whose
/// fills must be easy to follow: an order placed on a bar fills at the next bar's open.
fn flat_bars(prices: &[f64]) -> Vec<Kline> {
    prices
        .iter()
        .enumerate()
        .map(|(index, price)| Kline {
            open_time: index as i64 * 60_000,
            close_time: (index as i64 + 1) * 60_000 - 1,
            open: *price,
            high: price + 1.0,
            low: price - 1.0,
            close: *price,
            volume: 1.0,
        })
        .collect()
}

const STRATEGY_PRICES: [f64; 15] = [
    100.0, 100.0, 110.0, 110.0, 100.0, 100.0, 90.0, 90.0, 100.0, 100.0, 100.0, 100.0, 100.0, 80.0,
    80.0,
];

/// Four round trips of two units: a long for +20, a short for +20, a long for 0 and a long for -40.
const STRATEGY_BODY: &str = "//@version=6\n\
    strategy(\"S\", initial_capital = 1000, default_qty_type = strategy.fixed, default_qty_value = 2)\n\
    if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
    if bar_index == 2\n    strategy.close(\"L\")\n\
    if bar_index == 4\n    strategy.entry(\"S\", strategy.short)\n\
    if bar_index == 6\n    strategy.close(\"S\")\n\
    if bar_index == 8\n    strategy.entry(\"L2\", strategy.long)\n\
    if bar_index == 10\n    strategy.close(\"L2\")\n\
    if bar_index == 11\n    strategy.entry(\"L3\", strategy.long)\n\
    if bar_index == 12\n    strategy.close(\"L3\")\n";

fn run_strategy(extra: &str, prices: &[f64]) -> Session {
    let source = format!("{STRATEGY_BODY}{extra}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    if let Err(error) = session.evaluate(&flat_bars(prices)) {
        panic!("{error:?}");
    }
    session
}

#[test]
fn the_strategy_statistics_summarise_the_closed_trades() {
    let session = run_strategy(
        "closed = strategy.closedtrades\nnet = strategy.netprofit\n\
         avg = strategy.avg_trade\navg_pct = strategy.avg_trade_percent\n\
         win = strategy.avg_winning_trade\nwin_pct = strategy.avg_winning_trade_percent\n\
         loss = strategy.avg_losing_trade\nloss_pct = strategy.avg_losing_trade_percent\n\
         even = strategy.eventrades\nwins = strategy.wintrades\nlosses = strategy.losstrades\n\
         gross_pct = strategy.grossprofit_percent\nnet_pct = strategy.netprofit_percent\n\
         first = strategy.closedtrades.first_index",
        &STRATEGY_PRICES,
    );
    let number = |name: &str| value(&session, name).number().unwrap();
    assert_eq!(value(&session, "closed"), RuntimeValue::Int(4));
    assert_eq!(number("net"), 0.0);
    // +20, +20, 0, -40.
    assert_eq!(number("avg"), 0.0);
    assert_eq!(number("win"), 20.0);
    assert_eq!(number("loss"), -40.0);
    // 10 %, 10 %, 0 %, -20 % of what each put in.
    assert!((number("avg_pct") - 0.0).abs() < 1e-9);
    assert!((number("win_pct") - 10.0).abs() < 1e-9);
    assert!((number("loss_pct") + 20.0).abs() < 1e-9);
    assert_eq!(value(&session, "even"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "wins"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "losses"), RuntimeValue::Int(1));
    // 40 of profit on 1000 of capital.
    assert!((number("gross_pct") - 4.0).abs() < 1e-9);
    assert_eq!(number("net_pct"), 0.0);
    assert_eq!(value(&session, "first"), RuntimeValue::Int(0));
}

#[test]
fn the_averages_are_na_until_there_is_a_trade_to_average() {
    let session = run_strategy(
        "avg = strategy.avg_trade\nwin = strategy.avg_winning_trade\nloss = strategy.avg_losing_trade_percent",
        &STRATEGY_PRICES[..2],
    );
    for name in ["avg", "win", "loss"] {
        assert_eq!(value(&session, name), RuntimeValue::Na, "{name}");
    }
}

#[test]
fn drawdown_and_run_up_follow_the_equity_curve() {
    let session = run_strategy(
        "drawdown = strategy.max_drawdown\ndrawdown_pct = strategy.max_drawdown_percent\n\
         runup = strategy.max_runup\nrunup_pct = strategy.max_runup_percent",
        &STRATEGY_PRICES,
    );
    let number = |name: &str| value(&session, name).number().unwrap();
    // Equity runs 1000 → 1040 and falls back to 1000 when the last trade loses 40.
    assert_eq!(number("drawdown"), 40.0);
    assert!((number("drawdown_pct") - 40.0 / 1040.0 * 100.0).abs() < 1e-9);
    assert_eq!(number("runup"), 40.0);
    assert!((number("runup_pct") - 4.0).abs() < 1e-9);
}

#[test]
fn the_extremes_include_the_bar_being_run() {
    // On bar 6 the short is 20 in profit and not yet closed: equity 1040 is already the peak, and
    // the bar-2 close of the long had put it at 1020.
    let session = run_strategy(
        "runup = strategy.max_runup\ndrawdown = strategy.max_drawdown",
        &STRATEGY_PRICES[..7],
    );
    assert_eq!(value(&session, "runup"), RuntimeValue::Float(40.0));
    assert_eq!(value(&session, "drawdown"), RuntimeValue::Float(0.0));
}

#[test]
fn contracts_held_the_open_position_and_the_capital_it_holds() {
    let session = run_strategy(
        "all = strategy.max_contracts_held_all\nlong = strategy.max_contracts_held_long\n\
         short = strategy.max_contracts_held_short\nentry = strategy.position_entry_name\n\
         held = strategy.opentrades.capital_held\nopen_pct = strategy.openprofit_percent",
        &STRATEGY_PRICES[..7],
    );
    assert_eq!(value(&session, "all"), RuntimeValue::Float(2.0));
    assert_eq!(value(&session, "long"), RuntimeValue::Float(2.0));
    assert_eq!(value(&session, "short"), RuntimeValue::Float(2.0));
    // The short opened on bar 5 at 100 is still open on bar 6, where the close is 90.
    assert_eq!(value(&session, "entry"), RuntimeValue::String("S".into()));
    assert_eq!(value(&session, "held"), RuntimeValue::Float(200.0));
    // 20 of open profit on the 1020 the first trade realized.
    assert!((value(&session, "open_pct").number().unwrap() - 20.0 / 1020.0 * 100.0).abs() < 1e-9);
    let flat = run_strategy(
        "entry = strategy.position_entry_name\nheld = strategy.opentrades.capital_held\nnone_long = strategy.max_contracts_held_long",
        &STRATEGY_PRICES[..1],
    );
    assert_eq!(value(&flat, "entry"), RuntimeValue::String(String::new()));
    assert_eq!(value(&flat, "held"), RuntimeValue::Float(0.0));
    assert_eq!(value(&flat, "none_long"), RuntimeValue::Float(0.0));
}

#[test]
fn the_account_currency_is_the_strategys_or_the_symbols() {
    let symbols = run_strategy(
        "currency = strategy.account_currency",
        &STRATEGY_PRICES[..2],
    );
    assert_eq!(
        value(&symbols, "currency"),
        RuntimeValue::String("USD".into())
    );
    let program = compiler::compile(
        "//@version=6\nstrategy(\"S\", currency = currency.EUR)\ncode = strategy.account_currency",
        Limits::default(),
        &NoLibraries,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    assert!(session.evaluate(&bars(2)).is_ok());
    assert_eq!(value(&session, "code"), RuntimeValue::String("EUR".into()));
}

#[test]
fn order_comments_and_trade_excursions_are_readable_per_trade() {
    let source = "//@version=6\n\
        strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 1)\n\
        if bar_index == 0\n    strategy.entry(\"L\", strategy.long, comment = \"go\")\n\
        if bar_index == 2\n    strategy.close(\"L\", comment = \"done\")\n\
        if bar_index == 4\n    strategy.entry(\"S\", strategy.short, comment = \"fade\")\n\
        entry_comment = strategy.closedtrades.entry_comment(0)\n\
        exit_comment = strategy.closedtrades.exit_comment(0)\n\
        runup = strategy.closedtrades.max_runup(0)\n\
        runup_pct = strategy.closedtrades.max_runup_percent(0)\n\
        drawdown = strategy.closedtrades.max_drawdown(0)\n\
        drawdown_pct = strategy.closedtrades.max_drawdown_percent(0)\n\
        missing_comment = strategy.closedtrades.entry_comment(9)\n\
        open_comment = strategy.opentrades.entry_comment(0)\n\
        open_runup = strategy.opentrades.max_runup(0)\n\
        open_drawdown_pct = strategy.opentrades.max_drawdown_percent(0)\n\
        no_open = strategy.opentrades.max_runup(3)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session
        .evaluate(&flat_bars(&STRATEGY_PRICES[..7]))
        .expect("runs");
    let text = |name: &str| value(&session, name);
    assert_eq!(text("entry_comment"), RuntimeValue::String("go".into()));
    assert_eq!(text("exit_comment"), RuntimeValue::String("done".into()));
    // Long from 100, the bars reached 111 and 99 before it closed at the open of the next bar.
    assert_eq!(text("runup"), RuntimeValue::Float(11.0));
    assert_eq!(text("drawdown"), RuntimeValue::Float(1.0));
    assert!((text("runup_pct").number().unwrap() - 11.0).abs() < 1e-9);
    assert!((text("drawdown_pct").number().unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(text("missing_comment"), RuntimeValue::Na);
    // The short from 100 is open: it fell to 89 and rose to 101.
    assert_eq!(text("open_comment"), RuntimeValue::String("fade".into()));
    assert_eq!(text("open_runup"), RuntimeValue::Float(11.0));
    assert!((text("open_drawdown_pct").number().unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(text("no_open"), RuntimeValue::Na);
}

#[test]
fn an_exit_picks_its_comment_by_the_level_that_filled_it() {
    let source = "//@version=6\n\
        strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 1)\n\
        if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
        if bar_index == 1\n    strategy.exit(\"X\", \"L\", limit = 105, stop = 95, comment = \"plain\", comment_profit = \"target\", comment_loss = \"stopped\")\n\
        comment_text = strategy.closedtrades.exit_comment(0)";
    let session = {
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        // Bar 2 reaches 106 (the target) before it falls anywhere near the stop.
        let mut bars = flat_bars(&[100.0, 100.0, 100.0]);
        bars[2].high = 106.0;
        bars[2].open = 100.0;
        session.evaluate(&bars).expect("runs");
        session
    };
    assert_eq!(
        value(&session, "comment_text"),
        RuntimeValue::String("target".into())
    );
}

#[test]
fn an_entry_and_an_exit_called_on_the_same_bar_both_stand() {
    // No `position_size` guard: the exit is called on the bar that places the entry, and on every
    // bar after it. Placing the exit used to cancel the pending entry.
    let source = "//@version=6\n\
        strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 1)\n\
        if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
        strategy.exit(\"X\", \"L\", limit = 105, stop = 95)\n\
        closed = strategy.closedtrades\n\
        exit_at = strategy.closedtrades.exit_price(0)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    // The entry fills at the open of bar 1; bar 2 reaches the 105 target.
    let mut bars = flat_bars(&[100.0, 100.0, 100.0]);
    bars[2].high = 106.0;
    session.evaluate(&bars).expect("runs");
    assert_eq!(value(&session, "closed"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "exit_at"), RuntimeValue::Float(105.0));
}

#[test]
fn gross_loss_percent_is_the_losses_over_the_initial_capital() {
    let session = run_strategy("pct = strategy.grossloss_percent", &STRATEGY_PRICES);
    // 40 of loss on 1000.
    assert!((value(&session, "pct").number().unwrap() - 4.0).abs() < 1e-9);
}

/// Runs a strategy `body` (after its declaration, 1 unit per entry) over bars at `prices`.
fn run_priced_strategy(declaration: &str, body: &str, prices: &[f64]) -> Session {
    let source = format!("//@version=6\n{declaration}\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    if let Err(error) = session.evaluate(&flat_bars(prices)) {
        panic!("{error:?}");
    }
    session
}

const ONE_UNIT: &str = "strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 1)";

#[test]
fn default_entry_qty_is_what_an_entry_would_get_at_a_price() {
    let cash = run_priced_strategy(
        "strategy(\"S\", default_qty_type = strategy.cash, default_qty_value = 500)",
        "qty = strategy.default_entry_qty(50)\nnone = strategy.default_entry_qty(na)",
        &[100.0, 100.0],
    );
    assert_eq!(value(&cash, "qty"), RuntimeValue::Float(10.0));
    assert_eq!(value(&cash, "none"), RuntimeValue::Na);
    let fixed = run_priced_strategy(
        "strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 3)",
        "qty = strategy.default_entry_qty(close)",
        &[100.0, 100.0],
    );
    assert_eq!(value(&fixed, "qty"), RuntimeValue::Float(3.0));
}

#[test]
fn a_drawdown_rule_closes_the_position_and_ends_the_orders() {
    let session = run_priced_strategy(
        ONE_UNIT,
        "strategy.risk.max_drawdown(30, strategy.cash)\n\
         strategy.entry(\"L\", strategy.long)\n\
         size = strategy.position_size\ncount = strategy.closedtrades",
        &[100.0, 100.0, 100.0, 60.0, 60.0, 60.0, 60.0],
    );
    // The entry fills at 100 on bar 1; bar 3 closes 40 lower, past the 30 limit, so the position
    // is closed there and the entries of the later bars are ignored.
    assert_eq!(value(&session, "size"), RuntimeValue::Float(0.0));
    assert_eq!(value(&session, "count"), RuntimeValue::Int(1));
    assert_eq!(session.working.broker.closed_trades[0].exit_price, 60.0);
}

#[test]
fn the_direction_rule_keeps_a_strategy_long_only() {
    let session = run_priced_strategy(
        ONE_UNIT,
        "strategy.risk.allow_entry_in(strategy.direction.long)\n\
         if bar_index == 0\n    strategy.entry(\"S\", strategy.short)\n\
         if bar_index == 2\n    strategy.entry(\"L\", strategy.long)\n\
         size = strategy.position_size",
        &[100.0; 5],
    );
    assert_eq!(value(&session, "size"), RuntimeValue::Float(1.0));
    assert_eq!(session.working.broker.open_trades[0].entry_id, "L");
}

#[test]
fn a_position_size_rule_trims_the_entries() {
    let session = run_priced_strategy(
        "strategy(\"S\", default_qty_type = strategy.fixed, default_qty_value = 4, pyramiding = 3)",
        "strategy.risk.max_position_size(5)\n\
         if bar_index == 0\n    strategy.entry(\"A\", strategy.long)\n\
         if bar_index == 1\n    strategy.entry(\"B\", strategy.long)\n\
         size = strategy.position_size",
        &[100.0; 5],
    );
    assert_eq!(value(&session, "size"), RuntimeValue::Float(5.0));
}

#[test]
fn a_currency_pairs_daily_order_limit_lasts_until_17_00_new_york() {
    use degenview_market_core::market::bucket::Grid;
    const HOUR: i64 = 3_600_000;
    // Hourly bars from Sunday 6 December 2026, 17:00 New York (22:00 UTC, five hours ahead), which
    // is Monday's first: midnight UTC at 19:00 cuts nothing, and 17:00 on Monday starts Tuesday's.
    let sunday_open = (20_793 * 24 + 22) * HOUR;
    let bars: Vec<Kline> = (0..27)
        .map(|index| Kline {
            open_time: sunday_open + index * HOUR,
            close_time: sunday_open + (index + 1) * HOUR - 1,
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.0,
            volume: 1.0,
        })
        .collect();
    let source = format!(
        "//@version=6\n{ONE_UNIT}\nstrategy.risk.max_intraday_filled_orders(1)\n\
         strategy.entry(\"L\", strategy.long)\ncount = strategy.closedtrades"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        kind: "forex".to_owned(),
        grid: Grid::Forex,
        ..SymbolInfo::default()
    };
    let count_after = |bars: &[Kline]| {
        let mut session = Session::new(
            program.clone(),
            HashMap::new(),
            Limits::default(),
            None,
            symbol.clone(),
            None,
            None,
        );
        session.evaluate(bars).expect("runs");
        value(&session, "count")
    };
    // Monday's one order is filled and closed by the rule; the rest of the day, past midnight UTC
    // too, takes no more. The bar of 17:00 on Monday is Tuesday's: its entry fills on the next one,
    // and the rule closes that trade at the bar after.
    assert_eq!(count_after(&bars[..24]), RuntimeValue::Int(1));
    assert_eq!(count_after(&bars), RuntimeValue::Int(2));
}

#[test]
fn an_oca_group_cancels_the_orders_that_did_not_fill() {
    let session = run_priced_strategy(
        ONE_UNIT,
        "if bar_index == 0\n\
         \x20   strategy.entry(\"A\", strategy.long, limit = 95, oca_name = \"g\", oca_type = strategy.oca.cancel)\n\
         \x20   strategy.entry(\"B\", strategy.long, limit = 80, oca_name = \"g\", oca_type = strategy.oca.cancel)\n\
         size = strategy.position_size",
        // Bar 2 reaches A's limit; bar 4 would reach B's if it were still there.
        &[100.0, 100.0, 94.0, 94.0, 79.0, 79.0],
    );
    assert_eq!(value(&session, "size"), RuntimeValue::Float(1.0));
    assert_eq!(session.working.broker.open_trades.len(), 1);
}

#[test]
fn the_risk_and_oca_arguments_the_chart_cannot_honour_are_warned_about() {
    let codes = diagnostic_codes(
        "strategy.risk.max_drawdown(10, strategy.percent_of_equity, alert_message = \"stop\")\n\
         strategy.risk.allow_entry_in(strategy.direction.long)\n\
         strategy.entry(\"L\", strategy.long, oca_name = \"g\", oca_type = strategy.oca.reduce)",
    );
    assert!(
        !codes.contains(&"PINE7002".to_owned()),
        "risk rules are enforced now: {codes:?}"
    );
    assert_eq!(
        codes.iter().filter(|c| *c == "PINE7001").count(),
        1,
        "only the alert message: {codes:?}"
    );
}

fn input_schema(body: &str) -> crate::compiler::program::InputSchema {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    program.input_schema
}

#[test]
fn a_positional_input_argument_is_read_in_its_place() {
    use crate::compiler::program::InputValue;
    let schema = input_schema(
        "length = input.int(14, \"Length\", 1, 200, 2, \"How many bars\", \"row\", \"Settings\", true)\n\
         plot(length)",
    );
    let input = &schema.inputs[0];
    assert_eq!(input.default_value, InputValue::Int(14));
    assert_eq!(input.title.as_deref(), Some("Length"));
    assert_eq!(
        (input.min_value, input.max_value, input.step),
        (Some(1.0), Some(200.0), Some(2.0))
    );
    assert_eq!(input.tooltip.as_deref(), Some("How many bars"));
    assert_eq!(input.inline.as_deref(), Some("row"));
    assert_eq!(input.group.as_deref(), Some("Settings"));
    assert!(input.confirm);
}

#[test]
fn options_in_the_third_place_make_a_choice() {
    use crate::compiler::program::InputValue;
    let schema = input_schema(
        "mode = input.int(2, \"Mode\", [1, 2, 3], \"which\")\n\
         kind = input.string(\"b\", \"Kind\", [\"a\", \"b\"])\nplot(mode)",
    );
    assert_eq!(
        schema.inputs[0].options,
        Some(vec![
            InputValue::Int(1),
            InputValue::Int(2),
            InputValue::Int(3)
        ])
    );
    assert_eq!(schema.inputs[0].min_value, None);
    assert_eq!(schema.inputs[0].tooltip.as_deref(), Some("which"));
    assert_eq!(schema.inputs[1].options.as_ref().map(Vec::len), Some(2));
}

#[test]
fn the_input_kinds_that_were_plain_strings_and_floats_have_their_own_control() {
    use crate::compiler::program::{InputControl, InputValue};
    let schema = input_schema(
        "level = input.price(100.5, \"Level\")\n\
         pair = input.symbol(\"BINANCE:BTCUSDT\", \"Symbol\")\n\
         frame = input.timeframe(\"60\", \"Timeframe\")\n\
         picked = input.timeframe(\"D\", \"Options\", [\"D\", \"W\"])\n\
         hours = input.session(\"0930-1600\", \"Session\")\n\
         notes = input.text_area(\"hello\", \"Notes\", \"free text\", \"Group\")\n\
         generic = input(3.5, \"Generic\")\n\
         plot(level)",
    );
    let found = |id: &str| schema.inputs.iter().find(|i| i.id == id).unwrap();
    assert_eq!(found("level").control, InputControl::Price);
    assert_eq!(found("level").kind, crate::syntax::token::ValueType::Float);
    assert_eq!(found("level").default_value, InputValue::Float(100.5));
    assert_eq!(found("pair").control, InputControl::Symbol);
    assert_eq!(found("frame").control, InputControl::Timeframe);
    assert_eq!(found("picked").options.as_ref().map(Vec::len), Some(2));
    assert_eq!(found("hours").control, InputControl::Session);
    assert_eq!(found("notes").control, InputControl::TextArea);
    assert_eq!(found("notes").tooltip.as_deref(), Some("free text"));
    assert_eq!(found("notes").group.as_deref(), Some("Group"));
    assert_eq!(found("generic").control, InputControl::Standard);
    assert_eq!(
        found("generic").kind,
        crate::syntax::token::ValueType::Float,
        "from its default"
    );
}

#[test]
fn the_new_input_functions_return_their_defaults_typed() {
    let session = run(
        "level = input.price(100.5, \"Level\")\n\
         pair = input.symbol(\"BINANCE:BTCUSDT\", \"Symbol\")\n\
         frame = input.timeframe(\"60\", \"Timeframe\")\n\
         hours = input.session(\"0930-1600\", \"Session\")\n\
         notes = input.text_area(\"hello\\nthere\", \"Notes\")\n\
         doubled = level * 2",
        2,
    );
    assert_eq!(value(&session, "level"), RuntimeValue::Float(100.5));
    assert_eq!(value(&session, "doubled"), RuntimeValue::Float(201.0));
    assert_eq!(
        value(&session, "pair"),
        RuntimeValue::String("BINANCE:BTCUSDT".into())
    );
    assert_eq!(value(&session, "frame"), RuntimeValue::String("60".into()));
    assert_eq!(
        value(&session, "hours"),
        RuntimeValue::String("0930-1600".into())
    );
    assert_eq!(
        value(&session, "notes"),
        RuntimeValue::String("hello\nthere".into())
    );
}

#[test]
fn the_input_arguments_that_change_nothing_are_warned_about() {
    let codes = diagnostic_codes(
        "a = input.int(1, \"A\", display = display.none)\n\
         b = input.text_area(\"x\", \"B\", active = close > open)\nplot(a)",
    );
    // `display` is honoured: the legend lists inputs by it.
    assert_eq!(
        codes.iter().filter(|c| *c == "PINE7001").count(),
        1,
        "{codes:?}"
    );
}

/// TradingView keeps a block's input apart from the global of the same name: the probe
/// `len = input.int(1)` / `if … len = input.int(2)` reads 1 outside the block and 2 inside.
#[test]
fn inputs_declared_under_one_name_keep_their_own_values() {
    use crate::compiler::program::InputValue;
    let body = "len = input.int(1, \"Global\")\n\
                inner = 0\n\
                if close > 0\n    len = input.int(2, \"Block\")\n    inner := len\n\
                other = 0\n\
                if close > 0\n    len = input.int(3, \"Sibling\")\n    other := len";
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(1)");
    let schema = input_schema(&format!("{body}\nplot(1)"));
    let ids: Vec<&str> = schema
        .inputs
        .iter()
        .map(|input| input.id.as_str())
        .collect();
    assert_eq!(ids, ["len", "len#1", "len#2"]);

    let session = run(body, 3);
    assert_eq!(value(&session, "len"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "inner"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "other"), RuntimeValue::Int(3));

    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    let edited = HashMap::from([("len#1".to_owned(), InputValue::Int(20))]);
    let mut session = Session::new(
        program,
        edited,
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(3)).unwrap();
    assert_eq!(value(&session, "len"), RuntimeValue::Int(1));
    assert_eq!(value(&session, "inner"), RuntimeValue::Int(20));
    assert_eq!(value(&session, "other"), RuntimeValue::Int(3));
}

/// A global's saved value is found by its name, and a block's input is always numbered.
#[test]
fn a_global_input_keeps_its_name_when_a_block_declares_it_first() {
    let body = "if close > 0\n    len = input.int(2, \"Block\")\n\
                len = input.int(1, \"Global\")\n\
                plot(len)";
    let schema = input_schema(body);
    let ids: Vec<(&str, Option<&str>)> = schema
        .inputs
        .iter()
        .map(|input| (input.id.as_str(), input.title.as_deref()))
        .collect();
    assert_eq!(ids, [("len#1", Some("Block")), ("len", Some("Global"))]);
}

/// An `input.*` call inside another call or expression is a setting too, in source order beside
/// the declared ones, and reads its value (it used to give `na` and no setting).
#[test]
fn an_input_called_inside_an_expression_is_a_setting() {
    use crate::compiler::program::InputValue;
    let body = "a = input.int(2, \"First\")\n\
                smooth = ta.sma(close, input.int(3, \"Length\"))\n\
                shown = math.abs(input.float(-1.5)) + a\n\
                plot(smooth * input.float(2.0, \"Scale\"))";
    let schema = input_schema(body);
    let inputs: Vec<(&str, Option<&str>, &str)> = schema
        .inputs
        .iter()
        .map(|input| (input.id.as_str(), input.title.as_deref(), input.label()))
        .collect();
    assert_eq!(
        inputs,
        [
            ("a", Some("First"), "First"),
            ("input.int#1", Some("Length"), "Length"),
            ("input.float#1", None, "input.float"),
            ("input.float#2", Some("Scale"), "Scale"),
        ]
    );

    let session = run(body, 5);
    assert_eq!(value(&session, "shown"), RuntimeValue::Float(3.5));
    let plotted =
        &super::ta_reference::plots(&format!("//@version=6\nindicator(\"T\")\n{body}"), 5)[0];
    assert!(
        plotted[4].is_some_and(f64::is_finite),
        "the plot holds a value: {plotted:?}"
    );

    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    let edited = HashMap::from([("input.float#1".to_owned(), InputValue::Float(-10.0))]);
    let mut session = Session::new(
        program,
        edited,
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(5)).unwrap();
    assert_eq!(value(&session, "shown"), RuntimeValue::Float(12.0));
}

/// Inputs called in a function, a loop or a block are settings too, numbered among their kind.
#[test]
fn an_input_in_a_function_or_loop_is_a_setting() {
    let body = "scaled(x) => x * input.int(4, \"Factor\")\n\
                total = 0\n\
                for i = 1 to 2\n    total += input.int(10, \"Step\")\n\
                plot(scaled(1))";
    let schema = input_schema(body);
    let ids: Vec<&str> = schema
        .inputs
        .iter()
        .map(|input| input.id.as_str())
        .collect();
    assert_eq!(ids, ["input.int#1", "input.int#2"]);
    let session = run(&format!("{body}\n"), 3);
    assert_eq!(value(&session, "total"), RuntimeValue::Int(20));
}

fn active_inputs(body: &str) -> crate::compiler::program::InputSchema {
    input_schema(&format!("{body}\nplot(1)"))
}

#[test]
fn active_follows_the_input_its_block_sees_when_names_repeat() {
    use crate::compiler::program::InputValue;
    let schema = active_inputs(
        "use = input.bool(false, \"Global\")\n\
         if close > 0\n    use = input.bool(true, \"Block\")\n    \
         n = input.int(5, \"N\", active = use)\n\
         m = input.int(6, \"M\", active = use)",
    );
    let active = |title: &str, values: &HashMap<String, InputValue>| {
        let input = schema
            .inputs
            .iter()
            .find(|i| i.title.as_deref() == Some(title))
            .unwrap();
        schema.is_active(input, values)
    };
    let none = HashMap::new();
    assert!(active("N", &none), "the block's checkbox is on");
    assert!(!active("M", &none), "the global one is off");
    let block_off = HashMap::from([("use#1".to_owned(), InputValue::Bool(false))]);
    assert!(!active("N", &block_off));
}

/// A value saved for a block's input must not turn into a global's when one of its name is
/// declared later.
#[test]
fn declaring_a_global_moves_no_saved_value_of_a_blocks_input() {
    let block = "if close > 0\n    len = input.int(2, \"Block\")\n    plot(len)";
    let id_of = |body: &str| {
        input_schema(body)
            .inputs
            .into_iter()
            .find(|input| input.title.as_deref() == Some("Block"))
            .expect("the block's input")
            .id
    };
    let with_global = format!("len = input.int(1, \"Global\")\n{block}\nplot(len)");
    assert_eq!(id_of(block), id_of(&with_global));
}

#[test]
fn active_does_not_follow_an_input_a_tuple_or_a_local_hides() {
    for hidden in ["[on, other] = [false, 0]", "on = close > 0"] {
        let schema = active_inputs(&format!(
            "const bool off = false\n\
             on = input.bool(true, \"On\")\n\
             if close > 0\n    {hidden}\n    n = input.int(5, \"N\", active = on)"
        ));
        let n = schema.inputs.iter().find(|i| i.label() == "N").expect("N");
        assert_eq!(n.active, None, "{hidden}");
    }
}

/// An `if` or `switch` used for its value holds inputs like any other.
#[test]
fn an_input_in_a_block_used_for_its_value_has_its_value() {
    let body = "picked = if true\n    n = input.int(7, \"If\")\n    n\n\
                chosen = switch\n    true =>\n        m = input.int(8, \"Switch\")\n        m\n\
                enum Kind\n    a\n    b\n\
                word = if true\n    k = input.enum(Kind.b, \"Enum\")\n    str.tostring(k)";
    let source = format!(
        "//@version=6\nindicator(\"T\")\nenum Kind\n    a\n    b\n{}\nplot(1)",
        body.replace("enum Kind\n    a\n    b\n", "")
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let labels: Vec<&str> = program
        .input_schema
        .inputs
        .iter()
        .map(|i| i.label())
        .collect();
    assert_eq!(labels, ["If", "Switch", "Enum"]);
    let mut session = Session::new(
        program,
        std::collections::HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(3)).unwrap();
    assert_eq!(value(&session, "picked"), RuntimeValue::Int(7));
    assert_eq!(value(&session, "chosen"), RuntimeValue::Int(8));
}

/// An input named like a namespace takes nothing from the namespace's constants.
#[test]
fn active_reads_a_namespaces_constant_though_an_input_has_the_namespaces_name() {
    use crate::compiler::program::InputValue;
    let schema = active_inputs(
        "size = input.string(size.small, \"Size\", options = [size.small, size.normal])\n\
         n = input.int(5, \"N\", active = size == size.small)",
    );
    let n = schema.inputs.iter().find(|i| i.id == "n").expect("n");
    assert!(schema.is_active(n, &HashMap::new()));
    let other = HashMap::from([("size".to_owned(), InputValue::String("normal".into()))]);
    assert!(!schema.is_active(n, &other));
}

#[test]
fn active_greys_an_input_out_by_other_inputs_and_constants() {
    use crate::compiler::program::InputValue;
    use std::collections::HashMap;
    let schema = active_inputs(
        "const bool debug = false\n\
         custom = input.bool(false, \"Custom\")\n\
         mode = input.string(\"Fast\", \"Mode\", options = [\"Fast\", \"Slow\"])\n\
         always = input.int(1, \"Always\", active = true)\n\
         never = input.int(1, \"Never\", active = false)\n\
         by_switch = input.int(2, \"By switch\", active = custom)\n\
         by_not = input.int(3, \"By not\", active = not custom)\n\
         by_mode = input.int(4, \"By mode\", active = mode == \"Slow\" and not debug)\n\
         by_constant = input.int(5, \"By constant\", active = debug)\n\
         by_ternary = input.int(6, \"By ternary\", active = custom ? mode == \"Slow\" : true)",
    );
    let active = |id: &str, values: &HashMap<String, InputValue>| {
        let input = schema.inputs.iter().find(|i| i.id == id).unwrap();
        schema.is_active(input, values)
    };
    let none = HashMap::new();
    assert!(active("always", &none) && active("custom", &none) && active("mode", &none));
    assert!(!active("never", &none) && !active("by_constant", &none));
    assert!(!active("by_switch", &none) && active("by_not", &none));
    assert!(!active("by_mode", &none) && active("by_ternary", &none));

    let edited = HashMap::from([
        ("custom".to_owned(), InputValue::Bool(true)),
        ("mode".to_owned(), InputValue::String("Slow".into())),
    ]);
    assert!(active("by_switch", &edited) && !active("by_not", &edited));
    assert!(active("by_mode", &edited), "`not debug` is a constant true");
    assert!(
        !active("by_constant", &edited),
        "`debug` is a constant and stays false"
    );
    assert!(active("by_ternary", &edited));
    assert!(
        !active("never", &edited),
        "nothing re-enables a constant false"
    );
}

#[test]
fn active_compares_numbers_and_follows_a_chain_of_inputs() {
    use crate::compiler::program::InputValue;
    use std::collections::HashMap;
    let schema = active_inputs(
        "length = input.int(10, \"Length\")\n\
         smooth = input.bool(true, \"Smooth\", active = length > 5)\n\
         factor = input.float(2.0, \"Factor\", active = smooth)",
    );
    let factor = &schema.inputs[2];
    assert!(schema.is_active(factor, &HashMap::new()));
    let short = HashMap::from([("length".to_owned(), InputValue::Int(3))]);
    assert!(
        schema.is_active(factor, &short),
        "`smooth` still holds true: a greyed-out input keeps its value"
    );
    let switched_off = HashMap::from([("smooth".to_owned(), InputValue::Bool(false))]);
    assert!(!schema.is_active(factor, &switched_off));
    assert!(!schema.is_active(&schema.inputs[1], &short));
}

#[test]
fn active_is_found_by_position_and_on_enum_inputs() {
    let schema = active_inputs(
        "enum Side\n    left\n    right\n\
         on = input.bool(false, \"On\")\n\
         length = input.int(14, \"Length\", 1, 100, 1, \"tip\", \"row\", \"Group\", false, display.all, on)\n\
         side = input.enum(Side.left, \"Side\", active = on)",
    );
    let values = std::collections::HashMap::new();
    assert!(!schema.is_active(&schema.inputs[1], &values));
    assert!(!schema.is_active(&schema.inputs[2], &values));
}

#[test]
fn an_active_the_settings_cannot_know_is_warned_about_and_stays_editable() {
    for condition in [
        "close > open",
        "later",
        "array.size(array.new_int()) > 0",
        "1",
        "na",
    ] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\n\
             a = input.int(1, \"A\", active = {condition})\n\
             later = input.bool(true)\nplot(a)"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        let warnings: Vec<_> = program
            .diagnostics
            .iter()
            .filter(|d| d.code == "PINE7001")
            .collect();
        assert_eq!(warnings.len(), 1, "{condition}: {:?}", program.diagnostics);
        assert!(
            warnings[0].message.contains("`active` is ignored"),
            "{}",
            warnings[0].message
        );
        let input = &program.input_schema.inputs[0];
        assert!(input.active.is_none());
        assert!(
            program
                .input_schema
                .is_active(input, &std::collections::HashMap::new())
        );
    }
    let honoured = compiler::compile(
        "//@version=6\nindicator(\"T\")\non = input.bool(true)\n\
         a = input.int(1, \"A\", active = on)\nplot(a)",
        Limits::default(),
        &NoLibraries,
    );
    assert!(
        honoured.diagnostics.iter().all(|d| d.code != "PINE7001"),
        "{:?}",
        honoured.diagnostics
    );
}

/// `indicator(scale = ...)` compiled and run over a few bars.
fn with_scale(declaration: &str) -> (compiler::program::CompiledProgram, Session) {
    let source = format!("//@version=6\nindicator(\"T\"{declaration})\nplot(close)\n");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program.clone(),
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(5)).expect("the script runs");
    (program, session)
}

#[test]
fn hline_linewidth_is_not_reported_as_ignored() {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\n\
         hline(0, \"L\", color = color.green, linestyle = hline.style_solid, linewidth = 3)",
        Limits::default(),
        &NoLibraries,
    );
    assert!(
        program
            .diagnostics
            .iter()
            .all(|d| !d.message.contains("linewidth")),
        "{:?}",
        program.diagnostics
    );
}
#[test]
fn scale_none_is_honoured_and_the_other_scales_are_still_warned_about() {
    let (program, session) = with_scale(", overlay = true, scale = scale.none");
    assert!(
        program.diagnostics.iter().all(|d| d.code != "PINE7001"),
        "{:?}",
        program.diagnostics
    );
    assert!(program.declaration.scale_none);
    assert!(session.output().scale_none, "the output carries it");
    for scale in ["scale.left", "scale.right"] {
        let (program, session) = with_scale(&format!(", overlay = true, scale = {scale}"));
        let warnings: Vec<_> = program
            .diagnostics
            .iter()
            .filter(|d| d.code == "PINE7001")
            .collect();
        assert_eq!(warnings.len(), 1, "{scale}: {:?}", program.diagnostics);
        assert!(
            warnings[0].message.contains("scale"),
            "{}",
            warnings[0].message
        );
        assert!(!program.declaration.scale_none);
        assert!(!session.output().scale_none);
    }
}

#[test]
fn scale_none_only_means_something_for_an_overlay() {
    // A script with its own pane has its own axis already: the argument is warned about.
    let (program, session) = with_scale(", scale = scale.none");
    let warnings: Vec<_> = program
        .diagnostics
        .iter()
        .filter(|d| d.code == "PINE7001")
        .collect();
    assert_eq!(warnings.len(), 1, "{:?}", program.diagnostics);
    assert!(
        warnings[0].message.contains("overlay"),
        "{}",
        warnings[0].message
    );
    assert!(!program.declaration.scale_none);
    assert!(!session.output().scale_none);
    let (program, session) = with_scale(", overlay = true");
    assert!(!program.declaration.scale_none);
    assert!(!session.output().scale_none);
    // The order of the arguments does not matter.
    let (program, _) = with_scale(", scale = scale.none, overlay = true");
    assert!(program.declaration.scale_none);
    assert!(program.diagnostics.iter().all(|d| d.code != "PINE7001"));
}

#[test]
fn constants_fold_comparisons_logic_and_ternaries() {
    let session = run(
        "const int n = 3\nconst bool big = n > 2 and not (n == 4)\n\
         const string word = big ? \"yes\" : \"no\"\n\
         x = input.bool(big)\ny = input.string(word)",
        2,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "y"), RuntimeValue::String("yes".into()));
}

#[test]
fn array_functions_take_the_reference_parameter_names() {
    let session = run(
        "a = array.from(1, 3, 5, 7)\nb = array.from(9)\n\
         index = array.binary_search(a, val = 5)\n\
         second_largest = array.max(a, nth = 1)\n\
         third_smallest = a.min(2)\n\
         array.concat(id1 = a, id2 = b)\n\
         size = array.size(a)\n\
         cov = array.covariance(id1 = array.from(1, 2, 3), id2 = array.from(3, 2, 1))",
        2,
    );
    assert_eq!(value(&session, "index"), RuntimeValue::Int(2));
    assert_eq!(value(&session, "second_largest"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "third_smallest"), RuntimeValue::Float(5.0));
    assert_eq!(value(&session, "size"), RuntimeValue::Int(5));
    assert!(value(&session, "cov").number().unwrap() < 0.0);
}

/// `timeframe.change` keeps the open time of the bar each call site last ran on (TradingView,
/// probe R2): the bars here are a minute apart, so `"5"` opens a new bucket at bars 5, 10 and 15.
fn changes_counted(body: &str) -> RuntimeValue {
    let session = run(&format!("var int n = 0\n{body}"), 20);
    value(&session, "n")
}

#[test]
fn timeframe_change_is_false_on_the_first_run_of_a_call_site() {
    assert_eq!(
        changes_counted("n += timeframe.change(\"5\") ? 1 : 0"),
        RuntimeValue::Int(3),
        "bars 5, 10 and 15; bar 0 has no earlier call to compare with"
    );
}

#[test]
fn timeframe_change_in_a_branch_compares_with_the_last_bar_the_branch_ran_on() {
    // The branch runs on bars 0, 3, 6, ...: bars 6, 12 and 15 open a bucket that its previous run
    // was not in. Comparing with the chart's previous bar would only see bar 15.
    assert_eq!(
        changes_counted("if bar_index % 3 == 0\n    n += timeframe.change(\"5\") ? 1 : 0"),
        RuntimeValue::Int(3)
    );
}

#[test]
fn timeframe_change_in_the_untaken_side_of_a_ternary_or_and_does_not_run() {
    assert_eq!(
        changes_counted("n += (bar_index % 3 == 0 ? timeframe.change(\"5\") : false) ? 1 : 0"),
        RuntimeValue::Int(3)
    );
    assert_eq!(
        changes_counted("n += (bar_index % 3 == 0 and timeframe.change(\"5\")) ? 1 : 0"),
        RuntimeValue::Int(3)
    );
}

#[test]
fn timeframe_change_in_a_switch_arm_runs_only_when_the_arm_is_chosen() {
    assert_eq!(
        changes_counted(
            "n += switch\n    bar_index % 3 == 0 => timeframe.change(\"5\") ? 1 : 0\n    => 0"
        ),
        RuntimeValue::Int(3)
    );
}

#[test]
fn the_two_sides_of_an_if_else_keep_their_own_previous_bar() {
    let session = run(
        "var int even = 0\nvar int odd = 0\n\
         if bar_index % 2 == 0\n    even += timeframe.change(\"5\") ? 1 : 0\n\
         else\n    odd += timeframe.change(\"5\") ? 1 : 0",
        20,
    );
    // Even bars: 6, 10 and 16. Odd bars: 5, 11 and 15. A shared previous bar would see 5, 10, 15.
    assert_eq!(value(&session, "even"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "odd"), RuntimeValue::Int(3));
}

#[test]
fn two_call_sites_on_every_bar_do_not_share_their_previous_bar() {
    let session = run(
        "var int a = 0\nvar int b = 0\n\
         a += timeframe.change(\"5\") ? 1 : 0\nb += timeframe.change(\"5\") ? 1 : 0",
        20,
    );
    assert_eq!(value(&session, "a"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "b"), RuntimeValue::Int(3));
}

#[test]
fn a_function_calling_timeframe_change_has_one_previous_bar_per_calling_site() {
    let session = run(
        "var int even = 0\nvar int odd = 0\n\
         changed(tf) => timeframe.change(tf)\n\
         if bar_index % 2 == 0\n    even += changed(\"5\") ? 1 : 0\n\
         else\n    odd += changed(\"5\") ? 1 : 0",
        20,
    );
    assert_eq!(value(&session, "even"), RuntimeValue::Int(3));
    assert_eq!(value(&session, "odd"), RuntimeValue::Int(3));
}

#[test]
fn a_timeframe_change_in_a_loop_compares_every_run_with_the_previous_bar() {
    // TradingView, probe R2: 39 = 13 days x 3 iterations. The runs of one bar share the bar the
    // site ran on before it, so every iteration of a bar that opens a bucket reads true.
    assert_eq!(
        changes_counted("for i = 0 to 2\n    n += timeframe.change(\"5\") ? 1 : 0"),
        RuntimeValue::Int(9)
    );
}

/// TradingView keeps the opening time of the period the previous run fell in, by that run's own
/// timeframe, and compares it with this run's (probes R6, R8): bars are a minute apart here.
#[test]
fn a_timeframe_that_changes_between_runs_compares_the_periods_each_run_found() {
    // Even bars name 5-minute periods, odd bars 10-minute ones. The periods differ at bars 6 to 10
    // and 16 to 19; comparing the previous bar under the current timeframe would count two.
    assert_eq!(
        changes_counted("n += timeframe.change(bar_index % 2 == 0 ? \"5\" : \"10\") ? 1 : 0"),
        RuntimeValue::Int(9)
    );
}

#[test]
fn the_runs_of_a_bar_compare_with_what_the_last_run_of_the_previous_bar_found() {
    // The previous bar's last run named a 10-minute period, which both runs of this bar compare with.
    let session = run(
        "var int five = 0\nvar int ten = 0\n\
         for i = 0 to 1\n    changed = timeframe.change(i == 0 ? \"5\" : \"10\")\n    \
         five += i == 0 and changed ? 1 : 0\n    ten += i == 1 and changed ? 1 : 0",
        20,
    );
    assert_eq!(
        value(&session, "five"),
        RuntimeValue::Int(11),
        "bars 5-10 and 15-19"
    );
    assert_eq!(value(&session, "ten"), RuntimeValue::Int(1), "bar 10");
}

#[test]
fn an_empty_timeframe_is_the_charts_own() {
    // TradingView, probe R8: `""` changes on every bar after the first run.
    assert_eq!(
        changes_counted("n += timeframe.change(\"\") ? 1 : 0"),
        RuntimeValue::Int(19)
    );
}

/// `body` over the regular-session 30-minute bars of 9, 10 and 11 November 2026 on a US stock.
fn run_on_a_stock(body: &str) -> Session {
    // 9 Nov 2026 14:30 UTC, the New York open.
    let open = crate::time::calendar::make(2026, 11, 9, 14, 30, 0, 0).unwrap();
    run_over_sessions(open, &[0, 1, 2], body)
}

/// `body` over the 13 regular-session 30-minute bars of each of `days`, counted from the one whose
/// session opens at `open`.
fn run_over_sessions(open: i64, days: &[i64], body: &str) -> Session {
    const MINUTE_MS: i64 = 60_000;
    let data: Vec<Kline> = days
        .iter()
        .flat_map(|day| {
            (0..13).map(move |bar| open + day * 1_440 * MINUTE_MS + bar * 30 * MINUTE_MS)
        })
        .zip(bars(13 * days.len()))
        .map(|(open_time, bar)| Kline {
            open_time,
            close_time: open_time + 30 * MINUTE_MS,
            ..bar
        })
        .collect();
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        kind: "stock".to_owned(),
        grid: degenview_market_core::market::bucket::Grid::UsEquities,
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    session.fixed_bar_seconds = Some(1_800.0);
    session.evaluate(&data).expect("runs");
    session
}

#[test]
fn a_stocks_four_hour_periods_are_its_sessions() {
    // 09:30 and 13:30 New York open a period each day, not the UTC clock's four hours (TradingView,
    // probe R9: 35 over eighteen sessions).
    let session = run_on_a_stock("var int n = 0\nn += timeframe.change(\"240\") ? 1 : 0");
    assert_eq!(value(&session, "n"), RuntimeValue::Int(5));
}

#[test]
fn a_stocks_day_opens_with_its_session() {
    // The day and the session's first four hours both open at 09:30, so a call that names the day
    // before noon and four hours after changes only at 13:30 and at the next open (probe R9).
    let session = run_on_a_stock(
        "var int n = 0\n\
         n += timeframe.change(hour(time, \"America/New_York\") < 12 ? \"D\" : \"240\") ? 1 : 0",
    );
    assert_eq!(value(&session, "n"), RuntimeValue::Int(5));
}

#[test]
fn after_a_holiday_a_stocks_week_begins_with_the_first_day_that_trades() {
    // Monday 31 August to Friday 4 September 2026, then Tuesday 8 and Wednesday 9: the 7th is Labor
    // Day. The call names the day before noon and the week after, and is counted from the 8th. On
    // the 8th both periods open with that day's first bar, so noon is no change (TradingView,
    // probe Q2).
    let open = crate::time::calendar::make(2026, 8, 31, 13, 30, 0, 0).unwrap();
    let session = run_over_sessions(
        open,
        &[0, 1, 2, 3, 4, 8, 9],
        "var int n = 0\n\
         changed = timeframe.change(hour(time, \"America/New_York\") < 12 ? \"D\" : \"W\")\n\
         n += dayofmonth >= 8 and month == 9 and changed ? 1 : 0",
    );
    // The open of the 8th, the open of the 9th and noon of the 9th.
    assert_eq!(value(&session, "n"), RuntimeValue::Int(3));
}

#[test]
fn an_inputs_default_and_options_hold_the_type_its_function_declares() {
    use crate::compiler::program::InputValue;
    let schema = input_schema(
        "level = input.price(100, \"Level\")\n\
         ratio = input.float(2, \"Ratio\", options = [1, 2, 3])\n\
         plot(level + ratio)",
    );
    assert_eq!(schema.inputs[0].default_value, InputValue::Float(100.0));
    assert_eq!(schema.inputs[1].default_value, InputValue::Float(2.0));
    assert_eq!(
        schema.inputs[1].options,
        Some(vec![
            InputValue::Float(1.0),
            InputValue::Float(2.0),
            InputValue::Float(3.0)
        ])
    );
}

#[test]
fn confirm_takes_any_constant_that_is_true() {
    let schema = input_schema(
        "const bool ask = true\n\
         from = input.time(0, \"From\", confirm = ask)\n\
         plot(from)",
    );
    assert!(schema.inputs[0].confirm);
}

#[test]
fn an_input_declared_in_a_block_reads_its_value() {
    let session = run(
        "seen = 0\n\
         if bar_index >= 0\n    from = input.int(7, \"From\")\n    seen := from",
        2,
    );
    assert_eq!(value(&session, "seen"), RuntimeValue::Int(7));
}

#[test]
fn a_local_named_like_an_import_alias_leaves_the_librarys_calls_alone() {
    struct Lib;
    impl compiler::LibraryResolver for Lib {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Twice/1").then(|| {
                "//@version=6\nlibrary(\"Twice\")\nexport twice(float y) =>\n    y * 2\n\
                 export type P\n    float v = 1.0\n"
                    .to_owned()
            })
        }
    }
    // `lib` is a local of two functions, so both are renamed.
    let source = "//@version=6\nindicator(\"T\")\nimport user/Twice/1 as lib\n\
                  f() =>\n    lib = 1.0\n    lib.twice(lib) + lib.P.new().v\n\
                  g() =>\n    lib = 2.0\n    lib\n\
                  r = f() + g()\n";
    let program = compiler::compile(source, Limits::default(), &Lib);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(3)).expect("runs");
    assert_eq!(value(&session, "r"), RuntimeValue::Float(5.0));
}

#[test]
fn a_parameter_named_like_a_type_leaves_its_constructor_alone() {
    let session = run(
        "type level\n    float p = 2.0\n\
         f(level) =>\n    x = level.new()\n    x.p + level\n\
         g(level) =>\n    level\n\
         r = f(1.0) + g(2.0)",
        2,
    );
    assert_eq!(value(&session, "r"), RuntimeValue::Float(5.0));
}

/// The committed scripts are original work that must compile without a single diagnostic, warnings
/// included: none may call a stateful function where a bar can skip it (`CW10002` to `CW10004`).
#[test]
fn committed_scripts_have_no_diagnostics() {
    let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/corpus/scripts");
    let mut checked = 0;
    for kind in ["indicator", "strategy", "library"] {
        for entry in std::fs::read_dir(scripts.join(kind)).unwrap().flatten() {
            let source = std::fs::read_to_string(entry.path()).unwrap();
            let program = compiler::compile(&source, Limits::default(), &compiler::NoLibraries);
            assert!(
                program.diagnostics.is_empty(),
                "{}: {:?}",
                entry.path().display(),
                program.diagnostics
            );
            checked += 1;
        }
    }
    assert!(checked >= 3, "only {checked} committed scripts found");
}

/// The warnings read what the type checker knows and never change it: it also decides which method
/// a call runs, and so which calls run before their guard. A `var Zone z = na` stays untyped.
#[test]
fn a_method_of_an_object_declared_na_runs_only_behind_its_guard() {
    let session = run(
        "type Zone\n    float v\n\
         method val(Zone this) => this.v * 2\n\
         var Zone z = na\n\
         if bar_index == 3\n    z := Zone.new(close)\n\
         x = not na(z) ? z.val()[1] : -1.0\n",
        8,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Float(208.0));
}

/// A history of a call is run ahead of its guard only if running it there cannot fail. Reading a
/// field of an object that is `na` fails, whether the function reads it or an argument does.
#[test]
fn a_guarded_history_reading_a_field_is_not_run_ahead_of_its_guard() {
    const ZONE: &str = "type Zone\n    float v\n\
        method doubled(Zone this) => this.v * 2\n\
        twice(Zone this) => this.v * 2\n\
        var Zone z = na\n\
        if bar_index == 3\n    z := Zone.new(close)\n";
    for body in [
        "x = not na(z) ? twice(z)[1] : -1.0",
        "x = not na(z) ? ta.sma(z.v * 2, 1)[1] : -1.0",
        "x = not na(z) and twice(z)[1] > 0 ? 208.0 : -1.0",
    ] {
        let session = run(&format!("{ZONE}{body}\n"), 8);
        assert_eq!(value(&session, "x"), RuntimeValue::Float(208.0), "{body}");
    }
}

/// Builtin names and enum members are dotted too, and read no field: such a call still runs ahead,
/// so its history is the one it would have run on every bar.
#[test]
fn a_dotted_name_that_reads_no_field_does_not_keep_a_call_behind_its_guard() {
    let session = run(
        "enum Side\n    long\n    short\n\
         pick(Side side) => side == Side.long ? bar_index : -bar_index\n\
         last(float s) => s + math.pi - math.pi\n\
         x = bar_index % 2 == 1 ? pick(Side.long)[1] : -1\n\
         y = bar_index % 2 == 1 ? last(timeframe.multiplier + bar_index)[1] : -1.0\n",
        8,
    );
    assert_eq!(value(&session, "x"), RuntimeValue::Int(6));
    assert!(matches!(value(&session, "y"), RuntimeValue::Float(v) if v > 0.0));
}

/// TradingView, probe V7 (BTCUSDT 4h, 2026-11-21), the rows that differ from a plain "infinity is na".
#[test]
fn an_infinity_through_orderings_and_math_functions_matches_probe_v7() {
    let session = run(
        "zero = close - close\n\
         x = close / zero\n\
         nx = -close / zero\n\
         u4 = str.tostring(x > x) + str.tostring(x >= x) + str.tostring(x <= x) + str.tostring(nx < x) + str.tostring(nx > -1e300)\n\
         u4b = str.tostring(x == x) + str.tostring(x >= x) + str.tostring(nx <= x) + str.tostring(x != x) + str.tostring(nx < x) + str.tostring(x == nx)\n\
         u5a = str.tostring(math.abs(x) > 1e300) + str.tostring(math.sqrt(x) > 1e300) + str.tostring(math.exp(x) > 1e300) + str.tostring(math.floor(x) > 1e300)\n\
         u5b = str.tostring(math.round(x) > 1e300) + str.tostring(math.ceil(x) > 1e300) + str.tostring(math.pow(x, 2.0) > 1e300) + str.tostring(math.avg(x, 1.0) > 1e300)\n\
         u5c = str.tostring(math.sign(x) == 1) + str.tostring(math.sign(nx) == -1) + str.tostring(math.log(x) > 1e300) + str.tostring(math.exp(nx) == 0.0)\n\
         u8 = str.tostring(math.pow(2.0, x) > 1e300) + str.tostring(math.pow(x, 0.0) == 1.0)",
        3,
    );
    let text = |name: &str| match value(&session, name) {
        RuntimeValue::String(text) => text,
        other => panic!("{name}: {other:?}"),
    };
    let flags = |name: &str| text(name).replace("true", "T").replace("false", "F");
    assert_eq!(flags("u4"), "FFFTF");
    assert_eq!(flags("u4b"), "FFTFTF");
    assert_eq!(flags("u5a"), "TTTT");
    assert_eq!(flags("u5b"), "FTTT");
    assert_eq!(flags("u5c"), "TTTT");
    assert_eq!(flags("u8"), "TT");
}

#[test]
fn arrays_and_volume_format_print_as_on_tradingview() {
    let session = run(
        "a = array.from(1.5, 2.0, 3.25)\n\
         as_text = str.tostring(a)\n\
         formatted = str.tostring(array.from(1234.5, 99.0), format.volume)\n\
         patterned = str.tostring(array.from(1.23456789, 2.0), \"#.##\")\n\
         empty = str.tostring(array.new_float(0))\n\
         volume = str.tostring(551083.2, format.volume)\n\
         templated = str.format(\"{0} / {1}\", a, array.from(\"x\", \"y\"))\n",
        2,
    );
    for (name, text) in [
        ("as_text", "[1.5, 2, 3.25]"),
        ("formatted", "[1.235K, 99]"),
        ("patterned", "[1.23, 2]"),
        ("empty", "[]"),
        ("volume", "551.083K"),
        ("templated", "[1.5, 2.0, 3.25] / [x, y]"),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
}

/// What TradingView does with an `input.*` call that has no default, or that stands alone
/// (measured 2026-12-02, one probe each): a call without `defval` is an error wherever it is, and
/// one alone on a line of the script's own level is a syntax error; inside a block, loop or
/// function, or used for its value, it compiles.
#[test]
fn input_calls_without_a_default_or_alone_are_refused_as_on_tradingview() {
    let problems = |body: &str| -> Vec<(String, String)> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        compiler::compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .iter()
            .filter(|d| d.severity == crate::syntax::token::DiagnosticSeverity::Error)
            .map(|d| (d.code.clone(), d.message.clone()))
            .collect()
    };
    let missing = |function: &str| {
        vec![(
            "PINE3010".to_owned(),
            format!("No value assigned to the \"defval\" parameter in {function}()."),
        )]
    };
    // Without a default: bare, declared, inside another call, and in a block.
    assert_eq!(
        problems("input.source()\nplot(close)"),
        missing("input.source")
    );
    assert_eq!(
        problems("x = input.source()\nplot(x)"),
        missing("input.source")
    );
    assert_eq!(problems("plot(input.source())"), missing("input.source"));
    assert_eq!(problems("input.int()\nplot(close)"), missing("input.int"));
    assert_eq!(
        problems("plot(ta.sma(close, input.int()))"),
        missing("input.int")
    );
    assert_eq!(
        problems("if close > 0\n    input.int()\nplot(close)"),
        missing("input.int")
    );
    // A default that is not a constant.
    let series = problems("n = bar_index\nx = input.int(n)\nplot(x)");
    assert_eq!(series.len(), 1, "{series:?}");
    assert_eq!(series[0].0, "PINE3010");
    // Alone at the script's level, with a default: a syntax error.
    for body in [
        "input.int(5)\nplot(close)",
        "input.int(5, \"L\")\nplot(close)",
    ] {
        let found = problems(body);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert_eq!(found[0].0, "PINE3049", "{body}");
        assert!(found[0].1.starts_with("Incorrect usage of input function"));
    }
    // Compiles: used in an expression, alone in a block, loop or function, or as a block's value.
    for body in [
        "plot(close * input.float(1.5))",
        "if close > 0\n    input.int(4)\nplot(close)",
        "f() =>\n    input.int(5)\n    1\nplot(f())",
        "for i = 0 to 1\n    input.int(4)\nplot(close)",
        "x = 0\nx := if close > 0\n    input.int(4)\nplot(x)",
    ] {
        assert_eq!(problems(body), vec![], "{body}");
    }
    // An input alone in a block is still a setting.
    let schema = input_schema("if close > 0\n    input.int(4, \"Alone\")\nplot(close)");
    assert_eq!(schema.inputs.len(), 1);
}

fn error_list(source: &str) -> Vec<(String, String)> {
    compiler::compile(source, Limits::default(), &NoLibraries)
        .diagnostics
        .iter()
        .filter(|d| d.severity == crate::syntax::token::DiagnosticSeverity::Error)
        .map(|d| (d.code.clone(), d.message.clone()))
        .collect()
}

/// TradingView (probed 2026-12-02) refuses an exported function that contains an input call,
/// directly or through a function it calls, and one that reads a variable declared with an input.
#[test]
fn a_library_may_not_export_a_function_that_uses_an_input() {
    let library = |body: &str| error_list(&format!("//@version=6\nlibrary(\"L\")\n{body}"));
    assert_eq!(
        library("export f() =>\n    input.int(5, \"n\")\n"),
        [(
            "PINE3076".to_owned(),
            "Exported function \"f\" contains input call.".to_owned()
        )]
    );
    assert_eq!(
        library("h() =>\n    input.int(5, \"n\")\nexport g() =>\n    h()\n"),
        [(
            "PINE3076".to_owned(),
            "Exported function \"g\" contains input call.".to_owned()
        )]
    );
    assert_eq!(
        library("x = input.int(5, \"n\")\nexport g() =>\n    x\n"),
        [(
            "PINE3076".to_owned(),
            "The exported function \"g\" depends on the \"x\" input variable, which is not allowed."
                .to_owned()
        )]
    );
    // What uses no input is fine.
    assert_eq!(library("export f(float a) =>\n    a * 2\n"), []);
}

/// Settings are listed in the order their calls are written, also where the walk meets them in
/// another order (a `switch`'s conditions before its bodies).
#[test]
fn inputs_are_listed_in_source_order() {
    let schema = input_schema(
        "switch\n    close > input.float(1.0, \"A\") => input.int(10, \"B\")\n    \
         close > input.float(2.0, \"C\") => input.int(20, \"D\")\nplot(close)",
    );
    let titles: Vec<&str> = schema
        .inputs
        .iter()
        .map(|input| input.title.as_deref().unwrap_or(""))
        .collect();
    assert_eq!(titles, ["A", "B", "C", "D"]);
}

/// An input declared in the body of a function or loop has an id of its own kind, so it moves the
/// saved value of none that an `if` declares (those ids were all there was before).
#[test]
fn a_function_body_input_does_not_renumber_the_ifs() {
    let schema = input_schema(
        "f() =>\n    len = input.int(5, \"InFn\")\n    len\n\
         if close > 0\n    len = input.int(14, \"InIf\")\nplot(f())",
    );
    let ids: Vec<(&str, &str)> = schema
        .inputs
        .iter()
        .map(|input| (input.id.as_str(), input.title.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(ids, [("len#f1", "InFn"), ("len#1", "InIf")]);
}

#[test]
fn a_bare_input_is_refused_also_when_it_has_a_warning_of_its_own() {
    let found = error_list(
        "//@version=6\nindicator(\"T\")\ninput.int(5, \"L\", active = close > open)\nplot(close)",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "PINE3049");
}

#[test]
fn an_enum_input_without_a_default_says_so_like_the_others() {
    let found = error_list("//@version=6\nindicator(\"T\")\nx = input.enum()\nplot(close)");
    assert_eq!(
        found,
        [(
            "PINE3010".to_owned(),
            "No value assigned to the \"defval\" parameter in input.enum().".to_owned()
        )]
    );
}

/// An input called inside the script's own function reads its value, as one called outside it does.
#[test]
fn an_input_inside_a_function_reads_its_value() {
    let session = run(
        "f() =>\n    len = input.int(5, \"InFn\")\n    len\n\
         g() =>\n    ta.sma(close, input.int(3, \"InSma\"))\n\
         a = f()\nb = g()\nc = input.int(7, \"Out\")\n\
         for i = 1 to 2\n    c += input.int(1, \"InLoop\")",
        6,
    );
    assert_eq!(value(&session, "a"), RuntimeValue::Int(5));
    assert!(matches!(value(&session, "b"), RuntimeValue::Float(_)));
    assert_eq!(value(&session, "c"), RuntimeValue::Int(9));
}

#[test]
fn the_library_input_rule_follows_scope_and_names_the_function_once() {
    let library = |body: &str| error_list(&format!("//@version=6\nlibrary(\"L\")\n{body}"));
    // A parameter or a local named like a global input variable is not that variable.
    assert_eq!(
        library(
            "length = input.int(14, \"Length\")\nexport sma2(float src, int length) =>\n    ta.sma(src, length)\n"
        ),
        []
    );
    assert_eq!(
        library(
            "length = input.int(14, \"Length\")\nh() =>\n    length = 3\n    length\nexport g() =>\n    h()\n"
        ),
        []
    );
    // One error for a function that calls a helper with an input three times.
    let found = library("h() =>\n    input.int(5, \"n\")\nexport g() =>\n    h() + h() + h()\n");
    assert_eq!(found.len(), 1, "{found:?}");
    // A method called with dot syntax leads to its input.
    let found = library(
        "method helper(array<int> this) =>\n    input.int(5, \"n\")\nexport method m(array<int> a) =>\n    a.helper()\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "PINE3076");
}

/// An edited value reaches an input inside a function and one inside a loop.
#[test]
fn an_edited_value_reaches_inputs_inside_functions_and_loops() {
    use crate::compiler::program::InputValue;
    let body = "f() =>\n    len = input.int(5, \"InFn\")\n    len\n\
                a = f()\nc = input.int(7, \"Out\")\n\
                for i = 1 to 2\n    c += input.int(1, \"InLoop\")";
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let ids: Vec<&str> = program
        .input_schema
        .inputs
        .iter()
        .map(|input| input.id.as_str())
        .collect();
    assert_eq!(ids, ["len#f1", "c", "input.int#1"]);
    let edited = HashMap::from([
        ("len#f1".to_owned(), InputValue::Int(9)),
        ("input.int#1".to_owned(), InputValue::Int(4)),
    ]);
    let mut session = Session::new(
        program,
        edited,
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(3)).unwrap();
    assert_eq!(value(&session, "a"), RuntimeValue::Int(9));
    assert_eq!(value(&session, "c"), RuntimeValue::Int(15));
}

/// Read off TradingView's `array.join` on 2026-12-02.
#[test]
fn array_join_writes_floats_as_tradingview_does() {
    let session = run(
        "floats = array.join(array.from(2.0, 1.0 / 3.0, 1234567.891, 1e10, 1e-7, float(na), -0.5, 123456789.123456789), \";\")\n\
         ints = array.join(array.from(1234567, 2, int(na)), \";\")\n\
         words = array.join(array.from(\"a\", \"b\"), \";\")\n\
         none = array.join(array.new_float(0), \";\")\n",
        1,
    );
    for (name, text) in [
        (
            "floats",
            "2.0;0.3333333333333333;1234567.891;1.0E10;1.0E-7;NaN;-0.5;1.2345678912345679E8",
        ),
        ("ints", "1234567;2;NaN"),
        ("words", "a;b"),
        ("none", ""),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
}

#[test]
fn a_name_shared_with_a_builtin_means_the_nearest_declaration() {
    let session = run(
        "second = 5\nint inner = 0\nif true\n    second = second + 1\n    inner := second\n\
         f(low) =>\n    float r = 0\n    if true\n        low = low * 2\n        r := low\n    r\n\
         int counted = 0\nfor hour = 1 to 3\n    if true\n        hour = hour * 10\n        counted += hour\n\
         x = close\ng(close) => close\nclose2 = g(3.0)\n\
         low2 = high\nhigh(a) => a + 1\ncalled = high(1.0)\n\
         doubled = f(21.0)\nouter = second",
        2,
    );
    assert_eq!(value(&session, "inner"), RuntimeValue::Int(6));
    assert_eq!(value(&session, "outer"), RuntimeValue::Int(5));
    assert_eq!(value(&session, "counted"), RuntimeValue::Int(60));
    assert_eq!(value(&session, "doubled"), RuntimeValue::Float(42.0));
    assert_eq!(value(&session, "close2"), RuntimeValue::Float(3.0));
    assert_eq!(value(&session, "called"), RuntimeValue::Float(2.0));
}

/// What TradingView v6 does with a `for` loop's bounds (measured 2026-12-03): the end is read
/// before every pass, start and step once, and the direction never turns.
#[test]
fn a_for_loop_reads_its_end_before_every_pass() {
    let session = run(
        "bound(array<int> calls, int v) =>\n    calls.set(0, calls.get(0) + 1)\n    v\n\
         from_calls = array.from(0)\nto_calls = array.from(0)\nstep_calls = array.from(0)\n\
         for i = bound(from_calls, 0) to bound(to_calls, 3) by bound(step_calls, 1)\n    i\n\
         counts = str.tostring(from_calls.get(0)) + str.tostring(to_calls.get(0)) + str.tostring(step_calls.get(0))\n\
         a = array.from(1)\ngrows = \"\"\n\
         for i = 0 to a.size() - 1\n    grows += str.tostring(i)\n    if a.size() < 5\n        a.push(1)\n\
         e = 5\nshrinks = \"\"\n\
         for i = 0 to e\n    shrinks += str.tostring(i)\n    if i == 1\n        e := 2\n\
         d = 3\nbelow = \"\"\n\
         for i = 0 to d\n    below += str.tostring(i)\n    if i == 1\n        d := -5\n\
         u = -3\ndown = \"\"\n\
         for i = 0 to u\n    down += str.tostring(i)\n    if i == -1\n        u := 5\n\
         n = 4\ngone = \"\"\n\
         for i = 0 to n\n    gone += str.tostring(i)\n    if i == 1\n        n := int(na)\n\
         st = 1\nstride = \"\"\n\
         for i = 0 to 4 by st\n    stride += str.tostring(i)\n    st := 3\n\
         broken = array.from(0)\n\
         for i = 0 to bound(broken, 3)\n    if i == 1\n        break\n\
         after_break = broken.get(0)",
        1,
    );
    for (name, text) in [
        ("counts", "161"),
        ("grows", "01234"),
        ("shrinks", "012"),
        ("below", "01"),
        ("down", "0-1"),
        ("gone", "01"),
        ("stride", "01234"),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
    assert_eq!(value(&session, "after_break"), RuntimeValue::Int(3));
}

/// `array.size` and `array.get` skip name binding when every argument is positional; each way of
/// writing the call gives the same value and the same error.
#[test]
fn array_reads_agree_however_the_call_is_written() {
    let session = run(
        "a = array.from(10, 20, 30)\n\
         n1 = array.size(a)\nn2 = a.size()\nn3 = array.size(id = a)\nn4 = array.size(array.from(1, 2))\n\
         g1 = array.get(a, 1)\ng2 = a.get(2)\ng3 = array.get(index = 0, id = a)\ng4 = a.get(index = 1)",
        1,
    );
    for (name, expected) in [
        ("n1", 3),
        ("n2", 3),
        ("n3", 3),
        ("n4", 2),
        ("g1", 20),
        ("g2", 30),
        ("g3", 10),
        ("g4", 20),
    ] {
        assert_eq!(value(&session, name), RuntimeValue::Int(expected), "{name}");
    }

    let own = run(
        "method size(array<int> self) =>\n    99\na = array.from(1)\nn = a.size()",
        1,
    );
    assert_eq!(value(&own, "n"), RuntimeValue::Int(99));

    for (call, code, message) in [
        (
            "array.get(a, 3)",
            "PINE4010",
            "array.get index 3 is out of bounds (size 3).",
        ),
        (
            "a.get(-1)",
            "PINE4010",
            "array.get index -1 is out of bounds (size 3).",
        ),
        (
            "array.get(index = 3, id = a)",
            "PINE4010",
            "array.get index 3 is out of bounds (size 3).",
        ),
        (
            "array.size(none)",
            "PINE4011",
            "array.size requires an array; got na.",
        ),
        (
            "array.get(none, 0)",
            "PINE4011",
            "array.get requires an array; got na.",
        ),
    ] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\na = array.from(10, 20, 30)\narray<int> none = na\nplot({call})"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{call}: {:?}", program.diagnostics);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        let Err(error) = session.evaluate(&bars(1)) else {
            panic!("{call} ran");
        };
        let error = format!("{error:?}");
        assert!(
            error.contains(code) && error.contains(message),
            "{call}: {error}"
        );
    }
}

/// Issue #954, each text read off TradingView on 2026-12-02: `str.format`, `str.tostring` and
/// matrices do not write numbers alike.
#[test]
fn number_and_matrix_text_matches_tradingview() {
    let session = run(
        "grouped = str.format(\"{0}\", 1234.5678)\n\
         half = str.tostring(2.5, \"#\")\n\
         written = str.tostring(1.005, \"#.##\")\n\
         binary = str.format(\"{0,number,#.##}\", 1.005)\n\
         grid = str.tostring(matrix.new<float>(2, 2, 1.0 / 3.0))\n",
        2,
    );
    for (name, text) in [
        ("grouped", "1,234.568"),
        ("half", "3"),
        ("written", "1.01"),
        ("binary", "1"),
        (
            "grid",
            "[0.3333333333, 0.3333333333]\n[0.3333333333, 0.3333333333]",
        ),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
}

/// A matrix with no columns holds nothing however many rows it has; its text stops at
/// TradingView's string limit instead of being built whole.
#[test]
fn matrix_text_stops_at_the_string_limit() {
    let source =
        "//@version=6\nindicator(\"T\")\nt = str.tostring(matrix.new<float>(1000000000, 0))\n";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(1)) else {
        panic!("the text was built");
    };
    assert!(format!("{error:?}").contains("PINE4043"), "{error:?}");
}

/// Read off TradingView on 2026-12-03: a `format.*` constant is its bare word, and the formatter
/// reads `inherit` as a pattern.
#[test]
fn format_constants_are_their_bare_words() {
    let session = run(
        "word = format.inherit + \",\" + format.volume + \",\" + format.percent + \",\" + format.mintick\n\
         pattern = str.tostring(close - close + 5, format.inherit)\n\
         named = str.tostring(close - close + 5, format.percent)",
        2,
    );
    for (name, text) in [
        ("word", "inherit,volume,percent,mintick"),
        ("pattern", "inherit5"),
        ("named", "5.00%"),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::String(text.into()),
            "{name}"
        );
    }
}

/// What TradingView does, measured on 2026-12-03: a script has one table per position.
#[test]
fn a_script_has_one_table_per_position() {
    let session = run(
        "var table first = table.new(position.top_left, 1, 1)\n\
         t = table.new(position.bottom_left, 1, 1)\n\
         table.cell(t, 0, 0, str.tostring(bar_index), tooltip = str.tostring(bar_index))\n\
         var bool held = true\n\
         var int alive = 0\n\
         if barstate.islast\n\
         \x20   // A newer table deletes the older one, with or without cells of its own.\n\
         \x20   newer = table.new(position.top_left, 1, 1)\n\
         \x20   table.cell(first, 0, 0, \"ignored\")\n\
         \x20   held := array.includes(table.all, first)\n\
         \x20   // So does a table moved there; moving one to where it is changes nothing.\n\
         \x20   moved = table.new(position.top_center, 1, 1)\n\
         \x20   table.cell(moved, 0, 0, \"moved\")\n\
         \x20   target = table.new(position.top_right, 1, 1)\n\
         \x20   table.cell(target, 0, 0, \"target\")\n\
         \x20   table.set_position(moved, position.top_right)\n\
         \x20   table.set_position(moved, position.top_right)\n\
         \x20   // Deleting the newer one does not bring the older one back.\n\
         \x20   old = table.new(position.middle_left, 1, 1)\n\
         \x20   table.cell(old, 0, 0, \"old\")\n\
         \x20   table.delete(table.new(position.middle_left, 1, 1))\n\
         \x20   // `force_overlay` has positions of its own.\n\
         \x20   plain = table.new(position.middle_right, 1, 1)\n\
         \x20   forced = table.new(position.middle_right, 1, 1, force_overlay = true)\n\
         \x20   alive := array.size(table.all)",
        3,
    );
    assert_eq!(value(&session, "held"), RuntimeValue::Bool(false));
    assert_eq!(value(&session, "alive"), RuntimeValue::Int(5));
    let tables = session.output().tables;
    let held: Vec<_> = tables
        .iter()
        .map(|table| {
            let cell = table.cells.first();
            (
                table.position,
                table.force_overlay,
                cell.map_or("", |cell| cell.text.as_str()),
                cell.and_then(|cell| cell.tooltip.as_deref()),
            )
        })
        .collect();
    use crate::outputs::TablePosition::{BottomLeft, MiddleRight, TopLeft, TopRight};
    assert_eq!(
        held,
        [
            // Only the last bar's table is left, and only its tooltip.
            (BottomLeft, false, "2", Some("2")),
            (TopLeft, false, "", None),
            (TopRight, false, "moved", None),
            (MiddleRight, false, "", None),
            (MiddleRight, true, "", None),
        ]
    );
}

/// TradingView, measured on 2026-12-03 (issue #1025): `na`, or a string that names no position,
/// stops the script. Its value of `position.top_left` is `top_left`.
#[test]
fn a_table_position_must_name_one() {
    let none = "string p = close > 0 ? na : position.top_left\n";
    for statement in [
        "t = table.new(p, 1, 1)",
        "t = table.new(\"Top_Left\", 1, 1)",
        "t = table.new(position.top_left, 1, 1)\ntable.set_position(t, p)",
        "t = table.new(position.top_left, 1, 1)\ntable.set_position(t, \"\")",
        // Whatever the handle names.
        "t = table.new(position.top_left, 1, 1)\ntable.delete(t)\ntable.set_position(t, p)",
        "table t = na\ntable.set_position(t, p)",
    ] {
        let source = format!("{none}{statement}");
        assert_eq!(runtime_error_code(&source), "PINE4044", "{statement}");
    }
    let session = run(
        "a = table.new(position.top_left, 1, 1)\n\
         b = table.new(\"top_left\", 1, 1)\n\
         held = array.includes(table.all, a)",
        1,
    );
    assert_eq!(value(&session, "held"), RuntimeValue::Bool(false));
}

/// TradingView, measured on 2026-12-03 (issue #1026): `table.cell` and `table.clear` check the grid
/// of a table that is deleted or replaced; the setters and `table.merge_cells` say nothing.
#[test]
fn a_deleted_table_still_has_its_grid() {
    let replaced = "t = table.new(position.top_left, 2, 1)\n\
                    newer = table.new(position.top_left, 3, 3)\n";
    let deleted = "t = table.new(position.top_left, 2, 1)\ntable.delete(t)\n";
    for gone in [replaced, deleted] {
        for call in [
            "table.cell(t, 2, 0)",
            "table.cell(t, 0, 1)",
            "table.cell(t, -1, 0)",
            "table.cell(t, int(na), 1)",
            "table.clear(t, int(na), 1)",
            "table.clear(t, 2, 0)",
            "table.clear(t, 0, 0, 0, 1)",
        ] {
            let source = format!("{gone}{call}");
            assert_eq!(runtime_error_code(&source), "PINE4013", "{source}");
        }
        run(
            &format!(
                "{gone}table.cell(t, 1, 0, \"x\")\n\
                 table.cell(t, int(na), 0)\n\
                 table.clear(t, 0, 0)\n\
                 table.cell_set_text(t, 5, 5, \"x\")\n\
                 table.merge_cells(t, 0, 0, 5, 5)\n"
            ),
            1,
        );
    }
    // A live table's `table.clear` is checked too.
    let live = "t = table.new(position.top_left, 2, 1)\ntable.clear(t, 0, 0, 2, 0)";
    assert_eq!(runtime_error_code(live), "PINE4013");
}

/// TradingView, measured on 2026-12-03 (issue #1023): moving a deleted table deletes the table at
/// the target, unless that is where it was last put.
#[test]
fn a_deleted_table_still_has_its_place() {
    let session = run(
        "e = table.new(position.top_left, 1, 1)\n\
         table.delete(e)\n\
         f = table.new(position.top_center, 1, 1)\n\
         table.set_position(e, position.top_center)\n\
         moved = array.includes(table.all, f)\n\
         g = table.new(position.top_center, 1, 1)\n\
         table.set_position(e, position.top_center)\n\
         stayed = array.includes(table.all, g)\n\
         h = table.new(position.top_left, 1, 1)\n\
         table.set_position(e, position.top_left)\n\
         back = array.includes(table.all, h)\n\
         returned = array.includes(table.all, e)\n\
         // `force_overlay` positions are separate here too.\n\
         w = table.new(position.top_right, 1, 1, force_overlay = true)\n\
         table.delete(w)\n\
         plain = table.new(position.bottom_right, 1, 1)\n\
         forced = table.new(position.bottom_right, 1, 1, force_overlay = true)\n\
         table.set_position(w, position.bottom_right)\n\
         plain_held = array.includes(table.all, plain)\n\
         forced_held = array.includes(table.all, forced)\n\
         // A replaced table is as deleted as one `table.delete` took.\n\
         old = table.new(position.middle_left, 1, 1)\n\
         newer = table.new(position.middle_left, 1, 1)\n\
         s = table.new(position.middle_right, 1, 1)\n\
         table.set_position(old, position.middle_right)\n\
         target_held = array.includes(table.all, s)\n\
         newer_held = array.includes(table.all, newer)",
        1,
    );
    for (name, expected) in [
        ("moved", false),
        ("stayed", true),
        ("back", false),
        ("returned", false),
        ("plain_held", true),
        ("forced_held", false),
        ("target_held", false),
        ("newer_held", true),
    ] {
        assert_eq!(
            value(&session, name),
            RuntimeValue::Bool(expected),
            "{name}"
        );
    }
}

/// TradingView, measured on 2026-12-03: an end `table.clear` is not given is the start.
#[test]
fn table_clear_without_an_end_clears_one_cell_row_or_column() {
    let session = run(
        "one = table.new(position.top_left, 2, 2)\n\
         row = table.new(position.top_right, 2, 2)\n\
         for t in array.from(one, row)\n\
         \x20   for c = 0 to 1\n\
         \x20       for r = 0 to 1\n\
         \x20           table.cell(t, c, r, str.tostring(c) + str.tostring(r))\n\
         table.clear(one, 0, 0)\n\
         table.clear(row, 0, 0, 1)\n\
         all = table.new(position.bottom_left, 2, 2)\n\
         table.cell(all, 1, 1, \"x\")\n\
         table.clear(all)",
        1,
    );
    let left: Vec<Vec<String>> = session
        .output()
        .tables
        .iter()
        .map(|table| table.cells.iter().map(|cell| cell.text.clone()).collect())
        .collect();
    // With no cell named at all, the whole table.
    assert_eq!(left, [vec!["01", "10", "11"], vec!["01", "11"], vec![]]);
}

/// TradingView, measured on 2026-12-04: an `na` column or row is the first one, and an `na` end is
/// the start. Every one is checked against the grid.
#[test]
fn an_na_column_or_row_is_the_first() {
    let session = run(
        "int none = na\n\
         t = table.new(position.top_left, 2, 2)\n\
         table.cell(t, none, 1, \"cell\")\n\
         table.cell(t, 1, none, \"gone\")\n\
         table.cell_set_text(t, none, none, \"set\")\n\
         table.clear(t, 1, none, none, none)\n\
         table.cell(t, 1, 1, \"merged\")\n\
         table.merge_cells(t, none, 1, 1, none)",
        1,
    );
    let tables = session.output().tables;
    let cells: Vec<_> = tables[0]
        .cells
        .iter()
        .map(|cell| (cell.column, cell.row, cell.column_span, cell.text.as_str()))
        .collect();
    // The merged row keeps its first cell.
    assert_eq!(cells, [(0, 0, 1, "set"), (0, 1, 2, "cell")]);
    let table = "int none = na\nt = table.new(position.top_left, 1, 1)\n";
    for call in [
        "table.cell_set_text(t, none, 9, \"x\")",
        "table.cell_set_text(t, 9, none, \"x\")",
        "table.merge_cells(t, none, 0, 9, 0)",
        "table.merge_cells(t, 0, 0, 9, none)",
    ] {
        assert_eq!(
            runtime_error_code(&format!("{table}{call}")),
            "PINE4013",
            "{call}"
        );
    }
}

#[test]
fn a_function_named_na_is_one_more_overload_of_it() {
    // TradingView's compiler types each of these calls the same way (measured 2026-12-05).
    let session = run(
        "float gap = na\n\
         before = na(gap) ? 1 : 0\n\
         na(x) => \"own\"\n\
         a = na(gap)\n\
         b = na\n\
         c = switch\n    na(close) == \"own\" => 1\n    => 2",
        3,
    );
    assert_eq!(value(&session, "before").number(), Some(1.0));
    assert_eq!(value(&session, "a"), RuntimeValue::String("own".to_owned()));
    assert_eq!(value(&session, "b"), RuntimeValue::Na);
    assert_eq!(value(&session, "c").number(), Some(1.0));
}

#[test]
fn a_switch_arm_that_calls_na_is_not_a_declaration() {
    let session = run("c = switch\n    na(close) => 1\n    => 2", 3);
    assert_eq!(value(&session, "c").number(), Some(2.0));
}

/// TradingView's own `color.rgb` forms compile; Pine has no `/* */` comment (a block comment is a
/// syntax error there too); a byte order mark is an encoding marker and is ignored, while any
/// other invisible character is reported by code point instead of being read as part of a name.
#[test]
fn colors_comments_and_invisible_characters() {
    let compile = |body: &str| {
        compiler::compile(
            &format!("//@version=6\nindicator(\"T\")\n{body}"),
            Limits::default(),
            &NoLibraries,
        )
    };
    assert!(compile("plot(close, color = color.rgb(255, 0, 0))\nplot(close, color = color.rgb(1, 2, 3, 50))\n").is_valid());
    assert!(!compile("/* note */\nplot(close)\n").is_valid());

    let with_bom = compiler::compile(
        "\u{feff}//@version=6\nindicator(\"T\")\nplot(close)\n",
        Limits::default(),
        &NoLibraries,
    );
    assert!(with_bom.is_valid(), "{:?}", with_bom.diagnostics);

    let hidden = compile("x = close\u{200b}\nplot(x)\n");
    let codes: Vec<&str> = hidden.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["PINE1001"]);
    assert!(hidden.diagnostics[0].message.contains("U+200B"));
}

/// Two contracts bought at 100 and sold at 120 with 1% commission, then a tenth of the equity
/// held from 120 to 130, on a market whose point is worth `point_value`.
fn run_a_future(declaration: &str, point_value: f64, currency: &str) -> Session {
    let source = format!(
        "//@version=6\nstrategy(\"F\", initial_capital=1000000, \
         default_qty_type=strategy.percent_of_equity, default_qty_value=10, \
         commission_type=strategy.commission.percent, commission_value=1, \
         margin_long=0{declaration})\n\
         if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=2)\n\
         if bar_index == 2\n    strategy.close(\"L\")\n\
         if bar_index == 3\n    strategy.entry(\"P\", strategy.long)\n\
         point = syminfo.pointvalue\n\
         profit = strategy.closedtrades.profit(0)\n\
         profit_pct = strategy.closedtrades.profit_percent(0)\n\
         commission = strategy.closedtrades.commission(0)\n\
         runup = strategy.closedtrades.max_runup(0)\n\
         runup_pct = strategy.closedtrades.max_runup_percent(0)\n\
         held = strategy.opentrades.size(0)\n\
         open = strategy.opentrades.profit(0)\n\
         open_total = strategy.openprofit\n\
         to_account = strategy.convert_to_account(250.0)\n\
         to_symbol = strategy.convert_to_symbol(2.5)\n\
         capital = strategy.opentrades.capital_held\n\
         net = strategy.netprofit\n\
         net_pct = strategy.netprofit_percent\n\
         open_pct = strategy.openprofit_percent\n\
         equity = strategy.equity\n"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        currency: currency.to_owned(),
        point_value,
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    let prices = [100.0, 100.0, 110.0, 120.0, 120.0, 130.0];
    if let Err(error) = session.evaluate(&flat_bars(&prices)) {
        panic!("{error:?}");
    }
    session
}

fn number(session: &Session, name: &str) -> f64 {
    match value(session, name) {
        RuntimeValue::Float(number) => number,
        other => panic!("{name} is {other:?}"),
    }
}

#[test]
fn a_strategy_counts_money_by_the_point_value() {
    let session = run_a_future("", 50.0, "USD");
    let close = |name: &str, expected: f64| {
        let got = number(&session, name);
        assert!((got - expected).abs() < 1e-6, "{name}: {got} != {expected}");
    };
    close("point", 50.0);
    // 2 x 20 points x 50, less 1% of 10,000 in and 12,000 out.
    close("commission", 220.0);
    close("profit", 1_780.0);
    close("profit_pct", 17.8);
    close("runup", 2_000.0);
    close("runup_pct", 20.0);
    // A tenth of 1,001,780 at 120 x 50 a contract, with room for the 1% commission.
    let held = 100_178.0 / 6_060.0;
    close("held", held);
    close("open", held * 10.0 * 50.0);
    close("open_total", held * 10.0 * 50.0);
    // The open trade has paid 1% of its value to get in.
    let net = 1_780.0 - held * 60.0;
    close("net", net);
    close("net_pct", net / 1_000_000.0 * 100.0);
    close("open_pct", held * 500.0 / (1_000_000.0 + net) * 100.0);
    close("equity", 1_000_000.0 + net + held * 500.0);
    close("capital", held * 6_000.0);
}

/// What an open trade paid to get in is in `strategy.netprofit` and `strategy.grossloss` from the
/// fill on, and is not counted a second time when the trade closes, whole or in part. Figures are
/// worked by hand: 2 long at 100 and 3 more at 110; 1 closed at 120; the other 4 reversed into 2
/// short at 90; those closed at 80.
#[test]
fn an_open_trades_commission_is_counted_once_in_net_profit_and_gross_loss() {
    const PRICES: [f64; 9] = [100.0, 100.0, 110.0, 110.0, 120.0, 120.0, 90.0, 90.0, 80.0];
    const BODY: &str = "if bar_index == 0\n    strategy.entry(\"A\", strategy.long, qty=2)\n\
        if bar_index == 1\n    strategy.entry(\"B\", strategy.long, qty=3)\n\
        if bar_index == 3\n    strategy.close(\"A\", qty=1)\n\
        if bar_index == 5\n    strategy.entry(\"S\", strategy.short, qty=2)\n\
        if bar_index == 7\n    strategy.close_all()\n\
        net = strategy.netprofit\ngross_profit = strategy.grossprofit\n\
        gross_loss = strategy.grossloss\nopen = strategy.openprofit\nequity = strategy.equity\n\
        net_pct = strategy.netprofit_percent\nloss_pct = strategy.grossloss_percent\n\
        open_pct = strategy.openprofit_percent\n";
    // Net profit, gross profit, gross loss and open profit on bars 2, 4, 6 and 8.
    let expected: [(&str, [[f64; 4]; 4]); 3] = [
        (
            // 1%: 2.00 and 3.30 in; the close of 1 takes 1.00 of A's and pays 1.20.
            "strategy.commission.percent, commission_value=1",
            [
                [-5.3, 0.0, 5.3, 20.0],
                [13.5, 17.8, 4.3, 50.0],
                [-61.9, 17.8, 79.7, 0.0],
                [-43.5, 34.4, 77.9, 0.0],
            ],
        ),
        (
            "strategy.commission.cash_per_contract, commission_value=0.5",
            [
                [-2.5, 0.0, 2.5, 20.0],
                [17.0, 19.0, 2.0, 50.0],
                [-56.0, 19.0, 75.0, 0.0],
                [-37.0, 37.0, 74.0, 0.0],
            ],
        ),
        (
            // 6 an order: the reversal's one fee is split over the 4 it closes and the 2 it opens.
            "strategy.commission.cash_per_order, commission_value=6",
            [
                [-12.0, 0.0, 12.0, 20.0],
                [2.0, 11.0, 9.0, 50.0],
                [-74.0, 11.0, 85.0, 0.0],
                [-60.0, 23.0, 83.0, 0.0],
            ],
        ),
    ];
    for (commission, steps) in expected {
        let declaration = format!(
            "strategy(\"C\", initial_capital=10000, pyramiding=2, commission_type={commission})"
        );
        for (bars, [net, gross_profit, gross_loss, open]) in [3, 5, 7, 9].into_iter().zip(steps) {
            let session = run_priced_strategy(&declaration, BODY, &PRICES[..bars]);
            for (name, expected) in [
                ("net", net),
                ("gross_profit", gross_profit),
                ("gross_loss", gross_loss),
                ("open", open),
                ("equity", 10_000.0 + net + open),
                ("net_pct", net / 100.0),
                ("loss_pct", gross_loss / 100.0),
                ("open_pct", open / (10_000.0 + net) * 100.0),
            ] {
                let got = number(&session, name);
                assert!(
                    (got - expected).abs() < 1e-9,
                    "{commission}, {bars} bars, {name}: {got} != {expected}"
                );
            }
            // The report keeps net profit to the closed trades and counts what the open ones paid
            // in its open profit: together they make the same equity.
            let report = session.working.broker.report();
            let total = report.settings.initial_capital + report.net_profit() + report.open_profit;
            assert!(
                (total - report.final_equity()).abs() < 1e-9
                    && (total - 10_000.0 - net - open).abs() < 1e-9,
                "{commission}, {bars} bars: {total}"
            );
        }
    }
}

#[test]
fn a_dollar_strategy_on_a_market_in_cents_counts_dollars() {
    let cents = run_a_future("", 5_000.0, "USX");
    assert_eq!(number(&cents, "profit"), 178_000.0);
    let dollars = run_a_future(", currency=currency.USD", 5_000.0, "USX");
    assert_eq!(number(&dollars, "profit"), 1_780.0);
    assert_eq!(number(&dollars, "to_account"), 2.5);
    assert_eq!(number(&dollars, "to_symbol"), 250.0);
    assert_eq!(number(&cents, "to_account"), 250.0);
    // What the script reads of the market is in its cents either way.
    assert_eq!(number(&dollars, "point"), 5_000.0);
}

/// Every number a strategy can read, after trading long and short (pyramided, partly closed, one
/// left open) over `PRICES` times `price_scale`, on a market whose point is worth `point_value`.
fn everything_a_strategy_reads(
    declaration: &str,
    point_value: f64,
    price_scale: f64,
) -> Vec<(String, RuntimeValue)> {
    use crate::strategy::builtins::{CLOSED_TRADE_PROPERTIES, OPEN_TRADE_PROPERTIES};
    const PRICES: [f64; 16] = [
        100.0, 100.0, 110.0, 105.0, 120.0, 112.0, 90.0, 95.0, 130.0, 125.0, 100.0, 104.0, 118.0,
        80.0, 85.0, 99.0,
    ];
    let money = [
        "netprofit",
        "openprofit",
        "equity",
        "grossprofit",
        "grossloss",
        "max_drawdown",
        "max_runup",
        "position_size",
        "closedtrades",
        "opentrades",
        "wintrades",
        "losstrades",
        "eventrades",
        "max_contracts_held_all",
        "max_contracts_held_long",
        "max_contracts_held_short",
        "avg_trade",
        "avg_trade_percent",
        "avg_winning_trade",
        "avg_winning_trade_percent",
        "avg_losing_trade",
        "avg_losing_trade_percent",
        "netprofit_percent",
        "grossprofit_percent",
        "grossloss_percent",
        "openprofit_percent",
        "max_drawdown_percent",
        "max_runup_percent",
    ];
    let mut read: Vec<(String, String)> = money
        .iter()
        .map(|name| (format!("v_{name}"), format!("strategy.{name}")))
        .collect();
    read.push((
        "v_capital".into(),
        "strategy.opentrades.capital_held".into(),
    ));
    read.push(("v_next".into(), "strategy.default_entry_qty(close)".into()));
    let text = ["entry_id", "exit_id", "entry_comment", "exit_comment"];
    for trade in 0..4 {
        for name in CLOSED_TRADE_PROPERTIES {
            if !text.contains(&name) {
                read.push((
                    format!("c{trade}_{name}"),
                    format!("strategy.closedtrades.{name}({trade})"),
                ));
            }
        }
    }
    for name in OPEN_TRADE_PROPERTIES {
        if !text.contains(&name) {
            read.push((
                format!("o_{name}"),
                format!("strategy.opentrades.{name}(0)"),
            ));
        }
    }
    let reads: String = read
        .iter()
        .map(|(variable, call)| format!("{variable} = {call}\n"))
        .collect();
    let source = format!(
        "//@version=6\nstrategy(\"E\", initial_capital=1000000, pyramiding=3{declaration})\n\
         if bar_index == 0 or bar_index == 2\n    strategy.entry(\"L\" + str.tostring(bar_index), strategy.long)\n\
         if bar_index == 4\n    strategy.close(\"L0\")\n\
         if bar_index == 6\n    strategy.entry(\"S\", strategy.short)\n    strategy.exit(\"X\", \"S\", stop=close * 1.2, limit=close * 0.5)\n\
         if bar_index == 10\n    strategy.entry(\"R\", strategy.long)\n\
         if bar_index == 12\n    strategy.close(\"R\", qty_percent=50)\n\
         {reads}"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        currency: "USD".to_owned(),
        point_value,
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    let data: Vec<Kline> = flat_bars(&PRICES)
        .into_iter()
        .map(|bar| Kline {
            open: bar.open * price_scale,
            high: bar.high * price_scale,
            low: bar.low * price_scale,
            close: bar.close * price_scale,
            ..bar
        })
        .collect();
    if let Err(error) = session.evaluate(&data) {
        panic!("{error:?}");
    }
    read.into_iter()
        .map(|(variable, _)| {
            let found = value(&session, &variable);
            (variable, found)
        })
        .collect()
}

/// A market worth 50 a point is, in money, the market whose prices are 50 times as large: any
/// figure that leaves the point value out, or counts it twice, comes out different.
#[test]
fn every_strategy_figure_counts_the_point_value_once() {
    for declaration in [
        ", default_qty_type=strategy.percent_of_equity, default_qty_value=10, \
         commission_type=strategy.commission.percent, commission_value=0.5",
        ", default_qty_type=strategy.cash, default_qty_value=50000, \
         commission_type=strategy.commission.cash_per_contract, commission_value=3",
        ", default_qty_type=strategy.fixed, default_qty_value=4, \
         commission_type=strategy.commission.cash_per_order, commission_value=25",
    ] {
        let future = everything_a_strategy_reads(declaration, 50.0, 1.0);
        let expensive = everything_a_strategy_reads(declaration, 1.0, 50.0);
        let mut compared = 0;
        for ((name, got), (_, expected)) in future.iter().zip(&expensive) {
            let (RuntimeValue::Float(got), RuntimeValue::Float(expected)) = (got, expected) else {
                assert_eq!(got, expected, "{name} {declaration}");
                continue;
            };
            let price = name.ends_with("entry_price") || name.ends_with("exit_price");
            let expected = if price { expected / 50.0 } else { *expected };
            assert!(
                (got - expected).abs() <= 1e-9 * expected.abs().max(1.0),
                "{name}: {got} != {expected} {declaration}"
            );
            compared += 1;
        }
        assert!(compared > 60, "only {compared} figures were numbers");
        assert!(
            future
                .iter()
                .any(|(name, value)| name == "c3_profit" && *value != RuntimeValue::Na),
            "fewer trades than the script means to make"
        );
    }
}

#[test]
fn math_random_draws_floats_in_its_range() {
    let body = "a = math.random()\nb = math.random(5, 7)\nc = math.random(min = -2, max = -1, seed = 3)\n\
                d = math.random(seed = 3)\nplot(a, \"a\")\nplot(b, \"b\")\nplot(c, \"c\")\nplot(d, \"d\")";
    for (title, min, max) in [
        ("a", 0.0, 1.0),
        ("b", 5.0, 7.0),
        ("c", -2.0, -1.0),
        ("d", 0.0, 1.0),
    ] {
        let values = plot_values(body, 50, title);
        assert!(
            values
                .iter()
                .all(|value| value.is_some_and(|value| min <= value && value < max)),
            "{title}: {values:?}"
        );
        assert!(
            values.windows(2).any(|pair| pair[0] != pair[1]),
            "{title} varies"
        );
    }
}

/// The values were read off a TradingView chart, bar 0 on.
#[test]
fn math_random_with_a_seed_draws_what_tradingview_draws() {
    let body = "f() => math.random(0, 1, 7)\n\
                direct = math.random(0, 1, 7)\nfirst = f()\nsecond = f()\n\
                looped = 0.0\nfor i = 0 to 1\n    looped := f()\n\
                turns = math.random(0, 1, bar_index % 2 == 0 ? 7 : 8)\n\
                int nothing = na\nunset = math.random(0, 1, nothing)\n\
                reversed = math.random(5, 2, 7)\n\
                plot(direct, \"direct\")\nplot(first, \"first\")\nplot(second, \"second\")\n\
                plot(looped, \"looped\")\nplot(turns, \"turns\")\nplot(unset, \"unset\")\n\
                plot(reversed, \"reversed\")";
    let seven = [0.7306990421, 0.7491696031, 0.3483097030];
    for (title, expected) in [
        ("direct", seven),
        // A function's call site is a site of its own in each place the function is called from.
        ("first", seven),
        ("second", seven),
        ("looped", [0.7491696031, 0.8972771427, 0.3519147776]),
        // Each seed goes on with its own sequence.
        ("turns", [0.7306990421, 0.7302511332, 0.7491696031]),
        // An na seed is seed 0.
        ("unset", [0.7309677874, 0.2405364157, 0.6374174254]),
        ("reversed", [2.8079028738, 2.7524911906, 3.9550708909]),
    ] {
        let values = plot_values(body, 3, title);
        assert!(
            values
                .iter()
                .zip(expected)
                .all(|(value, expected)| value.is_some_and(|value| (value - expected).abs() < 1e-9)),
            "{title}: {values:?}"
        );
    }
}

/// TradingView does not take a draw back with an unconfirmed bar, and replaying a history must not
/// draw other values.
#[test]
fn math_random_draws_anew_on_every_live_tick_and_alike_on_a_replay() {
    let source = "//@version=6\nindicator(\"T\")\nplot(math.random(0, 1, 7))\n\
                  plot(math.random())\nplot(math.random(0, 1, 0))";
    let mut chart = crate::runtime::execution::ExecutionController::new(
        source,
        HashMap::new(),
        SymbolInfo::default(),
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles");
    let mut candles = bars(3);
    let now = candles[2].open_time + 1;
    let mut drawn = |candles: &[Kline], now: i64| -> Vec<Vec<f64>> {
        let update = chart.update(candles, None, now);
        assert!(update.error.is_none(), "{:?}", update.error);
        update
            .output
            .plots
            .iter()
            .map(|plot| plot.values.iter().map(|v| v.expect("a value")).collect())
            .collect()
    };
    let loaded = drawn(&candles, now);
    let live: Vec<f64> = (1..4)
        .map(|tick| {
            candles[2].close += 1.0;
            let values = drawn(&candles, now + tick);
            assert_ne!(values[1][2], loaded[1][2], "an unseeded tick");
            values[0][2]
        })
        .collect();
    // The fourth, fifth and sixth draws of seed 7: one for each tick after the history's three.
    let mut seven = crate::builtins::random::Generator::seeded(7);
    let expected: Vec<f64> = (0..6).map(|_| seven.draw(0.0, 1.0)).skip(3).collect();
    assert_eq!(live, expected);
    // A seed of 0 is no seed: its column is not seed 0's sequence.
    assert_ne!(loaded[2], loaded[1]);
    assert!((loaded[2][0] - 0.7309677874).abs() > 1e-9);

    // Another past restates the history, which the chart runs again from the start.
    candles[0].close += 1.0;
    let replayed = drawn(&candles, now + 4);
    assert_eq!(replayed[0], loaded[0]);
    assert_eq!(replayed[1][..2], loaded[1][..2]);
}

#[test]
fn math_random_in_a_skipped_branch_draws_only_when_it_runs() {
    // Every draw moves the generator, so a call its branch skips must not be run ahead of it: the
    // every-second-bar draws are the first draws of the same seed made on every bar.
    let body = "lazy = bar_index % 2 == 0 ? math.random(0, 1, 9) : na\n\
                every = math.random(0, 1, 9)\nplot(lazy, \"lazy\")\nplot(every, \"every\")";
    let lazy = plot_values(body, 40, "lazy");
    let every = plot_values(body, 40, "every");
    let drawn: Vec<Option<f64>> = lazy.iter().step_by(2).copied().collect();
    assert_eq!(drawn, every[..drawn.len()].to_vec());
    assert!(lazy.iter().skip(1).step_by(2).all(Option::is_none));
}

/// Read off TradingView: a request has generators of its own, and draws once per candle of its
/// series, looking ahead or not.
#[test]
fn math_random_in_a_request_draws_once_per_requested_candle() {
    struct Weeks(Vec<Kline>);
    impl crate::runtime::support::SecurityDataProvider for Weeks {
        fn candles(&self, _: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
    }
    const DAY_MS: i64 = 86_400_000;
    // A Monday.
    let monday = 1_704_067_200_000_i64;
    let candles = |count: i64, days: i64| -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                open_time: monday + index * days * DAY_MS,
                close_time: monday + (index + 1) * days * DAY_MS - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect()
    };
    let source = "//@version=6\nindicator(\"T\")\nf() => math.random(0, 1, 7)\n\
        plot(math.random(0, 1, 7))\n\
        plot(request.security(syminfo.tickerid, timeframe.period, f()))\n\
        plot(request.security(syminfo.tickerid, \"W\", f(), lookahead = barmerge.lookahead_on))\n\
        plot(request.security(syminfo.tickerid, \"W\", f()))";
    let mut chart = crate::runtime::execution::ExecutionController::new(
        source,
        HashMap::new(),
        SymbolInfo::default(),
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Weeks(candles(3, 7)))),
        None,
    )
    .expect("compiles")
    .with_timeframe(degenview_market_core::Timeframe::DAY_1);
    let update = chart.update(&candles(21, 1), None, monday + 30 * DAY_MS);
    assert!(update.error.is_none(), "{:?}", update.error);
    let plot = |index: usize| -> Vec<Option<f64>> { update.output.plots[index].values.clone() };
    assert_eq!(plot(1), plot(0), "the chart's own timeframe");
    let drawn = |values: &[Option<f64>], bar: usize, expected: f64| {
        assert!(
            values[bar].is_some_and(|value| (value - expected).abs() < 1e-9),
            "bar {bar}: {values:?}"
        );
    };
    let weeks = [0.7306990421, 0.7491696031, 0.3483097030];
    for (week, expected) in weeks.into_iter().enumerate() {
        // Looking ahead, the week's value is there on all its days; otherwise from its last.
        drawn(&plot(2), week * 7, expected);
        drawn(&plot(3), week * 7 + 6, expected);
    }
}

/// Every way of drawing that takes `editable`, with `{e}` where the argument goes.
const EDITABLE_CALLS: &str = "a = plot(close, \"A\"{e})
b = plot(open, \"B\"{e})
h1 = hline(10, \"H1\"{e})
h2 = hline(20, \"H2\"{e})
fill(a, b, color.red{e})
fill(h1, h2, color.red{e})
fill(a, b, 20.0, 10.0, color.green, color.red{e})
fill(h1, h2, 20.0, 10.0, color.green, color.red{e})
plotshape(close > 0, \"S\"{e})
plotchar(close > 0, \"C\"{e})
plotarrow(close - open, \"W\"{e})
plotcandle(open, high, low, close, \"PC\"{e})
plotbar(open, high, low, close, \"PB\"{e})
bgcolor(color.red{e})
barcolor(color.red{e})";

#[test]
fn editable_false_leaves_every_output_out_of_the_style_settings() {
    use crate::outputs::style_overrides::style_rows;
    let rows = |argument: &str| {
        let body = EDITABLE_CALLS.replace("{e}", argument);
        assert!(!diagnostic_codes(&body).contains(&"PINE7001".to_owned()));
        style_rows(&run(&body, 3).output())
    };
    assert!(rows("").len() > 10);
    assert_eq!(rows(", editable = true"), rows(""));
    let locked = rows(", editable = false");
    assert!(locked.is_empty(), "{locked:?}");
    // Written by position, `editable` is `plot()`'s tenth argument.
    let session = run(
        "plot(close, \"A\", color.red, 1, plot.style_line, false, 0.0, 0, false, false)",
        3,
    );
    assert!(style_rows(&session.output()).is_empty());
}

#[test]
fn a_constant_type_needs_a_value_on_every_path() {
    let refused = |body: &str| {
        let source = format!("ib = input.bool(true)\n{body}\n");
        diagnostic_codes(&source).contains(&"PINE3078".to_owned())
    };
    for body in [
        "x = if ib\n    plot.linestyle_solid",
        "x = if true\n    plot.style_line",
        "x = switch\n    ib => barmerge.gaps_on",
        "s = plot.linestyle_solid\nx = if ib\n    s",
        "x = if ib\n    ib ? display.all : display.none",
        "x = if ib\n    hline.style_solid\nelse if ib\n    hline.style_dashed",
        "x = if ib\n    if ib\n        scale.left\nelse\n    scale.right",
        "x = if ib\n    order.ascending\nelse\n    na",
        "x = plot.linestyle_solid\nx := if ib\n    plot.linestyle_dashed",
        "f() =>\n    if ib\n        strategy.long",
        "x = ib ? plot.linestyle_solid : na",
        "x = if ib\n    display.all - display.status_line",
        "x = plot.linestyle_solid\nx := na",
        "x = if ib\n    plot.linestyle_solid\nelse\n    if ib\n        na",
        "x = if close > open\n    plot.linestyle_solid\nelse\n    plot.linestyle_dashed",
        "x = switch bar_index\n    1 => barmerge.gaps_on\n    => barmerge.gaps_off",
        "x = if ib\n    if close > open\n        display.all\n    else\n        display.none\nelse\n    display.none",
        "for i = 0 to 1\n    plot.linestyle_solid",
        "x = for i = 0 to 1\n    if ib\n        plot.linestyle_solid\n    else\n        plot.linestyle_dashed",
        "x = while ib\n    if ib\n        plot.linestyle_solid",
        "f() => plot.linestyle_solid\nx = if ib\n    f()",
        "for i = 0 to 1\n    while ib\n        display.all",
        "while ib\n    for i = 0 to 1\n        display.all",
    ] {
        assert!(refused(body), "{body}");
    }
    for body in [
        "x = if ib\n    plot.linestyle_solid\nelse\n    plot.linestyle_dashed",
        "x = switch\n    ib => plot.linestyle_solid\n    => plot.linestyle_dashed",
        "if ib\n    plot.linestyle_solid",
        "for i = 0 to 1\n    if ib\n        plot.linestyle_solid",
        "[a, b] = if ib\n    [plot.linestyle_solid, 1]",
        "x = if ib\n    shape.cross",
        // A name runs whichever overload takes the arguments, and an enum of the script's
        // hides the builtins of its name.
        "f(int a) => plot.style_line\nf(string a) => 1\ny = close > open ? f(\"a\") : na",
        "enum scale\n    big\nw = close > open ? scale.big : na",
        "enum display\n    big\nw = switch\n    close > open => display.big",
        "for i = 0 to 1\n    while ib\n        if ib\n            display.all",
        "while ib\n    while ib\n        display.all",
        // A loop's variable hides the builtins of its name.
        "for display in array.from(1)\n    x = ib ? display.name : na",
        "for [scale, order] in array.from(1)\n    x = ib ? order : na",
        "x = if ib\n    color.red",
        "x = if ib\n    currency.USD",
        "x = if syminfo.mintick > 0\n    plot.linestyle_solid\nelse\n    plot.linestyle_dashed",
        "if close > open\n    x = if ib\n        plot.linestyle_solid\n    else\n        plot.linestyle_dashed",
        "x = close > open ? plot.linestyle_solid : plot.linestyle_dashed",
        "for i = 0 to 1\n    if ib\n        plot.linestyle_solid",
        "while ib\n    plot.linestyle_solid",
    ] {
        assert!(!refused(body), "{body}");
    }
}

/// An enum's member is `const`, and `:=` leaves an enum variable's qualifier as it was declared.
#[test]
fn an_enum_keeps_the_qualifier_of_its_declaration() {
    let head = "enum E\n    a\n    b\nib = input.bool(true)\n";
    for (body, qualifier) in [
        ("x = E.a", "const"),
        ("x = E.a\nif close > open\n    x := E.b", "const"),
        ("x = E.a\nx := close > open ? E.a : E.b", "const"),
        ("x = E.a\nfor i = 0 to 1\n    x := E.b", "const"),
        ("x = E.a\nx := na", "const"),
        (
            "x = if ib\n    E.a\nelse\n    E.b\nif close > open\n    x := E.b",
            "input",
        ),
        (
            "y = E.a\nx = switch\n    ib => y\n    => E.b\nx := close > open ? E.a : E.b",
            "input",
        ),
        (
            "x = input.enum(E.a)\nx := close > open ? E.a : E.b",
            "input",
        ),
        ("x = ib ? E.a : E.b", "input"),
        // Lines that are not all `const` say the qualifier without what decides between them.
        (
            "v = input.enum(E.a)\nx = switch\n    close > open => na\n    => v",
            "input",
        ),
        (
            "v = input.enum(E.a)\nx = if close > open\n    E.a\nelse\n    v",
            "input",
        ),
        // The enum comes from whichever line gives one.
        (
            "x = if ib\n    na\nelse\n    E.a\nif close > open\n    x := E.b",
            "input",
        ),
        (
            "x = if ib\n    y = E.a\nelse\n    ib ? E.a : E.b\nif close > open\n    x := E.b",
            "input",
        ),
        (
            "x = switch\n    ib => na\n    => E.b\nif close > open\n    x := E.a",
            "input",
        ),
        ("x = close > open ? E.a : E.b\nx := E.a", "series"),
        ("E x = close > open ? E.a : E.b", "series"),
        ("E x = na", "simple"),
        ("x = E.a\ny = x[1]", "series"),
        ("x = E.a\nif close > open\n    x := x[1]", "series"),
    ] {
        let refused = |wanted: &str| {
            let source = format!("{head}{body}\n{wanted} E y = x\n");
            diagnostic_codes(&source).contains(&"PINE3031".to_owned())
        };
        let found = ["const", "simple"]
            .into_iter()
            .find(|wanted| !refused(wanted))
            .unwrap_or("series");
        // What a `const` takes a `simple` takes, so `input` shows as `simple` here.
        let expected = if qualifier == "input" {
            "simple"
        } else {
            qualifier
        };
        assert_eq!(found, expected, "{body}");
    }
}
