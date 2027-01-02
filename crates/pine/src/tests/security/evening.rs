//! `request.security` of a market whose day opens the evening before its date (a future at 18:00 New
//! York, a currency pair at 17:00) and is stamped at the UTC midnight of that date, as Yahoo's are.

use super::lookahead::{HOUR, plot_values, session_with};
use crate::compiler::program::{BarEvent, BarPhase};
use crate::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::time::calendar;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

const DAY: i64 = 24 * HOUR;
const AHEAD: &str = ", lookahead = barmerge.lookahead_on";

/// A moment of December 2026, whose 14th is a Monday. New York is five hours behind UTC.
fn at(day: i64, hour: i64, minute: i64) -> i64 {
    calendar::make(2026, 12, day, hour, minute, 0, 0).expect("a time")
}

/// Friday the 11th, Monday the 14th and Tuesday the 15th, each closing at its date, and the weeks
/// of the 7th and the 14th, which are folded from days and stamped at the rollover on Sunday.
struct Days(Grid);

impl SecurityDataProvider for Days {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        if key.interval > 86_400.0 {
            return Some(
                [7, 14]
                    .map(|monday| bar(at(monday - 1, 22, 0), 7 * DAY, monday as f64))
                    .to_vec(),
            );
        }
        let days = [11, 14, 15].map(|day| bar(at(day, 0, 0), DAY, day as f64));
        Some(days.to_vec())
    }

    fn grid(&self, _symbol: &str) -> Grid {
        self.0
    }
}

fn bar(open_time: i64, length: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + length - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

/// A request of a day of the other market, plotted.
fn script(expression: &str, options: &str) -> String {
    request("1D", expression, options)
}

fn request(timeframe: &str, expression: &str, options: &str) -> String {
    format!(
        "//@version=6\nindicator(\"T\")\n\
         plot(request.security(\"OTHER\", \"{timeframe}\", {expression}{options}), \"x\")"
    )
}

/// What the finished bars of a chart opening at `opens` read.
fn history(grid: Grid, options: &str, opens: &[i64], length: i64) -> Vec<Option<f64>> {
    history_of(&script("close", options), grid, opens, length)
}

fn history_of(source: &str, grid: Grid, opens: &[i64], length: i64) -> Vec<Option<f64>> {
    let chart: Vec<Kline> = opens.iter().map(|&open| bar(open, length, 1.0)).collect();
    let mut session = session_with(source, Some(Box::new(Days(grid))));
    session.evaluate(&chart).expect("script runs");
    plot_values(&session, "x")
}

/// What the live bar opening at `open` reads at `now`, after two finished ones.
fn live(grid: Grid, expression: &str, open: i64, length: i64, now: i64) -> Option<f64> {
    live_on(Grid::Utc, &script(expression, ""), grid, open, length, now)
}

/// [`live`] for a `source` on a chart whose own market is cut on `chart_grid`.
fn live_on(
    chart_grid: Grid,
    source: &str,
    grid: Grid,
    open: i64,
    length: i64,
    now: i64,
) -> Option<f64> {
    let chart = [2, 1].map(|back| bar(open - back * length, length, 1.0));
    let candle = bar(open, length, 1.0);
    let mut session = session_with(source, Some(Box::new(Days(grid))));
    session.symbol.grid = chart_grid;
    session.now_ms = Some(now);
    session
        .load_history(&chart, Some(&candle), None)
        .expect("history runs");
    session
        .execute(
            BarEvent {
                candle,
                phase: BarPhase::RealtimeTick { is_new: true },
            },
            true,
            None,
        )
        .expect("the live bar runs");
    plot_values(&session, "x").last().copied().flatten()
}

#[test]
fn a_live_bar_of_the_evening_reads_the_day_that_has_opened() {
    let hour = |grid, hour| live(grid, "close", at(14, hour, 0), HOUR, at(14, hour, 10));
    // A pair's Tuesday opens at 22:00 UTC, a future's at 23:00 after an hour's break.
    assert_eq!(hour(Grid::Forex, 21), Some(14.0));
    assert_eq!(hour(Grid::Forex, 22), Some(15.0));
    assert_eq!(hour(Grid::Globex, 22), Some(14.0), "the break");
    assert_eq!(hour(Grid::Globex, 23), Some(15.0));
}

#[test]
fn a_live_bar_the_evening_opens_inside_turns_to_the_new_day_with_it() {
    let read = |now| live(Grid::Globex, "close", at(14, 20, 0), 4 * HOUR, now);
    assert_eq!(read(at(14, 22, 50)), Some(14.0));
    assert_eq!(read(at(14, 23, 10)), Some(15.0));
    // The last tick of a bar can run after its end, when the next day is already open.
    let late = live(Grid::Forex, "close", at(14, 21, 0), HOUR, at(14, 22, 1));
    assert_eq!(late, Some(14.0));
}

#[test]
fn a_day_is_new_on_the_bar_its_session_opens_on_only() {
    let is_new = |hour| {
        let now = at(14, hour, 10);
        live(
            Grid::Forex,
            "barstate.isnew ? 1.0 : 0.0",
            at(14, hour, 0),
            HOUR,
            now,
        )
    };
    assert_eq!(is_new(22), Some(1.0));
    assert_eq!(is_new(23), Some(0.0));
}

#[test]
fn a_finished_bar_reads_no_day_before_it_closed() {
    let hours: Vec<i64> = (20..26).map(|hour| at(14, 0, 0) + hour * HOUR).collect();
    for grid in [Grid::Forex, Grid::Globex] {
        // Monday closes at 22:00 UTC; nothing of Tuesday is known to any of these bars.
        let read = history(grid, "", &hours, HOUR);
        let monday = Some(14.0);
        let expected = [Some(11.0), monday, monday, monday, monday, monday];
        assert_eq!(read, expected, "{grid:?}");
    }
}

#[test]
fn a_look_ahead_starts_where_the_days_session_opens() {
    // The chart ends at the midnight the new day is stamped at.
    let hours: Vec<i64> = (20..24).map(|hour| at(14, hour, 0)).collect();
    let (monday, tuesday) = (Some(14.0), Some(15.0));
    let read = |options: &str| history(Grid::Globex, &format!("{AHEAD}{options}"), &hours, HOUR);
    assert_eq!(read(""), [monday, monday, monday, tuesday]);
    assert_eq!(
        read(", gaps = barmerge.gaps_on"),
        [monday, None, None, tuesday]
    );
    assert_eq!(read(", calc_bars_count = 1"), [None, None, None, tuesday]);
    assert_eq!(
        read(", calc_bars_count = 2"),
        [monday, monday, monday, tuesday]
    );
}

#[test]
fn a_daily_bar_reads_the_day_of_its_own_date() {
    let read = history(Grid::Globex, AHEAD, &[at(14, 0, 0), at(15, 0, 0)], DAY);
    assert_eq!(read, [Some(14.0), Some(15.0)]);
}

/// A grain's session opens at 20:00 New York, in winter an hour after the midnight its day is dated
/// at: the day is still the one a daily bar of that date reads.
#[test]
fn a_live_daily_bar_reads_the_day_of_its_date_whenever_that_opens() {
    for grid in [Grid::Forex, Grid::Globex, Grid::Grains] {
        for hour in [0, 12, 23] {
            let now = at(15, hour, 30);
            let read = live(grid, "close", at(15, 0, 0), DAY, now);
            assert_eq!(read, Some(15.0), "{grid:?} {hour}");
        }
    }
}

/// A pair's own daily chart is stamped at the rollover, two hours before the dates of the market it
/// reads.
#[test]
fn a_daily_bar_stamped_at_the_rollover_reads_the_day_it_closes_on() {
    let source = script("close", "");
    let (open, now) = (at(14, 22, 0), at(15, 12, 0));
    let read = live_on(Grid::Forex, &source, Grid::Globex, open, DAY, now);
    assert_eq!(read, Some(15.0));
}

/// A future's week is stamped at the rollover, an hour before its session opens.
#[test]
fn a_live_weekly_bar_reads_the_week_of_its_own_rollover() {
    let source = request("1W", "close", "");
    let (open, now) = (at(13, 22, 0), at(15, 12, 0));
    for grid in [Grid::Globex, Grid::Grains] {
        let read = live_on(Grid::Globex, &source, grid, open, 7 * DAY, now);
        assert_eq!(read, Some(14.0), "{grid:?}");
    }
}

#[test]
fn a_daily_bar_reads_the_week_from_its_monday_on() {
    let days = [at(13, 0, 0), at(14, 0, 0), at(15, 0, 0)];
    for grid in [Grid::Forex, Grid::Globex, Grid::Grains] {
        let read = history_of(&request("1W", "close", AHEAD), grid, &days, DAY);
        assert_eq!(read, [Some(7.0), Some(14.0), Some(14.0)], "{grid:?}");
    }
}

/// The source holds Tuesday, which opened before the midnight Monday's bar ends at.
#[test]
fn a_daily_chart_counts_no_day_after_its_last() {
    let days = [at(13, 0, 0), at(14, 0, 0)];
    for grid in [Grid::Forex, Grid::Globex] {
        let ahead = history(grid, &format!("{AHEAD}, calc_bars_count = 1"), &days, DAY);
        assert_eq!(ahead, [None, Some(14.0)], "{grid:?}");
        let closed = history(grid, ", calc_bars_count = 1", &days, DAY);
        assert_eq!(closed, [None, Some(14.0)], "{grid:?}");
    }
}

#[test]
fn a_day_or_week_is_new_on_the_daily_bar_of_its_first_date() {
    let is_new = |timeframe: &str, grid, day| {
        let source = request(timeframe, "barstate.isnew ? 1.0 : 0.0", "");
        let (open, now) = (at(day, 0, 0), at(day, 12, 0));
        live_on(Grid::Utc, &source, grid, open, DAY, now)
    };
    for grid in [Grid::Forex, Grid::Globex, Grid::Grains] {
        assert_eq!(is_new("1D", grid, 15), Some(1.0), "{grid:?}");
        assert_eq!(is_new("1W", grid, 14), Some(1.0), "{grid:?}");
        assert_eq!(is_new("1W", grid, 15), Some(0.0), "{grid:?}");
    }
}
