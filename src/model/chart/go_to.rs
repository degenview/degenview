//! Where "Go to" takes a chart: a moment, or the stretch between two, and the bar each stands
//! on. Pure: the workspace loads the history it needs and the card moves its viewport.

use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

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

    /// The bar this moment falls on: the last that opened at or before it. `None` when every
    /// bar is later, which is when older history is wanted.
    pub fn bar(self, candles: &[Kline], grid: Grid) -> Option<usize> {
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

    #[test]
    fn a_moment_stands_on_the_last_bar_opened_by_then() {
        let candles = bars(&[1_000, 2_000, 3_000]);
        assert_eq!(Moment::At(2_500).bar(&candles, Grid::Utc), Some(1));
        assert_eq!(Moment::At(3_000).bar(&candles, Grid::Utc), Some(2));
        assert_eq!(Moment::At(9_000).bar(&candles, Grid::Utc), Some(2));
        assert_eq!(Moment::At(999).bar(&candles, Grid::Utc), None);
        assert_eq!(Moment::At(1_000).bar(&[], Grid::Utc), None);
    }

    #[test]
    fn a_date_takes_the_bar_of_its_trading_day_however_the_provider_stamps_it() {
        // 2024-03-04, 05 and 06, stamped at New York midnight (05:00 UTC).
        let stamped = [4, 5, 6].map(|day| Moment::on(2024, 3, day).epoch_ms() + 5 * 3_600_000);
        let candles = bars(&stamped);
        assert_eq!(
            Moment::on(2024, 3, 5).bar(&candles, Grid::UsEquities),
            Some(1)
        );
        assert_eq!(Moment::on(2024, 3, 3).bar(&candles, Grid::UsEquities), None);
        // A weekend or holiday goes to the last day that traded.
        assert_eq!(
            Moment::on(2024, 3, 10).bar(&candles, Grid::UsEquities),
            Some(2)
        );
    }
}
