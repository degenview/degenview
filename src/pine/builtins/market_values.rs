//! The market/symbol/timeframe identifiers the session's `market()` does not already handle,
//! ported from the tail of `PineRuntimeSession+Market.swift`. Pure: everything it needs to resolve
//! a name arrives in the [`MarketContext`], so the session folds [`read`] into its identifier
//! resolver. The `strategy.*` reads live in `strategy::builtins::strategy_value`.

use super::ta;
use crate::clock::now_ms;
use crate::model::ChartKind;
use crate::pine::compiler::program::SymbolInfo;
use crate::pine::runtime::state::RuntimeState;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::time;
use crate::pine::time::bucket;
use crate::pine::time::trading_session::MarketSessions;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::{Grid, Sessions};

const MILLIS_PER_DAY: i64 = 86_400_000;

/// What [`read`] needs from the session to resolve a market identifier.
pub struct MarketContext<'a> {
    pub state: &'a RuntimeState,
    pub bar: &'a Kline,
    /// The symbol of the series now running, which inside a request is not the chart's.
    pub symbol: &'a SymbolInfo,
    pub chart_symbol: &'a SymbolInfo,
    pub bar_seconds: f64,
    pub visible_range: Option<(i64, i64)>,
    pub first_bar_time: Option<i64>,
    pub last_bar_time: Option<i64>,
    /// The chart's foreground and background, read as `chart.fg_color` / `chart.bg_color`.
    pub theme: crate::pine::compiler::program::ChartTheme,
    /// The length of the chart's own bars, which `timeframe.main_period` keeps inside a
    /// `request.*()` call that reads another timeframe.
    pub chart_bar_seconds: f64,
    /// Whether the script runs for an alert, not on a chart.
    pub alert_mode: bool,
    /// The sessions the running bar is read by, if it is a stock's day, week or month.
    pub sessions: Option<Sessions>,
}

/// The value of a market/symbol/timeframe identifier, or None when `name` is not one of them.
pub fn read(name: &str, context: &MarketContext) -> Option<RuntimeValue> {
    match name {
        // A stock's week or month trades on its last day; a pair's bar on the date it is written as.
        "time_tradingday" => {
            let open = context.bar.open_time;
            let day = context.sessions.map_or_else(
                || {
                    context
                        .symbol
                        .grid
                        .dated_ms(open)
                        .div_euclid(MILLIS_PER_DAY)
                },
                |sessions| sessions.last_day,
            );
            Some(RuntimeValue::Int(day * MILLIS_PER_DAY))
        }
        "timenow" => Some(RuntimeValue::Int(now_ms())),
        "ta.tr" => Some(
            ta::true_range_checked(context.bar, previous_close(context.state), false)
                .map_or(RuntimeValue::Na, RuntimeValue::Float),
        ),
        "syminfo.prefix" => Some(
            exchange_prefix(context.symbol)
                .map(RuntimeValue::String)
                .unwrap_or(RuntimeValue::Na),
        ),
        "syminfo.timezone" => Some(RuntimeValue::String(
            MarketSessions::of(context.symbol).zone().to_owned(),
        )),
        // TradingView's own words (probed 2026-12-08): a 24 hour chart is neither of the two
        // `session.*` constants. Its 23 hour chart ran no script then; named by analogy.
        "syminfo.session" => match context.symbol.grid {
            Grid::Us24h => Some(RuntimeValue::String("24h".to_owned())),
            Grid::Us23h => Some(RuntimeValue::String("23h".to_owned())),
            Grid::UsExtended => crate::pine::builtins::constant("session.extended"),
            _ => crate::pine::builtins::constant("session.regular"),
        },
        "syminfo.main_tickerid" => {
            Some(RuntimeValue::String(context.chart_symbol.ticker_id.clone()))
        }
        // Neither crypto pairs nor stocks are futures contracts.
        "syminfo.current_contract" | "syminfo.expiration_date" => Some(RuntimeValue::Na),
        "runtime.calculation.mode" => Some(RuntimeValue::String(
            if context.alert_mode {
                "runtime.calculation.mode.alert"
            } else {
                "runtime.calculation.mode.chart"
            }
            .to_owned(),
        )),
        "timeframe.main_period" => time::timeframe(name, context.chart_bar_seconds),
        "session.isfirstbar"
        | "session.isfirstbar_regular"
        | "session.islastbar"
        | "session.islastbar_regular"
        | "session.ismarket"
        | "session.ispremarket"
        | "session.ispostmarket" => Some(RuntimeValue::Bool(session_flag(name, context))),
        // Every standard chart type reports as standard: the script sees the real OHLC however
        // the chart draws it. The price-based types are their own kinds.
        "chart.is_standard" => Some(RuntimeValue::Bool(context.chart_symbol.chart.is_standard())),
        "chart.is_heikinashi" => Some(chart_is(context, ChartKind::HeikinAshi)),
        "chart.is_renko" => Some(chart_is(context, ChartKind::Renko)),
        "chart.is_kagi" => Some(chart_is(context, ChartKind::Kagi)),
        "chart.is_linebreak" => Some(chart_is(context, ChartKind::LineBreak)),
        "chart.is_pnf" => Some(chart_is(context, ChartKind::PointAndFigure)),
        "chart.is_range" => Some(chart_is(context, ChartKind::Range)),
        "chart.left_visible_bar_time" => Some(chart_time(
            context,
            context
                .visible_range
                .map(|range| range.0)
                .or(context.first_bar_time),
        )),
        "chart.right_visible_bar_time" => Some(chart_time(
            context,
            context
                .visible_range
                .map(|range| range.1)
                .or(context.last_bar_time),
        )),
        "chart.fg_color" => Some(RuntimeValue::Color(context.theme.foreground)),
        "chart.bg_color" => Some(RuntimeValue::Color(context.theme.background)),
        _ if name.starts_with("timeframe.") => time::timeframe(name, context.bar_seconds),
        // Declared-but-unimplemented variables (`syminfo.description`, `syminfo.sector`, …) read as `na`.
        _ if crate::pine::compiler::symbol_catalog::is_unimplemented_variable(name) => {
            Some(RuntimeValue::Na)
        }
        _ => None,
    }
}

/// Whether the bars run over show hours outside the regular session.
fn is_extended(symbol: &SymbolInfo) -> bool {
    matches!(symbol.grid, Grid::UsExtended | Grid::Us24h | Grid::Us23h)
}

/// The `session.*` flags of the bar being run. On a chart of the regular session
/// `session.isfirstbar` and `islastbar` mean the same as their `_regular` forms; on one of extended
/// hours they mark the ends of the whole day shown. A bar of a day or more is a whole session of
/// its own.
fn session_flag(name: &str, context: &MarketContext) -> bool {
    let sessions = MarketSessions::of(context.symbol);
    let open = context.bar.open_time;
    let length = (context.bar_seconds * 1_000.0).round() as i64;
    let intraday = context.bar_seconds > 0.0 && context.bar_seconds < 86_400.0;
    let previous = || {
        context
            .state
            .histories
            .get("time")
            .and_then(|times| times.last())
            .and_then(RuntimeValue::int_value)
    };
    let grid = context.symbol.grid;
    let extended = intraday && is_extended(context.symbol);
    match name {
        "session.ismarket" => !intraday || sessions.is_regular(open),
        "session.ispremarket" => intraday && sessions.is_premarket(open),
        "session.ispostmarket" => intraday && sessions.is_postmarket(open),
        "session.isfirstbar" if extended => {
            previous().is_none_or(|before| grid.session_day(before) != grid.session_day(open))
        }
        "session.islastbar" if extended => {
            open + length >= grid.day_close_ms(grid.session_day(open))
        }
        "session.isfirstbar" | "session.isfirstbar_regular" => {
            !intraday || sessions.starts_regular_session(open, previous())
        }
        _ => !intraday || sessions.ends_regular_session(open, length),
    }
}

/// The `time` of the chart bar stamped `open`.
fn chart_time(context: &MarketContext, open: Option<i64>) -> RuntimeValue {
    open.map_or(RuntimeValue::Na, |open| {
        let seconds = context.chart_bar_seconds;
        RuntimeValue::Int(bucket::script_time(
            context.chart_symbol.grid,
            open,
            seconds,
        ))
    })
}

fn chart_is(context: &MarketContext, kind: ChartKind) -> RuntimeValue {
    RuntimeValue::Bool(context.chart_symbol.chart == kind)
}

/// The chart's `close[1]`: the close of the bar before the one running, whichever calls ran on it.
pub(crate) fn previous_close(state: &RuntimeState) -> Option<f64> {
    state
        .histories
        .get("close")?
        .last()
        .and_then(RuntimeValue::number)
}

/// The exchange part of `<exchange>:<ticker>`, upper-cased as TradingView shows it.
fn exchange_prefix(symbol: &SymbolInfo) -> Option<String> {
    let (prefix, _) = symbol.ticker_id.split_once(':')?;
    if prefix.is_empty() {
        None
    } else {
        Some(prefix.to_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        state: RuntimeState,
        bar: Kline,
        symbol: SymbolInfo,
        bar_seconds: f64,
        visible_range: Option<(i64, i64)>,
        first_bar_time: Option<i64>,
        last_bar_time: Option<i64>,
        chart_bar_seconds: Option<f64>,
    }

    impl Fixture {
        fn new(open_time: i64, bar_seconds: f64) -> Self {
            Self {
                state: RuntimeState::default(),
                bar: Kline {
                    open_time,
                    close_time: open_time + 60_000,
                    open: 10.0,
                    high: 15.0,
                    low: 8.0,
                    close: 12.0,
                    volume: 100.0,
                },
                symbol: SymbolInfo {
                    ticker: "BTCUSDT".to_owned(),
                    ticker_id: "BINANCE:BTCUSDT".to_owned(),
                    ..SymbolInfo::default()
                },
                bar_seconds,
                visible_range: None,
                first_bar_time: Some(1_000),
                last_bar_time: Some(2_000),
                chart_bar_seconds: None,
            }
        }

        fn read(&self, name: &str) -> Option<RuntimeValue> {
            read(
                name,
                &MarketContext {
                    sessions: bucket::sessions(
                        self.symbol.grid,
                        self.bar.open_time,
                        self.bar_seconds,
                    ),
                    state: &self.state,
                    bar: &self.bar,
                    symbol: &self.symbol,
                    chart_symbol: &self.symbol,
                    bar_seconds: self.bar_seconds,
                    visible_range: self.visible_range,
                    first_bar_time: self.first_bar_time,
                    last_bar_time: self.last_bar_time,
                    theme: crate::pine::compiler::program::ChartTheme::DARK,
                    chart_bar_seconds: self.chart_bar_seconds.unwrap_or(self.bar_seconds),
                    alert_mode: false,
                },
            )
        }
    }

    #[test]
    fn trading_day_floors_to_utc_midnight() {
        // 2024-05-01 13:45:00 UTC = 1714567500000 ms; the day starts 1714521600000.
        let fixture = Fixture::new(1_714_567_500_000, 60.0);
        assert_eq!(
            fixture.read("time_tradingday"),
            Some(RuntimeValue::Int(1_714_521_600_000))
        );
    }

    #[test]
    fn a_currency_pairs_trading_day_is_the_date_its_sunday_evening_bars_trade_on() {
        // Sunday 29 Nov 2026, 22:30 UTC is 17:30 in New York: Monday 30 Nov's trading day, as
        // TradingView documents `time_tradingday` for EURUSD.
        let mut fixture = Fixture::new(1_795_991_400_000, 1_800.0);
        fixture.symbol.grid = degenview_market_core::market::bucket::Grid::Forex;
        assert_eq!(
            fixture.read("time_tradingday"),
            Some(RuntimeValue::Int(1_795_996_800_000))
        );
    }

    #[test]
    fn true_range_uses_the_previous_close() {
        let mut fixture = Fixture::new(1_000, 60.0);
        fixture
            .state
            .histories
            .insert("close".to_owned(), vec![RuntimeValue::Float(9.0)].into());
        // max(high, prev_close) - min(low, prev_close) = 15 - 8 = 7.
        assert_eq!(fixture.read("ta.tr"), Some(RuntimeValue::Float(7.0)));
    }

    #[test]
    fn true_range_is_na_without_a_previous_close() {
        let fixture = Fixture::new(1_000, 60.0);
        assert_eq!(fixture.read("ta.tr"), Some(RuntimeValue::Na));
    }

    #[test]
    fn symbol_and_chart_facts() {
        let fixture = Fixture::new(1_000, 60.0);
        assert_eq!(
            fixture.read("syminfo.prefix"),
            Some(RuntimeValue::String("BINANCE".to_owned()))
        );
        assert_eq!(
            fixture.read("syminfo.timezone"),
            Some(RuntimeValue::String("Etc/UTC".to_owned()))
        );
        assert_eq!(
            fixture.read("chart.is_standard"),
            Some(RuntimeValue::Bool(true))
        );
        assert_eq!(
            fixture.read("chart.is_renko"),
            Some(RuntimeValue::Bool(false))
        );
        assert_eq!(fixture.read("syminfo.nope"), None);
    }

    #[test]
    fn visible_bar_times_fall_back_to_the_run_bounds() {
        let mut fixture = Fixture::new(1_000, 60.0);
        assert_eq!(
            fixture.read("chart.left_visible_bar_time"),
            Some(RuntimeValue::Int(1_000))
        );
        assert_eq!(
            fixture.read("chart.right_visible_bar_time"),
            Some(RuntimeValue::Int(2_000))
        );
        fixture.visible_range = Some((500, 5_000));
        assert_eq!(
            fixture.read("chart.left_visible_bar_time"),
            Some(RuntimeValue::Int(500))
        );
        assert_eq!(
            fixture.read("chart.right_visible_bar_time"),
            Some(RuntimeValue::Int(5_000))
        );
    }

    #[test]
    fn main_period_stays_the_charts_while_the_period_follows_a_request() {
        let mut fixture = Fixture::new(1_000, 300.0);
        fixture.chart_bar_seconds = Some(60.0);
        assert_eq!(
            fixture.read("timeframe.period"),
            Some(RuntimeValue::String("5".to_owned()))
        );
        assert_eq!(
            fixture.read("timeframe.main_period"),
            Some(RuntimeValue::String("1".to_owned()))
        );
        assert_eq!(Fixture::new(1_000, 0.0).read("timeframe.main_period"), None);
    }

    #[test]
    fn the_chart_theme_and_unimplemented_names_read() {
        let fixture = Fixture::new(1_000, 60.0);
        assert_eq!(
            fixture.read("chart.fg_color"),
            Some(RuntimeValue::Color(0xd1d4_dcff)),
            "the chart's colours are the theme's"
        );
        assert_eq!(
            fixture.read("chart.bg_color"),
            Some(RuntimeValue::Color(0x1317_22ff))
        );
        assert_eq!(fixture.read("syminfo.description"), Some(RuntimeValue::Na));
        assert_eq!(fixture.read("syminfo.isin"), Some(RuntimeValue::Na));
    }
}
