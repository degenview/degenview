//! Tests of `request.security` and `request.security_lower_tf` through whole runs: what several topics
//! share is here.

use std::collections::HashMap;

use crate::compiler::program::{BarEvent, BarPhase, SymbolInfo};
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use crate::runtime::support::{ChartSpan, SecurityDataProvider, SecurityKey, SeriesDepth};
use crate::syntax::token::Limits;
use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

mod asks;
mod bar_states;
mod fold;
mod intrabars;
mod months;
mod served;
mod sessions;
mod sites;
mod slices;
mod ticks;

fn bar(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 3_600_000,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

#[derive(Default)]
struct TestProvider {
    candles: HashMap<SecurityKey, Vec<Kline>>,
    /// Why every symbol it has nothing for got nothing.
    refused: Option<String>,
}

impl SecurityDataProvider for TestProvider {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        self.candles.get(key).cloned()
    }

    fn unserved_reason(&self, _key: &SecurityKey) -> Option<String> {
        self.refused.clone()
    }
}

fn run(
    source: &str,
    provider: TestProvider,
    bars: &[Kline],
) -> crate::compiler::program::VisualOutput {
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(provider)),
        None,
    );
    for (index, bar) in bars.iter().enumerate() {
        let is_last = index + 1 == bars.len();
        let _ = session.execute(
            BarEvent {
                candle: bar.clone(),
                phase: BarPhase::Historical,
            },
            is_last,
            None,
        );
    }
    session.output()
}

/// `count` hourly chart bars from `first_hour` (hours since the epoch, so hour 12 opens a 4h
/// candle and hour 24 a day).
fn hourly_chart(first_hour: i64, count: i64) -> Vec<Kline> {
    (first_hour..first_hour + count)
        .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
        .collect()
}

/// The first plot of `source` over `chart`, bar by bar, with no provider candles.
fn plotted(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    run(&body, TestProvider::default(), chart).plots[0]
        .values
        .clone()
}

/// The first plot of `source` over `chart` run as one history (`Session::evaluate`), which
/// tells the session where the history ends.
fn plotted_as_history(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    let program = compiler::compile(&body, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(chart).expect("runs");
    session.output().plots[0].values.clone()
}

/// `count` monthly chart bars from `first_year`-`first_month`, each opening on the 1st and closing on
/// the next 1st (so 28 to 31 days long, where the chart's length is the nominal 30 days).
fn monthly_chart(first_year: i64, first_month: i64, count: i64) -> Vec<Kline> {
    let start = |index: i64| {
        let month = first_month - 1 + index;
        crate::time::calendar::make(
            first_year + month.div_euclid(12),
            month.rem_euclid(12) + 1,
            1,
            0,
            0,
            0,
            0,
        )
        .unwrap()
    };
    (0..count)
        .map(|index| Kline {
            open_time: start(index),
            close_time: start(index + 1),
            ..bar(0, 1.0 + index as f64)
        })
        .collect()
}

/// The open of the month `year`-`month`.
fn month_start(year: i64, month: i64) -> i64 {
    crate::time::calendar::make(year, month, 1, 0, 0, 0, 0).unwrap()
}

/// ETHUSDT closes 100, 110, 120 on the same bars as a chart that closes 1, 2, 3.
fn eth_provider() -> TestProvider {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: "ETHUSDT".to_owned(),
            interval: 60.0,
            depth: SeriesDepth::Chart,
        },
        vec![bar(0, 100.0), bar(60_000, 110.0), bar(120_000, 120.0)],
    );
    provider
}

/// Runs `source` on one chart bar that gets two live ticks, as the session does for a bar that
/// has not closed, and returns what `read` makes of the session after each tick.
fn after_each_tick<T>(source: &str, read: impl Fn(&Session) -> T) -> Vec<T> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    let program = compiler::compile(&body, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(eth_provider())),
        None,
    );
    [true, false]
        .into_iter()
        .map(|is_new| {
            let _ = session.execute(
                BarEvent {
                    candle: bar(0, 1.0),
                    phase: BarPhase::RealtimeTick { is_new },
                },
                true,
                None,
            );
            read(&session)
        })
        .collect()
}

/// The last value of the first plot after each tick.
fn plotted_after_each_tick(source: &str) -> Vec<Option<f64>> {
    after_each_tick(source, |session| {
        session.output().plots[0].values.last().copied().flatten()
    })
}

/// Every plot of `source` over `chart` loaded as the app loads a history: with the chart's bar
/// length fixed at `seconds`, and when `live` is given (a bar and the wall-clock time) with that
/// bar ticking after it.
fn loaded(
    source: &str,
    provider: impl SecurityDataProvider + 'static,
    chart: &[Kline],
    seconds: f64,
    live: Option<(Kline, i64)>,
) -> Vec<Vec<Option<f64>>> {
    loaded_as(
        SymbolInfo::default(),
        source,
        provider,
        chart,
        seconds,
        live,
    )
}

/// [`loaded`] for a chart of `symbol`.
fn loaded_as(
    symbol: SymbolInfo,
    source: &str,
    provider: impl SecurityDataProvider + 'static,
    chart: &[Kline],
    seconds: f64,
    live: Option<(Kline, i64)>,
) -> Vec<Vec<Option<f64>>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    loaded_script(symbol, &body, provider, chart, seconds, live)
}

fn loaded_script(
    symbol: SymbolInfo,
    body: &str,
    provider: impl SecurityDataProvider + 'static,
    chart: &[Kline],
    seconds: f64,
    live: Option<(Kline, i64)>,
) -> Vec<Vec<Option<f64>>> {
    let program = compiler::compile(body, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        Some(Box::new(provider)),
        None,
    );
    session.fixed_bar_seconds = Some(seconds);
    session.now_ms = live.as_ref().map(|(_, now)| *now);
    session
        .load_history(
            chart,
            live.as_ref().map(|(candle, _)| candle),
            Some(seconds),
        )
        .expect("runs");
    if let Some((candle, _)) = live {
        let _ = session.execute(
            BarEvent {
                candle,
                phase: BarPhase::RealtimeTick { is_new: true },
            },
            true,
            None,
        );
    }
    session
        .output()
        .plots
        .iter()
        .map(|plot| plot.values.clone())
        .collect()
}

fn finer_candles(interval: f64, from: i64, until: i64) -> TestProvider {
    let step = (interval * 1000.0) as i64;
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: String::new(),
            interval,
            depth: SeriesDepth::Chart,
        },
        (0..)
            .map(|index| from + index * step)
            .take_while(|open| *open <= until)
            .map(|open| Kline {
                close_time: open + step - 1,
                ..bar(open, open as f64)
            })
            .collect(),
    );
    provider
}
