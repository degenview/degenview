//! The job's bar magnifier: the lower-timeframe candles of a market, fetched over the job's
//! period, so its rows fill orders inside each bar along the path those candles took.

use super::job::{JobSpec, RangeFetch};
use crate::clock::now_ms;
use crate::service::provider_message;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use degenview_pine::strategy::magnifier::Magnifier;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most lower-timeframe candles a job fetches over all its markets (each its share): they are
/// held in memory beside the bars for the whole job, 56 bytes each (about 170 MB in all).
pub const MAX_MAGNIFIER_BARS: usize = 3_000_000;

const DAY_MS: i64 = 86_400_000;

/// Why `magnifier` cannot refine bars of `timeframe`; `None` when it can: it must be shorter and
/// divide every bar (a day for months, whose length varies).
pub fn magnifier_problem(timeframe: Timeframe, magnifier: Timeframe) -> Option<String> {
    let (bar, lower) = (timeframe.nominal_ms(), magnifier.nominal_ms());
    let whole = if timeframe.unit() == TimeUnit::Month {
        DAY_MS
    } else {
        bar
    };
    if magnifier.unit() == TimeUnit::Month || lower >= bar || whole % lower != 0 {
        return Some(format!(
            "magnifier {} must be a timeframe shorter than {} that divides it evenly, like 1m for 15m",
            magnifier.label(),
            timeframe.label()
        ));
    }
    None
}

/// About how many `magnifier` candles the period from `from_ms` to `to_ms` holds.
pub fn magnifier_estimate(magnifier: Timeframe, from_ms: i64, to_ms: i64) -> usize {
    ((to_ms - from_ms).max(0) / magnifier.nominal_ms().max(1)) as usize
}

/// The spot market whose candles stand in for a Binance perpetual's (`.P`) at a magnifier in
/// seconds: Binance keeps no second history for its perpetuals, so their spot pair's seconds give
/// the path instead (the prices differ by the basis, which matters little to which level a bar
/// reached first). `None` for any other market or magnifier.
pub fn spot_proxy(source: DataSource, symbol: &str, magnifier: Timeframe) -> Option<String> {
    let base = symbol.len().checked_sub(2).map(|at| symbol.split_at(at))?;
    (source == DataSource::Binance
        && magnifier.unit() == TimeUnit::Second
        && base.1.eq_ignore_ascii_case(".P")
        && !base.0.is_empty())
    .then(|| base.0.to_owned())
}

/// How a row names the magnifier it used: its timeframe, and the spot market it came from when
/// [`spot_proxy`] stood in.
pub fn magnifier_label(source: DataSource, symbol: &str, magnifier: Timeframe) -> String {
    match spot_proxy(source, symbol, magnifier) {
        Some(spot) => format!("{} spot {spot}", magnifier.label()),
        None => magnifier.label(),
    }
}

/// Fetches the `magnifier` candles inside `bars` (the market's chart bars, in time order) and
/// sorts them into those bars. The error is the reason, for the job's warning.
#[allow(clippy::too_many_arguments)]
pub fn load_magnifier(
    fetch: &RangeFetch,
    limit: usize,
    source: DataSource,
    symbol: &str,
    timeframe: Timeframe,
    magnifier: Timeframe,
    bars: &[Kline],
) -> Result<Magnifier, String> {
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return Ok(Magnifier::default());
    };
    let end = last.open_time + timeframe.nominal_ms();
    let spot = spot_proxy(source, symbol, magnifier);
    let candles = fetch(
        source,
        spot.as_deref().unwrap_or(symbol),
        magnifier,
        first.open_time,
        end,
        limit,
    )
    .map_err(|error| {
        let message = provider_message::message(&error);
        match &spot {
            Some(spot) => format!("from spot {spot}: {message}"),
            None => message,
        }
    })?;
    // A candle that has not closed yet is still moving: it is no step of the path.
    let now = now_ms();
    let step = magnifier.nominal_ms();
    let closed = candles.partition_point(|candle| candle.open_time + step <= now);
    let found = Magnifier::new(bars, step, &candles[..closed], spot.is_some());
    if found.candles() == 0 {
        return Err(format!("no {} candles in the period", magnifier.label()));
    }
    Ok(found)
}

/// The magnifier of each market whose bars loaded, when the job has one; a market whose candles
/// did not load runs without it and the job says so through `warn`.
pub(super) fn magnify_markets(
    spec: &JobSpec,
    fetch: &RangeFetch,
    loaded: &[Option<Vec<Kline>>],
    cancel: &AtomicBool,
    mut warn: impl FnMut(String),
) -> Vec<Option<Arc<Magnifier>>> {
    let Some(magnifier) = spec.magnifier else {
        return Vec::new();
    };
    let mut found = Vec::with_capacity(loaded.len());
    for (market, bars) in loaded.iter().enumerate() {
        let Some(bars) = bars else {
            found.push(None);
            continue;
        };
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let (source, symbol) = &spec.markets[market];
        let limit = MAX_MAGNIFIER_BARS / spec.markets.len().max(1);
        match load_magnifier(
            fetch,
            limit,
            *source,
            symbol,
            spec.timeframe,
            magnifier,
            bars,
        ) {
            Ok(loaded) => found.push(Some(Arc::new(loaded))),
            Err(reason) => {
                warn(format!(
                    "{symbol}: magnifier {} candles not loaded ({reason}); its rows ran without \
                     the magnifier",
                    magnifier.label()
                ));
                found.push(None);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::job::{JobState, JobStatus, RowOutcome, run_job};
    use super::super::run::{SettingOverrides, compile_strategy};
    use super::*;
    use degenview_market::error::{ErrorKind, ProviderError};
    use std::collections::HashMap;
    use std::sync::Mutex;

    const DAY: i64 = 86_400_000;
    const MINUTE: i64 = 60_000;
    /// 2023-11-14T00:00:00Z.
    const START: i64 = 1_699_920_000_000;

    /// A long opened at the open of the second day, with a stop at 95 and a take-profit at 110.
    const BRACKET: &str = "//@version=6\n\
strategy(\"bracket\", overlay=true, initial_capital=1000, commission_value=0)\n\
if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n    strategy.exit(\"X\", \"L\", stop=95, limit=110)\n";

    fn candle(open_time: i64, step: i64, [open, high, low, close]: [f64; 4]) -> Kline {
        Kline {
            open_time,
            close_time: open_time + step,
            open,
            high,
            low,
            close,
            volume: 1.0,
        }
    }

    /// Three days: flat, then one that reaches 111 and 88 from an open of 100 (the high is nearer,
    /// so the assumed path takes the profit first), then flat.
    fn days() -> Vec<Kline> {
        [
            [100.0, 100.0, 100.0, 100.0],
            [100.0, 111.0, 88.0, 100.0],
            [100.0, 100.0, 100.0, 100.0],
        ]
        .into_iter()
        .enumerate()
        .map(|(day, prices)| candle(START + day as i64 * DAY, DAY, prices))
        .collect()
    }

    /// The minutes of those days: on the second, price falls to 88 in its first minute and rises
    /// to 111 in the next.
    fn minutes(start: i64, end: i64) -> Vec<Kline> {
        (0..3 * 1440)
            .map(|minute| {
                let time = START + minute * MINUTE;
                let prices = match minute - 1440 {
                    0 => [100.0, 100.2, 88.0, 90.0],
                    1 => [90.0, 111.0, 90.0, 100.0],
                    _ => [100.0, 100.0, 100.0, 100.0],
                };
                candle(time, MINUTE, prices)
            })
            .filter(|candle| candle.open_time >= start && candle.open_time < end)
            .collect()
    }

    fn fetch(minutes_load: bool) -> RangeFetch {
        Arc::new(move |_, _, timeframe, start, end, _| {
            if timeframe == Timeframe::DAY_1 {
                Ok(days())
            } else if minutes_load {
                Ok(minutes(start, end))
            } else {
                Err(ProviderError::new(
                    DataSource::Binance,
                    ErrorKind::RateLimited,
                ))
            }
        })
    }

    fn spec(magnifier: Option<Timeframe>) -> JobSpec {
        JobSpec {
            program: compile_strategy(BRACKET).expect("compiles"),
            script_id: None,
            script_name: "bracket".into(),
            source_hash: String::new(),
            markets: vec![(DataSource::Binance, "BTCUSDT".into())],
            timeframe: Timeframe::DAY_1,
            from_ms: START,
            to_ms: START + 3 * DAY,
            param_sets: vec![HashMap::new()],
            param_json: vec![Default::default()],
            overrides: SettingOverrides::default(),
            leverage: None,
            maintenance_margin_rate: 0.005,
            split_at: None,
            own_data_allowed: false,
            refresh_history: false,
            funding: false,
            keep_detail: true,
            stop_drawdown_fraction: None,
            robustness: Default::default(),
            magnifier,
        }
    }

    fn run(spec: JobSpec, fetch: RangeFetch) -> Arc<Mutex<JobState>> {
        let state = Arc::new(Mutex::new(JobState {
            status: JobStatus::Queued,
            done: 0,
            total: 0,
            rows: Vec::new(),
            warnings: Vec::new(),
            reads_own_data: false,
            funded_markets: Vec::new(),
            rerun: None,
        }));
        run_job(
            spec,
            fetch,
            Arc::new(|_, _, _, _| Ok(Vec::new())),
            Arc::new(|_| None),
            Arc::clone(&state),
            Arc::default(),
        );
        state
    }

    fn exit_price(outcome: &RowOutcome) -> f64 {
        let report = outcome.report.as_ref().expect("report kept");
        assert_eq!(report.trades.len(), 1, "{:?}", report.trades);
        report.trades[0].exit_price
    }

    #[test]
    fn the_minutes_fill_the_stop_the_day_reached_first() {
        let state = run(spec(Some(Timeframe::MINUTE_1)), fetch(true));
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert!(state.warnings.is_empty(), "{:?}", state.warnings);
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert_eq!(exit_price(outcome), 95.0);
        assert_eq!(outcome.magnifier.as_deref(), Some("1m"));
    }

    #[test]
    fn without_a_magnifier_the_assumed_path_takes_the_profit() {
        let state = run(spec(None), fetch(true));
        let state = state.lock().unwrap();
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert_eq!(exit_price(outcome), 110.0);
        assert_eq!(outcome.magnifier, None);
    }

    #[test]
    fn minutes_that_fail_to_load_leave_the_rows_unmagnified_with_a_warning() {
        let state = run(spec(Some(Timeframe::MINUTE_1)), fetch(false));
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert_eq!(exit_price(outcome), 110.0);
        assert_eq!(outcome.magnifier, None);
        assert_eq!(state.warnings.len(), 1, "{:?}", state.warnings);
        assert!(
            state.warnings[0].starts_with("BTCUSDT: magnifier 1m candles not loaded"),
            "{:?}",
            state.warnings
        );
    }

    /// The seconds of those days, as spot serves them: on the second day price falls to 88 in its
    /// first second and rises to 111 in the next. `asked` records the symbols fetched at seconds.
    fn spot_seconds(asked: Arc<Mutex<Vec<String>>>) -> RangeFetch {
        const SECOND: i64 = 1_000;
        Arc::new(move |_, symbol, timeframe, start, end, _| {
            if timeframe == Timeframe::DAY_1 {
                return Ok(days());
            }
            asked.lock().unwrap().push(symbol.to_owned());
            if symbol.ends_with(".P") {
                // Binance has no second history for its perpetuals.
                return Err(ProviderError::new(
                    DataSource::Binance,
                    ErrorKind::RateLimited,
                ));
            }
            Ok((0..3 * 86_400)
                .map(|second| {
                    let prices = match second - 86_400 {
                        0 => [100.0, 100.2, 88.0, 90.0],
                        1 => [90.0, 111.0, 90.0, 100.0],
                        _ => [100.0, 100.0, 100.0, 100.0],
                    };
                    candle(START + second * SECOND, SECOND, prices)
                })
                .filter(|candle| candle.open_time >= start && candle.open_time < end)
                .collect())
        })
    }

    #[test]
    fn a_perpetual_magnifies_seconds_with_its_spot_market() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut perpetual = spec(Some(Timeframe::parse("1s").unwrap()));
        perpetual.markets = vec![(DataSource::Binance, "BTCUSDT.P".into())];
        let state = run(perpetual, spot_seconds(Arc::clone(&asked)));
        let state = state.lock().unwrap();
        assert!(state.warnings.is_empty(), "{:?}", state.warnings);
        assert_eq!(*asked.lock().unwrap(), vec!["BTCUSDT".to_string()]);
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert_eq!(exit_price(outcome), 95.0);
        assert_eq!(outcome.magnifier.as_deref(), Some("1s spot BTCUSDT"));
    }

    #[test]
    fn a_perpetual_keeps_its_own_minutes() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&asked);
        let fetch: RangeFetch = Arc::new(move |_, symbol, timeframe, start, end, _| {
            if timeframe == Timeframe::DAY_1 {
                return Ok(days());
            }
            recorded.lock().unwrap().push(symbol.to_owned());
            Ok(minutes(start, end))
        });
        let mut perpetual = spec(Some(Timeframe::MINUTE_1));
        perpetual.markets = vec![(DataSource::Binance, "BTCUSDT.P".into())];
        let state = run(perpetual, fetch);
        let state = state.lock().unwrap();
        assert_eq!(*asked.lock().unwrap(), vec!["BTCUSDT.P".to_string()]);
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert_eq!(outcome.magnifier.as_deref(), Some("1m"));
    }

    #[test]
    fn only_binance_perpetuals_at_seconds_take_spot() {
        let tf = |text| Timeframe::parse(text).unwrap();
        assert_eq!(
            spot_proxy(DataSource::Binance, "BTCUSDT.P", tf("5s")).as_deref(),
            Some("BTCUSDT")
        );
        assert_eq!(
            spot_proxy(DataSource::Binance, "ethusdt.p", tf("1s")).as_deref(),
            Some("ethusdt")
        );
        assert_eq!(spot_proxy(DataSource::Binance, "BTCUSDT.P", tf("1m")), None);
        assert_eq!(spot_proxy(DataSource::Binance, "BTCUSDT", tf("1s")), None);
        assert_eq!(spot_proxy(DataSource::Bybit, "BTCUSDT.P", tf("1s")), None);
    }

    #[test]
    fn a_magnifier_must_be_shorter_and_divide_the_bar() {
        let tf = |text| Timeframe::parse(text).unwrap();
        assert_eq!(magnifier_problem(tf("15m"), tf("1m")), None);
        assert_eq!(magnifier_problem(tf("15m"), tf("5m")), None);
        assert_eq!(magnifier_problem(tf("1D"), tf("1h")), None);
        assert_eq!(magnifier_problem(tf("1M"), tf("1D")), None);
        for (bar, lower) in [
            ("15m", "15m"),
            ("15m", "1h"),
            ("15m", "7m"),
            ("1M", "2D"),
            ("3M", "1M"),
        ] {
            assert!(
                magnifier_problem(tf(bar), tf(lower)).is_some(),
                "{lower} for {bar}"
            );
        }
        assert_eq!(magnifier_estimate(tf("1m"), 0, DAY), 1440);
    }
}
