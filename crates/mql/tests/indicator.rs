//! Stage 4 indicator-host tests: metadata extraction, buffer binding and OnCalculate lifecycle.

use degenview_mql::runtime::{Bar, Host};
use degenview_mql::{FixedHost, Interpreter, Limits, ParseOptions, lower, parse};

struct TestHost {
    bars: Vec<Bar>,
    clock: FixedHost,
}

impl TestHost {
    fn new(bars: Vec<Bar>) -> Self {
        Self {
            bars,
            clock: FixedHost::new(1_798_000_000_000),
        }
    }
}

impl Host for TestHost {
    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    fn symbol(&self) -> &str {
        "TEST"
    }

    fn period(&self) -> i32 {
        16385 // PERIOD_H1
    }

    fn digits(&self) -> i32 {
        5
    }

    fn point(&self) -> f64 {
        0.00001
    }

    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if symbol == "TEST" && period == 16385 {
            Some(&self.bars)
        } else {
            None
        }
    }

    fn symbol_info_double(&self, symbol: &str, property: i32) -> Option<f64> {
        if symbol == "TEST" {
            match property {
                16 => Some(self.point()),
                17 => Some(f64::from(self.digits())),
                _ => None,
            }
        } else {
            None
        }
    }

    fn symbol_info_integer(&self, symbol: &str, property: i32) -> Option<i64> {
        if symbol == "TEST" {
            match property {
                17 => Some(i64::from(self.digits())),
                0 | 76 | 88 => Some(1),
                _ => None,
            }
        } else {
            None
        }
    }

    fn symbol_info_string(&self, symbol: &str, property: i32) -> Option<String> {
        if symbol == "TEST" && property == 20 {
            Some("Test symbol".to_owned())
        } else {
            None
        }
    }
}

fn make_bars(count: usize) -> Vec<Bar> {
    (0..count)
        .map(|i| {
            let base = i as f64;
            Bar {
                time: 1_700_000_000 + (i as i64) * 3600,
                open: base + 1.0,
                high: base + 2.0,
                low: base,
                close: base + 1.0,
                tick_volume: 100 + i as i64,
                real_volume: 200 + i as i64,
                spread: 2,
            }
        })
        .collect()
}

#[test]
fn indicator_average_metadata_and_buffers_match_expected_values() {
    let source = include_str!("../corpus/valid/indicator_average.mq5");
    let truncated = parse(source, &ParseOptions::default());
    assert!(truncated.diagnostics.is_empty());
    let checked = truncated.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);

    let metadata = &lowered.indicator;
    assert!(metadata.chart_window);
    assert!(!metadata.separate_window);
    assert_eq!(metadata.buffer_count, 2);
    assert_eq!(metadata.plot_count, 2);
    assert_eq!(metadata.plots.len(), 2);
    assert_eq!(metadata.plots[0].draw_type, 1);
    assert_eq!(metadata.plots[0].colors, vec![0x00FFFF, 0xFFFF00]);
    assert_eq!(metadata.plots[0].width, 1);
    assert_eq!(metadata.plots[0].style, 0);
    assert_eq!(metadata.plots[0].labels, vec!["Average", "Signal"]);
    assert_eq!(metadata.levels.len(), 1);
    assert_eq!(metadata.levels[0].value, 50.0);
    assert_eq!(metadata.levels[0].style, 2);
    assert_eq!(
        metadata.descriptions,
        vec!["Corpus: moving average style indicator"]
    );
    assert_eq!(
        metadata.inputs,
        vec!["Period", "Shift", "LineColor", "StartTime"]
    );
    assert_eq!(metadata.input_definitions.len(), 4);
    assert_eq!(metadata.input_definitions[0].id, "Period");
    assert_eq!(
        metadata.input_definitions[0].kind,
        degenview_mql::indicator::InputKind::Int
    );
    assert_eq!(
        metadata.input_definitions[0].default,
        degenview_mql::indicator::InputDefault::Int(14)
    );
    assert_eq!(
        metadata.input_definitions[2].kind,
        degenview_mql::indicator::InputKind::Color
    );
    assert_eq!(
        metadata.input_definitions[3].kind,
        degenview_mql::indicator::InputKind::Datetime
    );
    assert!(metadata.on_init.is_some());
    assert!(metadata.on_calculate.is_some());

    let host = TestHost::new(make_bars(100));
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    assert_eq!(interp.indicator_metadata().short_name, "Corpus Average(14)");
    assert_eq!(interp.indicator_metadata().digits, Some(5));
    assert_eq!(interp.indicator_metadata().plots[0].draw_begin, 14);
    assert_eq!(
        interp.indicator_metadata().plots[0].colors,
        vec![0x00C8FF, 0xFFFF00]
    );
    assert_eq!(interp.indicator_metadata().plots[0].empty_value, f64::MAX);

    let result = interp.run_on_calculate(0).unwrap();
    assert_eq!(result.return_value, 100);
    assert_eq!(result.buffers.len(), 2);
    assert_eq!(result.buffers[0].index, 0);
    assert_eq!(result.buffers[0].values.len(), 100);
    assert_eq!(result.buffers[0].values[14], 8.5);
    assert_eq!(result.buffers[0].values[99], 93.5);
    assert_eq!(result.buffers[1].values[99], 93.0);
    assert_eq!(result.metadata.plots[0].draw_begin, 14);
}

#[test]
fn series_and_symbol_builtins_read_host_data() {
    let source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return 0; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    double copied[];
    int n = CopyClose(_Symbol, _Period, 0, 3, copied);
    Out[0] = n;
    Out[1] = iClose(_Symbol, _Period, 1);
    Out[2] = Bars(_Symbol, _Period);
    Out[3] = SeriesInfoInteger(_Symbol, _Period, SERIES_BARS_COUNT);
    Out[4] = SymbolInfoDouble(_Symbol, SYMBOL_DIGITS);
    Out[5] = SymbolInfoInteger(_Symbol, SYMBOL_SPREAD);
    Out[6] = Digits();
    Out[7] = Period();
    Out[8] = Point();
    Out[9] = copied[0];
    Out[10] = copied[2];
    Out[11] = iBarShift(_Symbol, _Period, time[99]);
    Out[12] = iHighest(_Symbol, _Period, MODE_HIGH, 5, 0);
    Out[13] = iLowest(_Symbol, _Period, MODE_LOW, 5, 0);
    Out[14] = StringLen(SymbolInfoString(_Symbol, SYMBOL_DESCRIPTION)) > 0 ? 1.0 : 0.0;
    return rates_total;
}
"#;
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let metadata = &lowered.indicator;
    assert_eq!(metadata.buffer_count, 1);
    assert_eq!(metadata.plot_count, 1);
    let host = TestHost::new(make_bars(100));
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    let out = &result.buffers[0].values;
    assert_eq!(out[0], 3.0);
    assert_eq!(out[1], 99.0); // iClose shift 1: bar 98 close = 99
    assert_eq!(out[2], 100.0);
    assert_eq!(out[3], 100.0);
    assert_eq!(out[4], 5.0);
    assert_eq!(out[5], 2.0);
    assert_eq!(out[6], 5.0);
    assert_eq!(out[7], 16385.0);
    assert!((out[8] - 0.00001).abs() < 1e-12);
    assert_eq!(out[9], 98.0); // copied oldest of last 3 bars: bar 97 close
    assert_eq!(out[10], 100.0);
    assert_eq!(out[11], 0.0); // newest bar shift is 0
    assert_eq!(out[12], 0.0); // highest high among last 5 bars is newest -> shift 0
    assert_eq!(out[13], 4.0); // lowest low is oldest of last 5 -> shift 4
    assert_eq!(out[14], 1.0);
}

#[test]
fn builtin_ma_handle_and_copy_buffer() {
    let source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    int handle = iMA(_Symbol, _Period, 3, 0, MODE_SMA, PRICE_CLOSE);
    double buf[];
    int copied = CopyBuffer(handle, 0, 0, 2, buf);
    Out[0] = handle >= 0 ? 1.0 : 0.0;
    Out[1] = copied;
    Out[2] = buf[0];
    Out[3] = buf[1];
    Out[4] = BarsCalculated(handle);
    Out[5] = IndicatorRelease(handle) ? 1.0 : 0.0;
    Out[6] = BarsCalculated(handle);
    int rsi_handle = iRSI(_Symbol, _Period, 3, PRICE_CLOSE);
    double rsi_buf[];
    Out[7] = CopyBuffer(rsi_handle, 0, 0, 1, rsi_buf);
    Out[8] = rsi_buf[0];
    return rates_total;
}
"#;
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let host = TestHost::new(make_bars(100));
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    let out = &result.buffers[0].values;
    assert_eq!(out[0], 1.0);
    assert_eq!(out[1], 2.0);
    assert_eq!(out[2], 98.0);
    assert_eq!(out[3], 99.0);
    assert_eq!(out[4], 100.0);
    assert_eq!(out[5], 1.0);
    assert_eq!(out[6], 0.0);
    assert_eq!(out[7], 1.0);
    assert_eq!(out[8], 100.0);
}

struct CsvHost {
    symbol: String,
    period: i32,
    digits: i32,
    point: f64,
    bars: Vec<Bar>,
    clock: FixedHost,
}

impl Host for CsvHost {
    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }
    fn symbol(&self) -> &str {
        &self.symbol
    }
    fn period(&self) -> i32 {
        self.period
    }
    fn digits(&self) -> i32 {
        self.digits
    }
    fn point(&self) -> f64 {
        self.point
    }
    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if symbol == self.symbol && period == self.period {
            Some(&self.bars)
        } else {
            None
        }
    }
    fn custom_indicator_source(&self, name: &str) -> Option<&str> {
        if name == "SmaSample" {
            Some(include_str!("../oracle/indicators/SmaSample.mq5"))
        } else {
            None
        }
    }
}

fn compare_sma_fixture(symbol: &str, period: i32, csv: &str, bar_count: usize) {
    let mut lines = csv.lines();
    let header = lines.next().unwrap_or("");
    assert!(header.contains("values="));
    let mut bars = Vec::new();
    let mut expected = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != 9 {
            continue;
        }
        bars.push(Bar {
            time: fields[0].parse().unwrap(),
            open: fields[1].parse().unwrap(),
            high: fields[2].parse().unwrap(),
            low: fields[3].parse().unwrap(),
            close: fields[4].parse().unwrap(),
            tick_volume: fields[5].parse().unwrap(),
            real_volume: fields[6].parse().unwrap(),
            spread: fields[7].parse().unwrap(),
        });
        expected.push(fields[8].parse::<f64>().unwrap());
    }
    assert_eq!(bars.len(), bar_count);
    let host = CsvHost {
        symbol: symbol.to_owned(),
        period,
        digits: 5,
        point: 0.00001,
        bars,
        clock: FixedHost::default(),
    };
    let parsed = parse(
        include_str!("../oracle/indicators/SmaSample.mq5"),
        &ParseOptions::default(),
    );
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    assert_eq!(result.return_value, bar_count as i64);
    assert_eq!(interp.indicator_metadata().short_name, "SMA(14)");
    assert_eq!(interp.indicator_metadata().plots[0].draw_begin, 14);
    let values = &result.buffers[0].values;
    assert_eq!(values.len(), bar_count);
    let mut compared = 0usize;
    for (index, (got, want)) in values.iter().zip(expected.iter()).enumerate().skip(13) {
        assert!(
            (got - want).abs() < 1e-6,
            "bar {index}: ours {got} mt5 {want}"
        );
        compared += 1;
    }
    assert_eq!(compared, bar_count - 13);
}

#[test]
fn oracle_indicator_sma_eurusd_h1_matches_mt5_buffer() {
    compare_sma_fixture(
        "EURUSD",
        16385,
        include_str!("../oracle/measurements/indicator_sma_eurusd_h1.csv"),
        200,
    );
}

#[test]
fn oracle_indicator_sma_gbpusd_h4_matches_mt5_buffer() {
    compare_sma_fixture(
        "GBPUSD",
        16388,
        include_str!("../oracle/measurements/indicator_sma_gbpusd_h4.csv"),
        150,
    );
}

#[test]
fn events_and_buffer_resize_protection() {
    let source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int g_timer_ticks = 0;
long g_event_id = 0;
long g_event_lparam = 0;
double g_event_dparam = 0.0;
string g_event_sparam = "";
int OnInit()
{
    SetIndexBuffer(0, Out, INDICATOR_DATA);
    EventSetMillisecondTimer(250);
    EventChartCustom(7, 3, 1.5, "payload");
    return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    ResetLastError();
    Out[0] = g_timer_ticks;
    Out[1] = (double)g_event_id;
    Out[2] = (double)g_event_lparam;
    Out[3] = g_event_dparam;
    Out[4] = (double)StringLen(g_event_sparam);
    Out[5] = (double)ArrayResize(Out, 10);
    Out[6] = (double)GetLastError();
    return rates_total;
}
void OnTimer() { g_timer_ticks++; }
void OnChartEvent(const int id, const long &lparam, const double &dparam, const string &sparam)
{
    g_event_id = id;
    g_event_lparam = lparam;
    g_event_dparam = dparam;
    g_event_sparam = sparam;
}
"#;
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let host = TestHost::new(make_bars(50));
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    assert_eq!(interp.timer_interval_ms(), Some(250));
    assert!(interp.timer_is_millisecond());
    interp.run_on_timer().unwrap();
    interp.run_on_timer().unwrap();
    let event = interp
        .take_chart_custom_event()
        .expect("custom event queued");
    assert_eq!(event.0, 1007);
    assert_eq!(event.1, 3);
    assert_eq!(event.2, 1.5);
    assert_eq!(event.3, "payload");
    interp
        .run_on_chart_event(event.0, event.1, event.2, &event.3)
        .unwrap();
    let result = interp.run_on_calculate(0).unwrap();
    let out = &result.buffers[0].values;
    assert_eq!(out[0], 2.0);
    assert_eq!(out[1], 1007.0);
    assert_eq!(out[2], 3.0);
    assert_eq!(out[3], 1.5);
    assert_eq!(out[4], 7.0);
    assert_eq!(out[5], -1.0);
    assert_eq!(out[6], 4007.0);
}

#[test]
fn icustom_runs_nested_indicator_from_host_source() {
    let csv = include_str!("../oracle/measurements/indicator_sma_eurusd_h1.csv");
    let mut lines = csv.lines();
    let _ = lines.next();
    let mut bars = Vec::new();
    let mut expected = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != 9 {
            continue;
        }
        bars.push(Bar {
            time: fields[0].parse().unwrap(),
            open: fields[1].parse().unwrap(),
            high: fields[2].parse().unwrap(),
            low: fields[3].parse().unwrap(),
            close: fields[4].parse().unwrap(),
            tick_volume: fields[5].parse().unwrap(),
            real_volume: fields[6].parse().unwrap(),
            spread: fields[7].parse().unwrap(),
        });
        expected.push(fields[8].parse::<f64>().unwrap());
    }
    let host = CsvHost {
        symbol: "EURUSD".to_owned(),
        period: 16385,
        digits: 5,
        point: 0.00001,
        bars,
        clock: FixedHost::default(),
    };
    let source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit()
{
    SetIndexBuffer(0, Out, INDICATOR_DATA);
    return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    int handle = iCustom("EURUSD", PERIOD_H1, "SmaSample", 14);
    if(handle == INVALID_HANDLE)
    {
        Out[0] = -1.0;
        return rates_total;
    }
    double vals[];
    int n = CopyBuffer(handle, 0, 0, 150, vals);
    Out[0] = n;
    for(int i = 0; i < n && i + 1 < rates_total; i++)
        Out[i + 1] = vals[i];
    return rates_total;
}
"#;
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    let out = &result.buffers[0].values;
    assert_eq!(out[0], 150.0);
    for j in 0..150usize {
        let got = out[j + 1];
        let want = expected[50 + j];
        assert!((got - want).abs() < 1e-6, "j {j}: ours {got} mt5 {want}");
    }
    // Unknown custom indicator fails cleanly.
    let bad_source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    int handle = iCustom("EURUSD", PERIOD_H1, "MissingIndicator");
    Out[0] = (double)handle;
    Out[1] = (double)GetLastError();
    return rates_total;
}
"#;
    let parsed = parse(bad_source, &ParseOptions::default());
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    assert_eq!(result.buffers[0].values[0], -1.0);
    assert_eq!(result.buffers[0].values[1], 4802.0);
}

#[test]
fn oracle_builtin_indicators_match_mt5_on_fixture() {
    let csv = include_str!("../oracle/measurements/builtin_eurusd_h1.csv");
    let mut lines = csv.lines();
    let header = lines.next().unwrap_or("");
    assert!(header.contains("bars=200"));
    let mut bars = Vec::new();
    let mut columns: Vec<[f64; 30]> = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != 30 {
            continue;
        }
        let values: Vec<f64> = fields.iter().map(|v| v.parse::<f64>().unwrap()).collect();
        let row: [f64; 30] = values.try_into().unwrap();
        bars.push(Bar {
            time: row[0] as i64,
            open: row[1],
            high: row[2],
            low: row[3],
            close: row[4],
            tick_volume: row[5] as i64,
            real_volume: row[6] as i64,
            spread: row[7] as i32,
        });
        columns.push(row);
    }
    assert_eq!(bars.len(), 200);
    let host = CsvHost {
        symbol: "EURUSD".to_owned(),
        period: 16385,
        digits: 5,
        point: 0.00001,
        bars,
        clock: FixedHost::default(),
    };
    let source = include_str!("../oracle/indicators/BuiltinHandles.mq5");
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let lowered = lower(checked.program);
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let result = interp.run_on_calculate(0).unwrap();
    assert_eq!(result.buffers.len(), 22);

    let check_range = |buffer: usize, column: usize, from: usize, to: usize, tol: f64| {
        let values = &result.buffers[buffer].values;
        for index in from..to {
            let got = values[index];
            let want = columns[index][column];
            assert!(
                (got - want).abs() <= tol,
                "buffer {buffer} col {column} bar {index}: ours {got} mt5 {want} diff {}",
                (got - want).abs()
            );
        }
    };
    // Exact deterministic formulas (after their warm-up bars).
    check_range(0, 8, 13, 200, 1e-7); // SMA
    check_range(3, 11, 13, 200, 1e-7); // LWMA
    check_range(5, 13, 20, 200, 1e-7); // ATR (SMA)
    check_range(6, 14, 25, 200, 1e-7); // StdDev
    check_range(7, 15, 14, 200, 1e-7); // Momentum
    check_range(8, 16, 20, 200, 1e-6); // CCI
    check_range(10, 28, 0, 200, 1e-6); // Volumes
    check_range(13, 17, 25, 200, 1e-7); // Bands middle
    check_range(14, 18, 25, 200, 1e-7); // Bands upper
    check_range(15, 19, 25, 200, 1e-7); // Bands lower
    // Recursive averages depend on older MT5 history before our 200-bar window; at the
    // trailing bars the difference has decayed below the tolerances below.
    check_range(1, 9, 150, 200, 1e-5); // EMA
    check_range(2, 10, 150, 200, 1e-5); // SMMA
    check_range(4, 12, 180, 200, 1e-4); // RSI
    check_range(11, 20, 100, 200, 1e-5); // MACD main
    check_range(12, 21, 180, 200, 1e-4); // MACD signal
    // Stochastic uses smoothed numerator/denominator; ADX uses EMA of DM/TR ratios.
    check_range(16, 22, 20, 200, 1e-6); // Stochastic main
    check_range(17, 23, 20, 200, 1e-6); // Stochastic signal
    check_range(18, 24, 150, 200, 1e-4); // ADX main
    check_range(19, 25, 150, 200, 1e-4); // ADX +DI
    check_range(20, 26, 150, 200, 1e-4); // ADX -DI
    // OBV is cumulative from full MT5 history; differences between adjacent bars match.
    let obv = &result.buffers[9].values;
    for index in 1..200 {
        let ours_delta = obv[index] - obv[index - 1];
        let mt5_delta = columns[index][27] - columns[index - 1][27];
        assert!(
            (ours_delta - mt5_delta).abs() < 1e-6,
            "OBV delta bar {index}: ours {ours_delta} mt5 {mt5_delta}"
        );
    }
}

#[test]
fn second_calculation_keeps_earlier_buffer_values() {
    let source = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return 0; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = prev_calculated > 0 ? prev_calculated - 1 : 0; i < rates_total; i++)
        Out[i] = close[i];
    return rates_total;
}
"#;
    let parsed = parse(source, &ParseOptions::default());
    assert!(
        parsed.diagnostics.is_empty(),
        "{}",
        parsed.render_diagnostics()
    );
    let checked = parsed.check();
    assert!(checked.is_ok());
    let lowered = lower(checked.program);
    let host = TestHost::new(make_bars(3));
    let mut interp = Interpreter::new(lowered, &host, Limits::default());
    assert_eq!(interp.run_on_init().unwrap(), 0);
    let first = interp.run_on_calculate(0).unwrap();
    assert_eq!(first.buffers[0].values, vec![1.0, 2.0, 3.0]);
    let second = interp.run_on_calculate(first.return_value).unwrap();
    assert_eq!(second.buffers[0].values, vec![1.0, 2.0, 3.0]);
    assert_eq!(second.return_value, 3);
}
