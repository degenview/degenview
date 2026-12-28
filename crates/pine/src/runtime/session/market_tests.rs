//! What a script is told of the market it runs on, and what that changes: the smallest price step,
//! whether orders may be simulated, and values published after the times they describe.

use super::*;
use crate::Limits;
use crate::compiler::{NoLibraries, compile};

const HOUR: i64 = 3_600_000;

/// Hourly bars of one UTC day and the next, closing at 1, 2, 3 and so on.
fn hours() -> Vec<Kline> {
    (0..30)
        .map(|i| {
            let value = (i + 1) as f64;
            Kline {
                open_time: i * HOUR,
                close_time: (i + 1) * HOUR,
                open: value,
                high: value,
                low: value,
                close: value,
                volume: 0.0,
            }
        })
        .collect()
}

fn session(script: &str, symbol: SymbolInfo) -> Session {
    let program = compile(script, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    )
}

fn plotted(script: &str, symbol: SymbolInfo) -> Vec<Option<f64>> {
    let mut session = session(script, symbol);
    let result = session.evaluate(&hours()).unwrap();
    result.output.plots[0].values.clone()
}

fn figures() -> SymbolInfo {
    SymbolInfo {
        ticker_id: "CUSTOM:SENTIMENT".to_owned(),
        simulates_orders: false,
        ..SymbolInfo::default()
    }
}

#[test]
fn a_strategy_does_not_run_on_a_series_that_is_no_price() {
    let strategy = "//@version=6\nstrategy(\"S\")\nstrategy.entry(\"L\", strategy.long)\n";
    let mut refused = session(strategy, figures());
    let Err(RunError::Script(why)) = refused.load_history(&hours(), None, None) else {
        panic!("the strategy ran");
    };
    assert_eq!(why.code, "PINE4045");
    assert!(why.message.contains("CUSTOM:SENTIMENT"), "{}", why.message);

    assert!(
        session(strategy, SymbolInfo::default())
            .load_history(&hours(), None, None)
            .is_ok()
    );
    let indicator = "//@version=6\nindicator(\"I\")\nplot(close)\n";
    assert!(
        session(indicator, figures())
            .load_history(&hours(), None, None)
            .is_ok()
    );
}

#[test]
fn the_smallest_step_a_series_declares_is_the_one_scripts_read() {
    let script = "//@version=6\nindicator(\"I\")\nplot(syminfo.mintick)\n";
    let symbol = SymbolInfo {
        min_tick: Some(0.5),
        ..SymbolInfo::default()
    };
    assert_eq!(plotted(script, symbol)[0], Some(0.5));
}

/// The bars of these tests are written in whole numbers, which say nothing of the exchange's step.
#[test]
fn a_futures_smallest_step_is_the_exchanges() {
    use degenview_market_core::{DataSource, market::session::SessionMode};
    let script = "//@version=6\nindicator(\"I\")\nplot(syminfo.mintick)\n";
    for (market, tick) in [("ES=F", 0.25), ("GC=F", 0.1), ("EURUSD=X", 0.000_01)] {
        let symbol = SymbolInfo::of_market(DataSource::Yahoo, market, SessionMode::Regular);
        assert_eq!(plotted(script, symbol)[0], Some(tick), "{market}");
    }
}

/// MetaTrader's bars are cut on the broker's server clock, which no zone database names.
#[test]
fn a_brokers_clock_is_a_zone_scripts_can_hand_back() {
    use degenview_market_core::market::bucket::{Grid, ZoneRules};
    use degenview_market_core::market::metatrader;

    // Two hours ahead of UTC, three from the tenth hour of the bars on.
    static CLOCK: ZoneRules = ZoneRules {
        name: "MetaTrader/test",
        first_offset_ms: 2 * HOUR,
        changes: &[(10 * HOUR, 3 * HOUR)],
        week_starts_sunday: true,
        intraday_from_ms: 0,
    };
    metatrader::publish_clock(&CLOCK);
    let symbol = SymbolInfo {
        grid: Grid::Zoned(&CLOCK),
        kind: "forex".to_owned(),
        ..SymbolInfo::default()
    };
    for call in [
        "str.tonumber(str.format_time(time, \"HH\", syminfo.timezone))",
        "hour(time, syminfo.timezone)",
    ] {
        let script = format!("//@version=6\nindicator(\"I\")\nplot({call})\n");
        let values = plotted(&script, symbol.clone());
        assert_eq!(values[0], Some(2.0), "{call}");
        assert_eq!(values[10], Some(13.0), "{call}");
    }
    // A session in that zone: its 13:00 is the bar of 10:00 UTC.
    let script = "//@version=6\nindicator(\"I\")\n\
                  plot(na(time(\"60\", \"1300-1400\", syminfo.timezone)) ? 0 : 1)\n";
    let values = plotted(script, symbol.clone());
    assert_eq!((values[10], values[11]), (Some(1.0), Some(0.0)));
    // Read the other way: 14:00 on the broker's clock is 11:00 UTC.
    let script = "//@version=6\nindicator(\"I\")\n\
                  plot(timestamp(syminfo.timezone, 1970, 1, 1, 14, 0))\n";
    assert_eq!(plotted(script, symbol)[0], Some((11 * HOUR) as f64));
}

#[test]
fn a_look_ahead_at_figures_published_later_is_ignored_and_said_once() {
    let day = |lookahead: &str| {
        format!(
            "//@version=6\nindicator(\"I\")\n\
             plot(request.security(syminfo.tickerid, \"D\", close, lookahead = barmerge.{lookahead}))\n"
        )
    };
    let prices = SymbolInfo {
        ticker_id: "CUSTOM:CPI".to_owned(),
        ..SymbolInfo::default()
    };
    let published = SymbolInfo {
        point_in_time: true,
        ..prices.clone()
    };

    // A price series looks ahead as TradingView's does: the first hour reads the day's close.
    assert_eq!(plotted(&day("lookahead_on"), prices.clone())[0], Some(24.0));
    assert_eq!(
        plotted(&day("lookahead_on"), published.clone()),
        plotted(&day("lookahead_off"), published.clone())
    );
    assert_ne!(
        plotted(&day("lookahead_on"), published.clone())[0],
        Some(24.0)
    );

    let mut watched = session(&day("lookahead_on"), published);
    watched.logs.enable();
    watched.load_history(&hours(), None, None).unwrap();
    let batch = watched.logs.take();
    assert_eq!(batch.events.len(), 1, "{:?}", batch.events);
    assert!(batch.events[0].message.contains("CUSTOM:CPI"));
}
