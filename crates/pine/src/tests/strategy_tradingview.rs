//! `strategy.*` money figures against TradingView: probe scripts run on NASDAQ:AAPL 1h
//! (2026-12-24), with the bars and the values TradingView printed for them.

use super::language::value;
use crate::compiler::program::SymbolInfo;
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;
use degenview_market_core::Kline;
use std::collections::HashMap;

const EXCURSION_BARS: [[f64; 4]; 44] = [
    [330.05, 330.29, 329.56, 329.71],
    [329.69, 330.38, 327.65, 327.67],
    [326.61, 327.31, 323.2, 325.87],
    [325.87, 325.97, 323.29, 324.33],
    [324.3, 325.53, 324.17, 324.62],
    [324.62, 327.55, 324.51, 326.6],
    [326.6, 328.5, 326.5, 326.93],
    [326.94, 327.51, 326.47, 326.59],
    [326.57, 328.01, 325.31, 326.5],
    [326.14, 328.16, 324.99, 327.03],
    [327.03, 328.31, 326.21, 327.83],
    [327.9, 329.37, 327.9, 329.26],
    [329.27, 329.89, 328.88, 329.51],
    [329.52, 329.58, 328.13, 328.73],
    [328.72, 329.4, 327.96, 328.94],
    [328.99, 329.03, 327.45, 328.74],
    [331.93, 335.08, 326.33, 334.45],
    [334.45, 338.06, 334.4, 338.01],
    [338.01, 338.6, 337.23, 338.03],
    [338.0, 338.0, 336.65, 337.63],
    [337.62, 338.22, 337.4, 337.98],
    [337.94, 338.27, 337.02, 337.13],
    [337.12, 338.8, 335.11, 338.02],
    [336.2, 341.41, 336.04, 340.78],
    [340.76, 341.92, 340.31, 340.95],
    [340.96, 340.98, 338.84, 339.35],
    [339.37, 341.42, 339.36, 341.01],
    [341.03, 341.73, 340.75, 340.88],
    [340.85, 341.79, 340.75, 341.61],
    [341.6, 342.6, 341.52, 341.91],
    [345.03, 345.62, 342.59, 344.33],
    [344.31, 344.35, 341.03, 341.4],
    [341.37, 342.24, 340.88, 340.89],
    [340.85, 341.87, 340.71, 341.82],
    [341.82, 342.24, 341.33, 341.43],
    [341.43, 341.99, 341.28, 341.72],
    [341.69, 342.33, 341.01, 341.58],
    [342.47, 342.95, 340.41, 341.18],
    [341.2, 341.8, 340.7, 341.29],
    [341.27, 341.9, 341.1, 341.64],
    [341.64, 342.36, 341.53, 342.34],
    [342.34, 343.08, 342.3, 342.93],
    [342.92, 343.11, 342.18, 342.26],
    [342.28, 342.65, 342.05, 342.25],
];

/// `k,open,high,low,close,position,netprofit,max_drawdown,max_runup` per bar, no commission: a
/// long, a short, a long and one left open.
const EXCURSIONS: &str = "1,330.05,330.29,329.56,329.71,10,0,4.9,2.4;2,329.69,330.38,327.65,327.67,10,0,24,3.3;3,326.61,327.31,323.2,325.87,10,0,68.5,3.3;4,325.87,325.97,323.29,324.33,10,0,68.5,3.3;5,324.3,325.53,324.17,324.62,10,0,68.5,3.3;6,324.62,327.55,324.51,326.6,10,0,68.5,3.3;7,326.6,328.5,326.5,326.93,10,0,68.5,3.3;8,326.94,327.51,326.47,326.59,10,0,68.5,3.3;9,326.57,328.01,325.31,326.5,10,0,68.5,3.3;10,326.14,328.16,324.99,327.03,0,-39.1,68.5,3.3;11,327.03,328.31,326.21,327.83,0,-39.1,68.5,3.3;12,327.9,329.37,327.9,329.26,0,-39.1,68.5,3.3;13,329.27,329.89,328.88,329.51,-10,-39.1,68.5,3.9;14,329.52,329.58,328.13,328.73,-10,-39.1,68.5,11.4;15,328.72,329.4,327.96,328.94,-10,-39.1,68.5,13.1;16,328.99,329.03,327.45,328.74,-10,-39.1,68.5,18.2;17,331.93,335.08,326.33,334.45,-10,-39.1,97.2,29.4;18,334.45,338.06,334.4,338.01,-10,-39.1,127,29.4;19,338.01,338.6,337.23,338.03,-10,-39.1,132.4,29.4;20,338,338,336.65,337.63,-10,-39.1,132.4,29.4;21,337.62,338.22,337.4,337.98,0,-122.6,132.4,29.4;22,337.94,338.27,337.02,337.13,0,-122.6,132.4,29.4;23,337.12,338.8,335.11,338.02,0,-122.6,132.4,29.4;24,336.2,341.41,336.04,340.78,10,-122.6,132.4,52.1;25,340.76,341.92,340.31,340.95,10,-122.6,132.4,57.2;26,340.96,340.98,338.84,339.35,10,-122.6,132.4,57.2;27,339.37,341.42,339.36,341.01,10,-122.6,132.4,57.2;28,341.03,341.73,340.75,340.88,10,-122.6,132.4,57.2;29,340.85,341.79,340.75,341.61,10,-122.6,132.4,57.2;30,341.6,342.6,341.52,341.91,10,-122.6,132.4,64;31,345.03,345.62,342.59,344.33,10,-122.6,132.4,94.2;32,344.31,344.35,341.03,341.4,0,-41.5,132.4,94.2;33,341.37,342.24,340.88,340.89,0,-41.5,132.4,94.2;34,340.85,341.87,340.71,341.82,10,-41.5,132.4,94.2;35,341.82,342.24,341.33,341.43,10,-41.5,132.4,95;36,341.43,341.99,341.28,341.72,10,-41.5,132.4,95;37,341.69,342.33,341.01,341.58,10,-41.5,132.4,95.9;38,342.47,342.95,340.41,341.18,10,-41.5,132.4,102.1;39,341.2,341.8,340.7,341.29,10,-41.5,132.4,102.1;40,341.27,341.9,341.1,341.64,10,-41.5,132.4,102.1;41,341.64,342.36,341.53,342.34,10,-41.5,132.4,102.1;42,342.34,343.08,342.3,342.93,10,-41.5,132.4,103.4;43,342.92,343.11,342.18,342.26,10,-41.5,132.4,103.7;44,342.28,342.65,342.05,342.25,10,-41.5,132.4,103.7;";

const FEE_BARS: [[f64; 4]; 12] = [
    [337.12, 338.8, 335.11, 338.015],
    [336.195, 341.41, 336.04, 340.78],
    [340.76, 341.92, 340.31, 340.95],
    [340.96, 340.98, 338.84, 339.35],
    [339.37, 341.42, 339.36, 341.01],
    [341.03, 341.73, 340.75, 340.875],
    [340.85, 341.79, 340.75, 341.61],
    [341.6, 342.6, 341.52, 341.91],
    [345.025, 345.62, 342.59, 344.33],
    [344.31, 344.35, 341.03, 341.4],
    [341.37, 342.24, 340.88, 340.89],
    [340.85, 341.87, 340.71, 341.82],
];

/// `k,open,high,low,close,netprofit,max_drawdown,max_runup,max_runup_percent` per bar, 50 an
/// order: a long closed in two parts.
const FEES: &str = "23,337.12,338.8,335.11,338.015,0,0,0,0;24,336.195,341.41,336.04,340.78,-50,66,521,0.51856;25,340.76,341.92,340.31,340.95,-50,66,572,0.56903;26,340.96,340.98,338.84,339.35,-50,66,572,0.56903;27,339.37,341.42,339.36,341.01,26.8,66,572,0.56903;28,341.03,341.73,340.75,340.875,26.8,66,572,0.56903;29,340.85,341.79,340.75,341.61,26.8,66,572,0.56903;30,341.6,342.6,341.52,341.91,26.8,66,572,0.56903;31,345.025,345.62,342.59,344.33,26.8,66,642,0.63822;32,344.31,344.35,341.03,341.4,463.4,66,642,0.63822;33,341.37,342.24,340.88,340.89,463.4,66,642,0.63822;34,340.85,341.87,340.71,341.82,463.4,66,642,0.63822;";

fn run(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    let source = format!(
        "//@version=6\nstrategy(\"T\", initial_capital=100000, default_qty_type=strategy.fixed, \
         default_qty_value=10, margin_long=0, margin_short=0{declaration})\n{body}"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo {
            min_tick: Some(0.01),
            ..SymbolInfo::default()
        },
        None,
        None,
    );
    let bars: Vec<Kline> = bars
        .iter()
        .enumerate()
        .map(|(index, &[open, high, low, close])| Kline {
            open_time: index as i64 * 3_600_000,
            close_time: (index as i64 + 1) * 3_600_000 - 1,
            open,
            high,
            low,
            close,
            volume: 1.0,
        })
        .collect();
    if let Err(error) = session.evaluate(&bars) {
        panic!("{error:?}");
    }
    session
}

/// The bars of a probe, after one more for the bar its first order is placed on.
fn after_a_signal_bar(bars: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let mut all = vec![[bars[0][0]; 4]];
    all.extend_from_slice(bars);
    all
}

fn text(session: &Session, name: &str) -> String {
    match value(session, name) {
        RuntimeValue::String(text) => text,
        other => panic!("{name} is {other:?}"),
    }
}

#[test]
fn drawdown_and_run_up_are_measured_from_realized_equity_at_every_price() {
    let session = run(
        "",
        "k = bar_index\n\
         if k == 0\n    strategy.entry(\"L\", strategy.long)\n\
         if k == 9\n    strategy.close(\"L\")\n\
         if k == 12\n    strategy.entry(\"S\", strategy.short)\n\
         if k == 20\n    strategy.close(\"S\")\n\
         if k == 23\n    strategy.entry(\"M\", strategy.long)\n\
         if k == 31\n    strategy.close(\"M\")\n\
         if k == 33\n    strategy.entry(\"N\", strategy.long)\n\
         var string out = \"\"\n\
         f(x) => str.tostring(x, \"#.##\")\n\
         if k >= 1\n    out := out + str.tostring(k) + \",\" + f(open) + \",\" + f(high) + \",\" + f(low) + \",\" + f(close) + \",\" + f(strategy.position_size) + \",\" + f(strategy.netprofit) + \",\" + f(strategy.max_drawdown) + \",\" + f(strategy.max_runup) + \";\"\n",
        &after_a_signal_bar(&EXCURSION_BARS),
    );
    assert_eq!(text(&session, "out"), EXCURSIONS);
}

#[test]
fn net_profit_and_run_up_count_the_commission_of_open_trades() {
    // The probe's first bar is k = 23, when the order is placed.
    let session = run(
        ", commission_type=strategy.commission.cash_per_order, commission_value=50",
        "k = bar_index + 23\n\
         if k == 23\n    strategy.entry(\"M\", strategy.long, qty=100)\n\
         if k == 26\n    strategy.close(\"M\", qty=40)\n\
         if k == 31\n    strategy.close(\"M\")\n\
         var string out = \"\"\n\
         f(x) => str.tostring(x, \"#.#####\")\n\
         out := out + str.tostring(k) + \",\" + f(open) + \",\" + f(high) + \",\" + f(low) + \",\" + f(close) + \",\" + f(strategy.netprofit) + \",\" + f(strategy.max_drawdown) + \",\" + f(strategy.max_runup) + \",\" + f(strategy.max_runup_percent) + \";\"\n",
        &FEE_BARS,
    );
    assert_eq!(text(&session, "out"), FEES);
}

#[test]
fn open_profit_is_gross_and_a_trades_profit_is_net_of_both_commissions() {
    // 100 bought at 336.2 and sold at 344.31, then 300 bought at 340.85 and held at 342.25.
    let mut bars = vec![[336.0; 4], [336.2; 4]];
    bars.resize(9, [340.0; 4]);
    bars.extend([[344.31; 4], [344.31; 4], [340.85; 4], [342.25; 4]]);
    let session = run(
        ", commission_type=strategy.commission.cash_per_order, commission_value=5",
        "if bar_index == 0\n    strategy.entry(\"M\", strategy.long, qty=100)\n\
         if bar_index == 8\n    strategy.close(\"M\")\n\
         if bar_index == 10\n    strategy.entry(\"N\", strategy.long, qty=300)\n\
         net = strategy.netprofit\n\
         net_pct = strategy.netprofit_percent\n\
         open_total = strategy.openprofit\n\
         open_pct = strategy.openprofit_percent\n\
         eq = strategy.equity\n\
         trade = strategy.opentrades.profit(0)\n\
         trade_pct = strategy.opentrades.profit_percent(0)\n",
        &bars,
    );
    for (name, expected) in [
        ("net", 796.0),
        ("net_pct", 0.796),
        ("open_total", 420.0),
        ("open_pct", 0.41668),
        ("eq", 101_216.0),
        ("trade", 410.0),
        ("trade_pct", 0.40094),
    ] {
        let RuntimeValue::Float(got) = value(&session, name) else {
            panic!("{name} is a number");
        };
        assert!((got - expected).abs() < 1e-5, "{name}: {got} != {expected}");
    }
}
