//! Which releases a chart marks and which of its bars each one sits on. Pure arithmetic over the
//! chart's candles and calendar; markers are the app's to draw.

#[cfg(test)]
mod tests;

use crate::{EconomicEvent, Importance};
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::line;
use degenview_market_core::market::session::forex;
use degenview_market_core::{Kline, TimeUnit};

const DAY_MS: i64 = 86_400_000;

/// A release a chart marks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Marked {
    /// Its place in the list asked about.
    pub index: usize,
    /// The instant it is marked at.
    pub at_ms: i64,
}

/// The releases of `countries` rated `at_least` that a chart standing at `now_ms` marks, in the
/// order held, with `only_to_come` leaving out those that are past.
pub fn marked<'a>(
    releases: &'a [EconomicEvent],
    countries: &'a [&str],
    at_least: Importance,
    only_to_come: bool,
    now_ms: i64,
) -> impl Iterator<Item = Marked> + 'a {
    releases
        .iter()
        .enumerate()
        .filter(move |(_, release)| release.importance >= at_least)
        .filter(|(_, release)| countries.contains(&release.country.as_str()))
        .filter(move |(_, release)| !only_to_come || still_ahead(release, now_ms))
        .map(|(index, release)| Marked {
            index,
            // Only the date known: the noon of it is on that date's bar of every market.
            at_ms: if release.exact_time {
                release.at_ms
            } else {
                start_of_date(release.at_ms) + DAY_MS / 2
            },
        })
}

/// Whether `release` is still to come at `now_ms`: to the end of its date where the time is not
/// known.
fn still_ahead(release: &EconomicEvent, now_ms: i64) -> bool {
    if release.exact_time {
        release.at_ms >= now_ms
    } else {
        start_of_date(release.at_ms) + DAY_MS > now_ms
    }
}

fn start_of_date(at_ms: i64) -> i64 {
    at_ms.div_euclid(DAY_MS) * DAY_MS
}

/// The bar that holds the instant `at`: the one trading then, else the next to trade. Past the
/// newest bar, the slot its bar will open in (`None` there when `future` is off); before the
/// oldest, nowhere.
pub fn bar_of_instant(
    at: i64,
    candles: &[Kline],
    calendar: Calendar,
    future: bool,
) -> Option<usize> {
    let first = candles.first()?.open_time;
    // Yahoo stamps a currency market's days at the midnight of the trading date they close on:
    // the instant is looked up by its own trading date there.
    let dated = !calendar.is_shorter_than_a_day()
        && calendar.grid.is_forex_day()
        && first.rem_euclid(DAY_MS) == 0;
    let at = if dated {
        forex::trading_day(at) * DAY_MS
    } else {
        at
    };
    if at < first {
        return None;
    }
    let after = candles.partition_point(|candle| candle.open_time <= at);
    let bar = after - 1;
    if at <= covered_until(&candles[bar], calendar, line::is_points(candles)) {
        return Some(bar);
    }
    if after < candles.len() {
        return Some(after);
    }
    let last = candles.last()?;
    let steps = calendar.steps(last.open_time, at).floor().max(1.0);
    future.then(|| candles.len() - 1 + steps as usize)
}

/// The last instant `candle` holds: a bar shorter than a day until it stops trading, a longer
/// one to the end of its day, week or month, hours after the market shut.
fn covered_until(candle: &Kline, calendar: Calendar, points: bool) -> i64 {
    // A series of samples has no bar ends of its own, and a feed stamps a month's end thirty
    // days after its open, short of a 31st and past the end of February.
    if points
        || candle.close_time <= candle.open_time
        || calendar.timeframe.unit() == TimeUnit::Month
    {
        calendar.after(candle.open_time, 1.0) - 1
    } else if calendar.is_shorter_than_a_day() {
        calendar.traded_until(candle)
    } else {
        candle.close_time
    }
}
