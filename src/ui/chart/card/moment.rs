//! Where a moment of the account's — a fill it made, the sale of an option — stands on a chart of
//! the market: the bar it falls in, how far across that bar it lies, and where that bar is on the
//! plot.
//!
//! Both IBKR marks use this: the arrows at the fills and the dot at the price an option was sold at,
//! so a fill and a sale at the same moment land on the same point of the same candle. The band of an
//! option that is still short ends here too, at the close of the day it expires on — which a chart
//! that has not drawn that day yet can still be told.

use super::*;
use crate::model::chart::events;
use degenview_fundamentals::Day;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::session;

const DAY_MS: i64 = 86_400_000;

/// The bar a moment at `at` belongs to, and how far into it: the moment is a point inside the bar,
/// so a fill at 10:05 on a quarter-hour chart sits a third of the way along its bar.
///
/// A moment outside the bars of its day — before the open, or after the close — goes at the edge of
/// the session's first or last bar, since the hours around them are not drawn. `None` for a day the
/// chart has no bar of: the data lags it, or a replay has not reached it yet.
pub(super) fn bar_of_moment(
    at: i64,
    candles: &[Kline],
    calendar: Calendar,
) -> Option<(usize, f32)> {
    candles.last()?;
    // The moment's own New York date: a chart with no bar of that day has nowhere to put it.
    let day = Day::from_epoch_days(session::local_day(at) as i32);
    let first = events::bar_of(day, candles, calendar, false)?;
    // A bar of a day or longer stands for the session whole, so the moment goes at its middle.
    if calendar.timeframe.nominal_ms() >= DAY_MS {
        return Some((first, 0.5));
    }
    let passed = candles[first..].partition_point(|candle| candle.open_time <= at);
    let index = first + passed.saturating_sub(1);
    let candle = &candles[index];
    let span = candle.close_time - candle.open_time;
    let inside = if span > 0 {
        ((at - candle.open_time) as f32 / span as f32).clamp(0.0, 1.0)
    } else {
        0.5
    };
    Some((index, inside))
}

/// Where `bar` stands across `plot`, as bars and fractions of one: `0` at the series' first bar's
/// left edge, `1` past its right, and `300.5` in the middle of the slot a bar numbered 300 takes.
/// A bar the chart has no candle for — a day still to come — has its place all the same.
pub(super) fn x_of(plot: Rect, view: &View, bar: f32) -> f32 {
    plot.left() + view.slot_width * (bar - view.start as f32 + view.lead)
}

/// Where the close of the session of the day `at` falls on stands, as bars and fractions of one,
/// and whether the chart draws that day: `false` for a day still to come, whose place is counted
/// out from the newest bar by `calendar`.
///
/// This is where an option's band ends. A day the chart has bars of ends at its last bar's right
/// edge — the close the contract lived to — and a day past the newest bar ends where that day will
/// stand, not at the plot's own edge, which says nothing about the option.
pub(super) fn close_of_day(at: i64, candles: &[Kline], calendar: Calendar) -> Option<(f32, bool)> {
    let last = candles.last()?;
    let day = session::local_day(at);
    if day <= session::bar_day(last.open_time) {
        // The first bar after the day is where its last bar ends, and `held` finds it whether the
        // chart's bars are the day's own or a week that holds it.
        let held = candles.partition_point(|candle| session::bar_day(candle.open_time) <= day);
        return Some((held as f32, true));
    }
    // Counted from the newest bar: the bars `calendar` puts between it and that day's close.
    let steps = calendar.steps(last.open_time, at).max(1.0);
    Some(((candles.len() - 1) as f32 + steps as f32, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;
    use degenview_market_core::calendar::days_from_civil;
    use degenview_market_core::market::bucket::Grid;

    const HOUR_MS: i64 = 3_600_000;

    /// A quarter-hour bar of Thu 8 August 2024 opening at New York wall time `ms_of_day` (EDT).
    fn candle(ms_of_day: i64, price: f64) -> Kline {
        let open_time = session::at_local(days_from_civil(2024, 8, 8), ms_of_day);
        Kline {
            open_time,
            close_time: open_time + 15 * 60_000,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        }
    }

    /// The session's last hour: 15:30, 15:45.
    fn session_end() -> Vec<Kline> {
        vec![
            candle(15 * HOUR_MS + 30 * 60_000, 100.0),
            candle(15 * HOUR_MS + 45 * 60_000, 101.0),
        ]
    }

    fn quarter_hours() -> Calendar {
        Calendar {
            grid: Grid::UsEquities,
            timeframe: Timeframe::MINUTE_15,
        }
    }

    #[test]
    fn a_moment_sits_at_its_own_point_inside_its_bar() {
        let bars = session_end();
        let at = session::at_local(days_from_civil(2024, 8, 8), 15 * HOUR_MS + 50 * 60_000);
        let (index, inside) = bar_of_moment(at, &bars, quarter_hours()).expect("a bar of that day");
        assert_eq!(index, 1, "the 15:45 bar");
        assert!((inside - 5.0 / 15.0).abs() < 1e-6, "{inside}");
    }

    #[test]
    fn a_moment_outside_the_bars_of_its_day_goes_at_their_edge() {
        let bars = session_end();
        let day = days_from_civil(2024, 8, 8);
        // 19:45, hours after the last bar closed: the session's last bar, at its right edge.
        let evening = session::at_local(day, 19 * HOUR_MS + 45 * 60_000);
        let (index, inside) = bar_of_moment(evening, &bars, quarter_hours()).expect("a bar");
        assert_eq!(index, 1);
        assert_eq!(inside, 1.0);
        // 09:20, before the first bar opens: the same day's first bar, at its left edge.
        let morning = session::at_local(day, 9 * HOUR_MS + 20 * 60_000);
        let (index, inside) = bar_of_moment(morning, &bars, quarter_hours()).expect("a bar");
        assert_eq!(index, 0);
        assert_eq!(inside, 0.0);
    }

    #[test]
    fn a_moment_of_a_day_the_chart_has_not_got_is_not_drawn() {
        let bars = session_end();
        let later = session::at_local(days_from_civil(2024, 8, 12), 11 * HOUR_MS);
        assert_eq!(bar_of_moment(later, &bars, quarter_hours()), None);
        assert_eq!(bar_of_moment(0, &[], quarter_hours()), None);
    }

    /// On a daily bar the moment has no place inside it: the bar stands for the whole session.
    #[test]
    fn a_moment_on_a_daily_bar_goes_at_its_middle() {
        let at = session::at_local(days_from_civil(2024, 8, 8), 11 * HOUR_MS);
        let open_time = session::at_local(days_from_civil(2024, 8, 8), 0);
        let bars = [Kline {
            open_time,
            close_time: open_time + DAY_MS,
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            volume: 0.0,
        }];
        let daily = Calendar {
            grid: Grid::UsEquities,
            timeframe: Timeframe::DAY_1,
        };
        assert_eq!(bar_of_moment(at, &bars, daily), Some((0, 0.5)));
    }

    /// A band ends at the close of a day the chart draws: the first bar after it is where its last
    /// one ends.
    #[test]
    fn a_day_s_close_stands_where_its_last_bar_ends() {
        let bars = session_end();
        let at = session::at_local(days_from_civil(2024, 8, 8), 16 * HOUR_MS);
        assert_eq!(close_of_day(at, &bars, quarter_hours()), Some((2.0, true)));
    }

    /// A day the chart has no bar of yet keeps a place all the same: the slot `calendar` counts it
    /// into past the newest bar, marked as one that is still to come, so a band for an option that
    /// expires in March stops in March rather than at the plot's edge.
    #[test]
    fn a_day_still_to_come_stands_where_it_will() {
        let bars = session_end();
        let later = session::at_local(days_from_civil(2024, 8, 12), 16 * HOUR_MS);
        let (bar, drawn) = close_of_day(later, &bars, quarter_hours()).expect("its place");
        assert!(!drawn, "the chart has no bar of that day");
        assert!(bar > 1.0, "past the newest bar: {bar}");
        assert_eq!(close_of_day(0, &[], quarter_hours()), None);
    }
}
