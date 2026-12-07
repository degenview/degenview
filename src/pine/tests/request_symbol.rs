//! Inside a request `syminfo.*`, `session.*` and the tick size are the requested symbol's, as
//! TradingView reads them (measured 2026-12-07: `BINANCE:BTCUSDT` from a `NASDAQ:AAPL` chart, and
//! `NASDAQ:AAPL` and `OANDA:EURUSD` from a `BINANCE:BTCUSDT` one). `syminfo.main_tickerid` stays
//! the chart's.

use crate::pine::compiler::NoLibraries;
use crate::pine::compiler::program::SymbolInfo;
use crate::pine::runtime::execution::ExecutionController;
use crate::pine::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::pine::syntax::token::Limits;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;
use std::collections::HashMap;

const HOUR: i64 = 3_600_000;
/// 24 Nov 2026 00:00 UTC; New York's session is 14:30 to 21:00 UTC.
const TUESDAY: i64 = 1_795_564_800_000;

fn candle(open_time: i64, price: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + HOUR - 1,
        open: price,
        high: price,
        low: price,
        close: price,
        volume: 1.0,
    }
}

/// Hourly candles from `first` on, all at `price`.
fn hours(first: i64, count: i64, price: f64) -> Vec<Kline> {
    (0..count)
        .map(|hour| candle(first + hour * HOUR, price))
        .collect()
}

fn pair() -> SymbolInfo {
    SymbolInfo {
        currency: "USD".to_owned(),
        kind: "forex".to_owned(),
        ..SymbolInfo::of_ticker_id("oanda:EUR_USD")
    }
}

fn coin() -> SymbolInfo {
    SymbolInfo {
        currency: "USDT".to_owned(),
        ..SymbolInfo::of_ticker_id("binance:BTCUSDT")
    }
}

fn stock() -> SymbolInfo {
    SymbolInfo {
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        ..SymbolInfo::of_ticker_id("alpaca:AAPL")
    }
}

/// The other markets: the pair at five decimals, the coin and the stock at two.
struct Markets;

impl SecurityDataProvider for Markets {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        let price = if key.symbol == pair().ticker_id {
            1.23456
        } else if key.symbol == coin().ticker_id {
            500.25
        } else {
            200.5
        };
        Some(hours(TUESDAY, 48, price))
    }

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        [pair(), coin(), stock()]
            .into_iter()
            .find(|info| info.ticker_id == symbol)
            .unwrap_or_else(|| SymbolInfo::of_ticker_id(symbol))
    }
}

/// The values `body` plots on the last of `bars`, hourly bars of `chart`.
fn last_plots(chart: SymbolInfo, bars: &[Kline], body: &str) -> Vec<Option<f64>> {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        chart,
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Markets)),
        None,
    )
    .expect("compiles")
    .with_bar_seconds(3_600.0);
    let now = bars.last().expect("bars").close_time + 1;
    let update = chart.update(bars, None, now);
    assert!(update.error.is_none(), "{:?}", update.error);
    update
        .output
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect()
}

/// The conditions of `conditions` that are not true on the last bar of a chart of the coin.
fn untrue<'a>(declarations: &str, conditions: &[&'a str]) -> Vec<&'a str> {
    let plots: Vec<String> = conditions
        .iter()
        .map(|condition| format!("plot(({condition}) ? 1 : 0)"))
        .collect();
    let body = format!("{declarations}\n{}", plots.join("\n"));
    let values = last_plots(coin(), &hours(TUESDAY, 20, 500.25), &body);
    conditions
        .iter()
        .zip(values)
        .filter(|(_, value)| *value != Some(1.0))
        .map(|(condition, _)| *condition)
        .collect()
}

#[test]
fn syminfo_and_the_tick_size_are_the_requested_symbols() {
    let asked =
        |expression: &str| format!("request.security(\"oanda:EUR_USD\", \"60\", {expression})");
    let conditions = [
        asked("syminfo.ticker") + " == \"EUR_USD\"",
        asked("syminfo.root") + " == \"EUR_USD\"",
        asked("syminfo.tickerid") + " == \"oanda:EUR_USD\"",
        asked("syminfo.prefix") + " == \"OANDA\"",
        asked("syminfo.type") + " == \"forex\"",
        asked("syminfo.currency") + " == \"USD\"",
        "request.security(\"alpaca:AAPL\", \"60\", syminfo.timezone) == \"America/New_York\""
            .to_owned(),
        "syminfo.timezone == \"Etc/UTC\"".to_owned(),
        asked("syminfo.mintick") + " == 0.00001",
        asked("syminfo.pricescale") + " == 100000",
        asked("str.tostring(1.0 / 3, format.mintick)") + " == \"0.33333\"",
        asked("math.round_to_mintick(1.0 / 3)") + " == 0.33333",
        asked("syminfo.main_tickerid") + " == \"binance:BTCUSDT\"",
        // The chart reads its own again once the request is done.
        "syminfo.ticker == \"BTCUSDT\"".to_owned(),
        "syminfo.mintick == 0.01".to_owned(),
    ];
    let conditions: Vec<&str> = conditions.iter().map(String::as_str).collect();
    assert_eq!(untrue("", &conditions), Vec::<&str>::new());
}

#[test]
fn a_variable_a_request_reads_is_computed_on_the_requested_symbol() {
    assert_eq!(
        untrue(
            "t = syminfo.ticker\nvar kept = syminfo.type\nf() => syminfo.mintick",
            &[
                "request.security(\"oanda:EUR_USD\", \"60\", t) == \"EUR_USD\"",
                "request.security(\"oanda:EUR_USD\", \"60\", kept) == \"forex\"",
                "request.security(\"oanda:EUR_USD\", \"60\", f()) == 0.00001",
                "t == \"BTCUSDT\"",
                "f() == 0.01",
            ],
        ),
        Vec::<&str>::new()
    );
}

/// A request inside a request starts from the requested symbol: its `syminfo.tickerid` names it,
/// and the chart's name means the chart's data again.
#[test]
fn a_request_inside_a_request_starts_from_the_requested_symbol() {
    assert_eq!(
        untrue(
            "inner(name) => request.security(name, \"60\", close)\n\
             outer(name) => request.security(\"oanda:EUR_USD\", \"60\", inner(name))",
            &[
                "request.security(\"oanda:EUR_USD\", \"60\", request.security(syminfo.tickerid, \"240\", syminfo.ticker)) == \"EUR_USD\"",
                "outer(\"oanda:EUR_USD\") == 1.23456",
                "outer(\"binance:BTCUSDT\") == 500.25",
                "request.security(\"oanda:EUR_USD\", \"60\", request.security(syminfo.tickerid, \"240\", close)) == 1.23456",
            ],
        ),
        Vec::<&str>::new()
    );
}

/// Intrabars of another symbol are that symbol's, at the chart's own timeframe too.
#[test]
fn lower_timeframe_values_of_another_symbol_are_its_own() {
    assert_eq!(
        untrue(
            "last(a) => array.size(a) > 0 ? array.get(a, array.size(a) - 1) : na",
            &[
                "last(request.security_lower_tf(\"oanda:EUR_USD\", \"60\", close)) == 1.23456",
                "last(request.security_lower_tf(\"oanda:EUR_USD\", \"60\", syminfo.ticker)) == \"EUR_USD\"",
                "last(request.security_lower_tf(syminfo.tickerid, \"60\", syminfo.ticker)) == \"BTCUSDT\"",
            ],
        ),
        Vec::<&str>::new()
    );
}

/// `ismarket` and `ispremarket` of the series asked for, on the last bar of `chart`.
fn market_flags(chart: SymbolInfo, symbol: &str, bars: &[Kline]) -> Vec<Option<f64>> {
    let body = format!(
        "plot(request.security(\"{symbol}\", \"60\", session.ismarket ? 1 : 0))\n\
         plot(request.security(\"{symbol}\", \"60\", session.ispremarket ? 1 : 0))"
    );
    last_plots(chart, bars, &body)
}

#[test]
fn session_flags_are_the_requested_markets() {
    // The stock chart's first bar, 14:30 UTC, reads the coin's 14:00 candle, before New York
    // opens: the coin trades round the clock, so it is in its market.
    let first_stock_bar = [candle(TUESDAY + 14 * HOUR + HOUR / 2, 200.5)];
    assert_eq!(
        market_flags(stock(), "binance:BTCUSDT", &first_stock_bar),
        [Some(1.0), Some(0.0)]
    );
    // The coin chart's 12:00 bar reads the stock's 12:00 candle, which is before its session.
    assert_eq!(
        market_flags(coin(), "alpaca:AAPL", &hours(TUESDAY, 13, 500.25)),
        [Some(0.0), Some(1.0)]
    );
}

/// 4 hour candles that rise by one each, closing at 1, 2, 3 and so on, of a market whose figures
/// are `published_later` than the times they describe or not.
struct Rising {
    published_later: bool,
}

impl SecurityDataProvider for Rising {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        let length = (key.interval * 1_000.0) as i64;
        Some(
            (0..6)
                .map(|index| {
                    let value = (index + 1) as f64;
                    Kline {
                        open_time: TUESDAY + index * length,
                        close_time: TUESDAY + (index + 1) * length - 1,
                        open: value,
                        high: value,
                        low: value,
                        close: value,
                        volume: 1.0,
                    }
                })
                .collect(),
        )
    }

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        SymbolInfo {
            point_in_time: self.published_later,
            ..SymbolInfo::of_ticker_id(symbol)
        }
    }
}

/// What a 4 hour request of `custom:CPI` reads on each of eight hourly bars of the coin, and the
/// Pine Logs it leaves.
fn asked_ahead(published_later: bool, lookahead: &str) -> (Vec<Option<f64>>, Vec<String>) {
    let source = format!(
        "//@version=6\nindicator(\"T\")\n\
         plot(request.security(\"custom:CPI\", \"240\", close, lookahead = barmerge.{lookahead}))"
    );
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        coin(),
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Rising { published_later })),
        None,
    )
    .expect("compiles")
    .with_bar_seconds(3_600.0)
    .with_logs();
    let bars = hours(TUESDAY, 8, 500.25);
    let update = chart.update(&bars, None, bars[7].close_time + 12 * HOUR);
    assert!(update.error.is_none(), "{:?}", update.error);
    let said = update
        .logs
        .events
        .iter()
        .map(|event| event.message.clone())
        .collect();
    (update.output.plots[0].values.clone(), said)
}

/// A figure of another symbol that is published after the time it describes is not looked ahead
/// at, and the script is told once which symbol that was.
#[test]
fn a_look_ahead_at_a_requested_market_published_later_is_ignored_and_said_once() {
    // A price series: the first hour already reads its 4 hour candle's close.
    let (prices, said) = asked_ahead(false, "lookahead_on");
    assert_eq!(prices[0], Some(1.0));
    assert!(said.is_empty(), "{said:?}");
    // Published later: as `lookahead_off`, which reads the candle before until its own is over.
    let (published, said) = asked_ahead(true, "lookahead_on");
    let (off, _) = asked_ahead(true, "lookahead_off");
    assert_eq!(published, off);
    assert_ne!(published[0], Some(1.0));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("custom:CPI"), "{said:?}");
}

/// A requested symbol that names its hours keeps them: `syminfo.session` and the ticker id inside
/// the request carry the extended session.
#[test]
fn a_request_for_an_extended_ticker_reads_its_extended_hours() {
    struct Extended;
    impl SecurityDataProvider for Extended {
        fn candles(&self, _: &SecurityKey) -> Option<Vec<Kline>> {
            Some(hours(TUESDAY, 48, 200.5))
        }

        fn symbol_info(&self, symbol: &str) -> SymbolInfo {
            SymbolInfo {
                kind: "stock".to_owned(),
                grid: if symbol.ends_with("@extended") {
                    Grid::UsExtended
                } else {
                    Grid::UsEquities
                },
                ..SymbolInfo::of_ticker_id(symbol)
            }
        }
    }
    let body = "plot(request.security(\"alpaca:AAPL@extended\", \"60\", syminfo.session == \"extended\" ? 1 : 0))\n\
        plot(request.security(\"alpaca:AAPL@extended\", \"60\", syminfo.tickerid == \"alpaca:AAPL@extended\" ? 1 : 0))\n\
        plot(request.security(\"alpaca:AAPL\", \"60\", syminfo.session == \"regular\" ? 1 : 0))\n\
        plot(syminfo.session == \"regular\" ? 1 : 0)";
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        coin(),
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Extended)),
        None,
    )
    .expect("compiles")
    .with_bar_seconds(3_600.0);
    let bars = hours(TUESDAY, 20, 500.25);
    let update = chart.update(&bars, None, bars[19].close_time + 1);
    assert!(update.error.is_none(), "{:?}", update.error);
    let last: Vec<_> = update
        .output
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect();
    assert_eq!(last, [Some(1.0); 4]);
}
