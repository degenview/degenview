//! Where "Go to" takes a chart: a moment, or the stretch between two, and the bar each stands
//! on. Pure: the workspace loads the history it needs and the card moves its viewport.

use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Kline, Timeframe};

const DAY_MS: i64 = 86_400_000;

/// A point in a chart's history. A chart of days or longer is picked by date alone, since a
/// provider may stamp a day at its own midnight; a shorter one by the instant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Moment {
    /// UTC, epoch milliseconds.
    At(i64),
    /// Days since 1970-01-01 of the trading day.
    Day(i64),
}

impl Moment {
    /// The day of a calendar date.
    #[cfg(test)]
    pub fn on(year: i64, month: i64, day: i64) -> Self {
        Self::Day(degenview_market_core::calendar::days_from_civil(
            year, month, day,
        ))
    }

    /// Whether the history held goes back as far as this moment.
    pub fn is_held(self, candles: &[Kline], grid: Grid) -> bool {
        self.last_opened(candles, grid).is_some()
    }

    /// The candle this moment falls on, picked as TradingView picks it: the one it is inside,
    /// or, where the market was shut then, the next one. The newest where none comes after, and
    /// `None` when every candle is later.
    pub fn bar(self, candles: &[Kline], grid: Grid, timeframe: Timeframe) -> Option<usize> {
        let index = self.last_opened(candles, grid)?;
        let end = grid.session_end_ms(timeframe, candles[index].open_time);
        let over = match self {
            Self::At(ms) => ms >= end,
            Self::Day(day) => grid.trading_day(end - 1) < day,
        };
        Some((index + usize::from(over)).min(candles.len() - 1))
    }

    fn last_opened(self, candles: &[Kline], grid: Grid) -> Option<usize> {
        match self {
            Self::At(ms) => candles.partition_point(|candle| candle.open_time <= ms),
            Self::Day(day) => {
                candles.partition_point(|candle| grid.trading_day(candle.open_time) <= day)
            }
        }
        .checked_sub(1)
    }

    /// Roughly when it is, for judging how much history lies between it and the oldest bar.
    pub fn epoch_ms(self) -> i64 {
        match self {
            Self::At(ms) => ms,
            Self::Day(day) => day.saturating_mul(DAY_MS),
        }
    }
}

/// What the dialog asks a chart to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoTo {
    /// The bar of a moment in the middle of the view.
    Date(Moment),
    /// Every bar from one moment to another.
    Range { from: Moment, to: Moment },
}

impl GoTo {
    /// The earliest moment it shows: how far back the chart has to reach.
    pub fn earliest(self) -> Moment {
        match self {
            Self::Date(moment) => moment,
            Self::Range { from, .. } => from,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(opens: &[i64]) -> Vec<Kline> {
        opens
            .iter()
            .map(|&open_time| Kline {
                open_time,
                close_time: open_time,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
            })
            .collect()
    }

    const HOUR: i64 = 3_600_000;

    /// `hour:minute` UTC on a day of March 2024, New York then five hours behind.
    fn march(day: i64, hour: i64, minute: i64) -> i64 {
        Moment::on(2024, 3, day).epoch_ms() + hour * HOUR + minute * 60_000
    }

    #[test]
    fn a_moment_is_on_the_candle_it_is_inside() {
        let candles = bars(&[HOUR, 2 * HOUR, 3 * HOUR]);
        let at = |ms| Moment::At(ms).bar(&candles, Grid::Utc, Timeframe::HOUR_1);
        assert_eq!(at(2 * HOUR), Some(1));
        assert_eq!(at(3 * HOUR - 1), Some(1));
        assert_eq!(at(9 * HOUR), Some(2), "past the newest");
        assert_eq!(at(HOUR - 1), None);
        assert_eq!(
            Moment::At(HOUR).bar(&[], Grid::Utc, Timeframe::HOUR_1),
            None
        );
    }

    #[test]
    fn a_time_the_market_was_shut_goes_to_the_next_candle() {
        // Monday's last hourly candle, cut short by the close at 21:00 UTC, and Tuesday's first.
        let candles = bars(&[march(4, 20, 30), march(5, 14, 30)]);
        let at = |ms| Moment::At(ms).bar(&candles, Grid::UsEquities, Timeframe::HOUR_1);
        assert_eq!(at(march(4, 20, 59)), Some(0));
        assert_eq!(at(march(4, 21, 10)), Some(1));
        assert_eq!(at(march(5, 5, 0)), Some(1));
    }

    #[test]
    fn a_date_takes_the_candle_of_its_trading_day_however_the_provider_stamps_it() {
        // Friday 1 March and Monday 4th, stamped at New York midnight.
        let candles = bars(&[march(1, 5, 0), march(4, 5, 0)]);
        let on = |day| Moment::on(2024, 3, day).bar(&candles, Grid::UsEquities, Timeframe::DAY_1);
        assert_eq!(on(1), Some(0));
        assert_eq!(on(2), Some(1), "a weekend goes on to Monday");
        assert_eq!(on(4), Some(1));
        assert_eq!(on(9), Some(1), "past the newest");
        assert_eq!(
            Moment::on(2024, 2, 29).bar(&candles, Grid::UsEquities, Timeframe::DAY_1),
            None
        );
    }
}
