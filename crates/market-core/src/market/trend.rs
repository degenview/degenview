//! A market's recent closes, as a sparkline or a small chart draws them: what a read found, and
//! which closes of a provider's candles fall inside the span shown.

use crate::Kline;
use crate::market::session;

const DAY_MS: i64 = 86_400_000;

/// What is known about a market's recent closes. A market not heard about yet has no `Trend`
/// at all (it is still loading).
#[derive(Clone, Debug, PartialEq)]
pub enum Trend {
    /// Prices, oldest first: closes, led by the opening price where the span is the last day.
    Ready(Vec<f32>),
    /// The market has no history to show.
    Unavailable,
}

/// Trading days an average volume is taken over.
pub const VOLUME_DAYS: usize = 30;

/// A market's volume in its newest daily candle, against its average per day. Both are read from
/// the same candles, so they are in one unit and from one feed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayVolume {
    pub latest: f64,
    /// Over the newest [`VOLUME_DAYS`] candles, or all there are when fewer.
    pub average: f64,
}

/// The volume of daily `candles`, oldest first; `None` when the market reports none.
pub fn day_volume(candles: &[Kline]) -> Option<DayVolume> {
    let latest = candles.last()?.volume;
    let recent = &candles[candles.len().saturating_sub(VOLUME_DAYS)..];
    let average = recent.iter().map(|candle| candle.volume).sum::<f64>() / recent.len() as f64;
    (average > 0.0).then_some(DayVolume { latest, average })
}

/// The daily candles that opened within `days` calendar days of the newest one, oldest first. A
/// calendar span, not a candle count, so a stock's week is its five sessions and a coin's is seven
/// days.
pub fn within(candles: &[Kline], days: u32) -> impl Iterator<Item = &Kline> {
    let since = candles
        .last()
        .map_or(0, |newest| first_day_of(newest.open_time, days));
    candles
        .iter()
        .filter(move |candle| candle.open_time >= since)
}

/// The fewest closes a span is cut down to: a stock's three days are its last three sessions, not
/// the one that a weekend leaves of them on a Monday.
const SHORTEST_CUT: usize = 3;

/// The part of a line of daily closes that `days` calendar days up to its newest take in, oldest
/// first, but at least the newest three. `opens` are the open times of the candles that gave
/// `closes`.
pub fn cut_to_days<'a>(opens: &[i64], closes: &'a [f32], days: u32) -> &'a [f32] {
    let Some(newest) = opens.last() else {
        return closes;
    };
    let since = first_day_of(*newest, days);
    let within = opens
        .iter()
        .rev()
        .take_while(|open| **open >= since)
        .count();
    &closes[closes.len().saturating_sub(within.max(SHORTEST_CUT))..]
}

/// When the first of `days` calendar days ending with the candle that opened at `newest` began.
fn first_day_of(newest: i64, days: u32) -> i64 {
    newest - i64::from(days.saturating_sub(1)) * DAY_MS
}

/// The line of the candles that opened within the 24 hours up to the newest one.
/// Counted back from the newest candle, so a market resting over a weekend still has its last day.
pub fn last_day_line(candles: &[Kline]) -> Vec<f32> {
    let Some(newest) = candles.last() else {
        return Vec::new();
    };
    let since = newest.open_time - DAY_MS;
    line_from_open(candles.iter().filter(|candle| candle.open_time > since))
}

/// The line of the newest candle's New York day: a US stock's last session, whose change is the
/// one quoted, rather than 24 hours that would reach into the session before.
pub fn last_session_line(candles: &[Kline]) -> Vec<f32> {
    let Some(newest) = candles.last() else {
        return Vec::new();
    };
    let day = session::local_day(newest.open_time);
    line_from_open(
        candles
            .iter()
            .filter(|candle| session::local_day(candle.open_time) == day),
    )
}

/// The line of the newest candle's UTC date: the last session of a market whose session lies
/// inside one UTC day (a European fund's, 08:00 to 16:30 UTC), rather than 24 hours that would
/// reach into the session before.
pub fn last_utc_day_line(candles: &[Kline]) -> Vec<f32> {
    let Some(newest) = candles.last() else {
        return Vec::new();
    };
    let day = newest.open_time.div_euclid(DAY_MS);
    line_from_open(
        candles
            .iter()
            .filter(|candle| candle.open_time.div_euclid(DAY_MS) == day),
    )
}

/// The price a span opened at, then each of its candles' closes, oldest first. A span of one
/// candle, a session that has just opened, is already a line.
fn line_from_open<'a>(span: impl Iterator<Item = &'a Kline>) -> Vec<f32> {
    let mut span = span.peekable();
    let opened = span.peek().map(|candle| candle.open as f32);
    opened
        .into_iter()
        .chain(span.map(|candle| candle.close as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(index: i64, close: f64) -> Kline {
        Kline {
            open_time: index * DAY_MS,
            close_time: (index + 1) * DAY_MS - 1,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        }
    }

    fn closes_within(candles: &[Kline], days: u32) -> Vec<f64> {
        within(candles, days).map(|candle| candle.close).collect()
    }

    #[test]
    fn keeps_the_days_of_the_span_ending_at_the_newest_candle() {
        let candles: Vec<Kline> = (0..10).map(|index| day(index, index as f64)).collect();
        assert_eq!(
            closes_within(&candles, 7),
            vec![3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]
        );
        assert_eq!(closes_within(&candles[..3], 7), vec![0.0, 1.0, 2.0]);
        assert!(closes_within(&[], 7).is_empty());
    }

    #[test]
    fn a_line_is_cut_to_its_newest_days_and_a_weekend_does_not_empty_it() {
        let cut = |days: &[i64], span| {
            let opens: Vec<i64> = days.iter().map(|day| day * DAY_MS).collect();
            let closes: Vec<f32> = days.iter().map(|day| *day as f32).collect();
            cut_to_days(&opens, &closes, span).to_vec()
        };
        // A coin trades every day.
        let coin: Vec<i64> = (0..30).collect();
        assert_eq!(cut(&coin, 3), [27.0, 28.0, 29.0]);
        assert_eq!(cut(&coin, 7).len(), 7);
        assert_eq!(cut(&coin, 30).len(), 30);
        // A stock on a Monday: Thursday and Friday lie before the weekend.
        let stock = [0, 1, 2, 3, 4, 7, 8, 9, 10, 11, 14];
        assert_eq!(cut(&stock, 3), [10.0, 11.0, 14.0]);
        assert_eq!(cut(&stock, 7), [8.0, 9.0, 10.0, 11.0, 14.0]);
        // A market with fewer draws what it has.
        assert_eq!(cut(&[4, 5], 3), [4.0, 5.0]);
        assert_eq!(cut(&[4, 5], 7), [4.0, 5.0]);
        assert!(cut(&[], 3).is_empty());
    }

    #[test]
    fn a_last_day_ends_at_the_newest_candle_and_a_session_at_its_new_york_day() {
        let hour = |index: i64| Kline {
            open_time: index * 3_600_000,
            open: index as f64 - 0.5,
            ..day(0, index as f64)
        };
        let candles: Vec<Kline> = (0..60).map(hour).collect();
        // The 24 closes after the price the first of them opened at.
        assert_eq!(last_day_line(&candles).len(), 25);
        assert_eq!(last_day_line(&candles)[..2], [35.5, 36.0]);
        // Hour 59 is 11:00 UTC on 3 January 1970, which began in New York at 05:00 UTC.
        assert_eq!(last_session_line(&candles)[..2], [52.5, 53.0]);
        // A European fund's session is its UTC date: hours 48 to 59.
        assert_eq!(last_utc_day_line(&candles).len(), 13);
        assert_eq!(last_utc_day_line(&candles)[..2], [47.5, 48.0]);
        assert!(
            last_day_line(&[]).is_empty()
                && last_session_line(&[]).is_empty()
                && last_utc_day_line(&[]).is_empty()
        );
    }

    #[test]
    fn a_session_of_one_candle_is_a_line_from_its_open() {
        let candle = |open_time: i64, open: f64, close: f64| Kline {
            open_time,
            open,
            ..day(0, close)
        };
        // 20:00 UTC on one day, then the first candle of the next day's session, 14:30 UTC.
        let candles = [
            candle(DAY_MS + 20 * 3_600_000, 10.0, 11.0),
            candle(2 * DAY_MS + 14 * 3_600_000 + 1_800_000, 12.0, 13.0),
        ];
        assert_eq!(last_session_line(&candles), [12.0, 13.0]);
        assert_eq!(last_utc_day_line(&candles), [12.0, 13.0]);
        assert_eq!(last_day_line(&candles), [10.0, 11.0, 13.0]);
    }

    #[test]
    fn a_span_counts_calendar_days_not_candles() {
        // Weekdays only, as a stock trades: Monday 0 to Friday 4, then Monday 7 to Friday 11.
        let candles: Vec<Kline> = [0, 1, 2, 3, 4, 7, 8, 9, 10, 11]
            .into_iter()
            .map(|index| day(index, index as f64))
            .collect();
        assert_eq!(closes_within(&candles, 7), vec![7.0, 8.0, 9.0, 10.0, 11.0]);
    }

    #[test]
    fn volume_is_the_newest_day_against_the_average_of_the_last_thirty() {
        let day = |volume: f64| Kline {
            open_time: 0,
            close_time: 0,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume,
        };
        let mut candles = vec![day(1_000.0)];
        candles.extend((0..29).map(|_| day(10.0)));
        candles.push(day(40.0));
        let volume = day_volume(&candles).expect("volume");
        assert_eq!(volume.latest, 40.0);
        assert!(
            (volume.average - 11.0).abs() < 1e-9,
            "the oldest day is outside"
        );
        assert_eq!(day_volume(&[day(0.0), day(0.0)]), None);
        assert_eq!(day_volume(&[]), None);
    }
}
