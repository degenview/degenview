//! The data behind Table view: one row per bar the chart draws, with the values the chart's
//! visible indicators and scripts have on it.
//!
//! The rows are the chart's own bars (constructed ones for a price-based chart type, cut at the
//! replay position during a replay), so the table can never show a bar the chart does not, and
//! its numbers are formatted the way the chart prints them. Pure: the chart card builds the
//! feed, the view draws it.

use crate::format;
use crate::i18n::{tr, tr_c};
use crate::model::PriceFormat;
use crate::model::timezone::{bar_local_ms, moment_local_ms};
use crate::model::watchlist::quote::compact_number;
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_market_core::{Kline, Timeframe};

/// How a column's numbers read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueKind {
    /// A price: written with the chart's price format.
    Price,
    /// A plain reading (RSI, an oscillator): two decimals.
    Plain,
    /// A trend flip: `1` bullish, `-1` bearish.
    Flip,
}

/// One indicator or script plot, a value per bar (or none).
#[derive(Clone, Debug, PartialEq)]
pub struct Extra {
    pub title: String,
    pub kind: ValueKind,
    /// One entry per bar of the feed, oldest first.
    pub values: Vec<Option<f64>>,
}

/// A table column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Time,
    Open,
    High,
    Low,
    Close,
    Volume,
    Extra(usize),
}

/// Which end the table starts from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Order {
    #[default]
    NewestFirst,
    OldestFirst,
}

impl Order {
    pub fn flipped(self) -> Self {
        match self {
            Self::NewestFirst => Self::OldestFirst,
            Self::OldestFirst => Self::NewestFirst,
        }
    }
}

/// What the chart card hands the table each frame it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableFeed {
    /// What the bars are ("Candles", "Renko"), for the header.
    pub bars_label: String,
    /// Whether the bars have an open, high and low of their own (a line chart's do not).
    pub ohlc: bool,
    pub volume: bool,
    /// Whether the bars are shorter than a minute, so the Time column writes their seconds: two
    /// bars of one minute must not read as one time.
    pub seconds: bool,
    /// The timeframe of the chart's bars, if known.
    pub timeframe: Option<Timeframe>,
    /// Where the market cuts its buckets: the date a bar of a day or longer is written as (a
    /// currency pair's opens the evening before it).
    pub grid: Grid,
    /// The bars the chart draws, oldest first.
    pub bars: Vec<Kline>,
    pub extras: Vec<Extra>,
}

impl TableFeed {
    pub fn len(&self) -> usize {
        self.bars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
    }

    /// The columns, in reading order.
    pub fn columns(&self) -> Vec<Column> {
        let mut columns = vec![Column::Time];
        if self.ohlc {
            columns.extend([Column::Open, Column::High, Column::Low]);
        }
        columns.push(Column::Close);
        if self.volume {
            columns.push(Column::Volume);
        }
        columns.extend((0..self.extras.len()).map(Column::Extra));
        columns
    }

    pub fn title(&self, column: Column) -> String {
        match column {
            Column::Time => tr!("Time").to_owned(),
            Column::Open => tr_c!("price", "Open").to_owned(),
            Column::High => tr!("High").to_owned(),
            Column::Low => tr!("Low").to_owned(),
            Column::Close => tr_c!("price", "Close").to_owned(),
            Column::Volume => tr!("Volume").to_owned(),
            Column::Extra(index) => self
                .extras
                .get(index)
                .map(|extra| extra.title.clone())
                .unwrap_or_default(),
        }
    }

    /// The bar shown on row `row` (0 is the top row).
    pub fn bar_at(&self, row: usize, order: Order) -> Option<usize> {
        if row >= self.bars.len() {
            return None;
        }
        Some(match order {
            Order::NewestFirst => self.bars.len() - 1 - row,
            Order::OldestFirst => row,
        })
    }

    /// The text of one cell, written as the chart writes the same number.
    pub fn cell(&self, bar: usize, column: Column, price: PriceFormat) -> String {
        let Some(kline) = self.bars.get(bar) else {
            return String::new();
        };
        match column {
            Column::Time => {
                let calendar = self.timeframe.map(|timeframe| Calendar {
                    grid: self.grid,
                    timeframe,
                });
                let is_calendar = calendar.is_some_and(Calendar::is_dated);
                let local_ms = calendar.map_or_else(
                    || moment_local_ms(kline.open_time),
                    |calendar| bar_local_ms(kline.open_time, calendar),
                );
                if self.seconds && !is_calendar {
                    format::timestamp_seconds(local_ms)
                } else {
                    format::timestamp(local_ms)
                }
            }
            Column::Open => price.format(kline.open),
            Column::High => price.format(kline.high),
            Column::Low => price.format(kline.low),
            Column::Close => price.format(kline.close),
            Column::Volume => compact_number(kline.volume),
            Column::Extra(index) => {
                let Some(extra) = self.extras.get(index) else {
                    return String::new();
                };
                match extra.values.get(bar).copied().flatten() {
                    None => "—".to_owned(),
                    Some(value) => match extra.kind {
                        ValueKind::Price => price.format(value),
                        ValueKind::Plain => plain_reading(value),
                        ValueKind::Flip if value > 0.0 => tr!("Bullish").to_owned(),
                        ValueKind::Flip => tr!("Bearish").to_owned(),
                    },
                }
            }
        }
    }
}

/// A value that is not a price: two decimals, and for one too small to show in them, enough for
/// three digits of it.
fn plain_reading(value: f64) -> String {
    let magnitude = value.abs();
    let decimals = if magnitude == 0.0 || magnitude >= 0.1 {
        2
    } else {
        (2.0 - magnitude.log10().floor()).min(12.0) as usize
    };
    format!("{value:.decimals$}")
}

/// A script's per-bar values, which end on the newest bar, laid onto `bars` bars (oldest
/// first); the bars before the script's first value are empty.
pub fn align_right(values: &[Option<f64>], bars: usize) -> Vec<Option<f64>> {
    let mut aligned = vec![None; bars];
    let offset = bars as isize - values.len() as isize;
    for (index, value) in values.iter().enumerate() {
        let slot = index as isize + offset;
        if slot >= 0 && (slot as usize) < bars {
            aligned[slot as usize] = *value;
        }
    }
    aligned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(open_time: i64, open: f64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 59_999,
            open,
            high: open.max(close) + 1.0,
            low: open.min(close) - 1.0,
            close,
            volume: 1_500.0,
        }
    }

    fn feed() -> TableFeed {
        TableFeed {
            bars_label: "Candles".to_owned(),
            ohlc: true,
            volume: true,
            seconds: false,
            timeframe: None,
            grid: Grid::Utc,
            bars: vec![
                bar(0, 100.0, 101.0),
                bar(60_000, 101.0, 99.5),
                bar(120_000, 99.5, 102.0),
            ],
            extras: vec![
                Extra {
                    title: "EMA 21".to_owned(),
                    kind: ValueKind::Price,
                    values: vec![None, Some(100.0), Some(100.5)],
                },
                Extra {
                    title: "RSI".to_owned(),
                    kind: ValueKind::Plain,
                    values: vec![None, None, Some(55.456)],
                },
                Extra {
                    title: "Supertrend".to_owned(),
                    kind: ValueKind::Flip,
                    values: vec![None, Some(-1.0), Some(1.0)],
                },
            ],
        }
    }

    #[test]
    fn the_time_column_writes_seconds_for_bars_shorter_than_a_minute() {
        let mut feed = feed();
        feed.bars[1].open_time = 1_000;
        let cell = |feed: &TableFeed, bar| feed.cell(bar, Column::Time, PriceFormat::default());
        // A minute chart's cells read the minute: the two bars cannot be told apart by seconds.
        assert_eq!(cell(&feed, 0), cell(&feed, 1));
        feed.seconds = true;
        assert_eq!(cell(&feed, 0), "1970-01-01 00:00:00");
        assert_eq!(cell(&feed, 1), "1970-01-01 00:00:01");
    }

    #[test]
    fn newest_bars_come_first_by_default() {
        let feed = feed();
        assert_eq!(feed.bar_at(0, Order::NewestFirst), Some(2));
        assert_eq!(feed.bar_at(2, Order::NewestFirst), Some(0));
        assert_eq!(feed.bar_at(0, Order::OldestFirst), Some(0));
        assert_eq!(feed.bar_at(3, Order::NewestFirst), None);
        assert_eq!(Order::default(), Order::NewestFirst);
        assert_eq!(Order::NewestFirst.flipped(), Order::OldestFirst);
    }

    #[test]
    fn columns_follow_the_data_the_chart_has() {
        let mut feed = feed();
        assert_eq!(
            feed.columns(),
            [
                Column::Time,
                Column::Open,
                Column::High,
                Column::Low,
                Column::Close,
                Column::Volume,
                Column::Extra(0),
                Column::Extra(1),
                Column::Extra(2),
            ]
        );
        // A line chart has a value, not an open, high and low; no volume source has no volume.
        feed.ohlc = false;
        feed.volume = false;
        feed.extras.clear();
        assert_eq!(feed.columns(), [Column::Time, Column::Close]);
    }

    #[test]
    fn cells_are_written_the_way_the_chart_writes_them() {
        let feed = feed();
        let price = PriceFormat::AUTO;
        assert_eq!(feed.cell(2, Column::Time, price), "1970-01-01 00:02");
        assert_eq!(feed.cell(2, Column::Close, price), "102.00");
        assert_eq!(feed.cell(2, Column::Volume, price), "1.5K");
        assert_eq!(feed.cell(2, Column::Extra(0), price), "100.50");
        assert_eq!(feed.cell(2, Column::Extra(1), price), "55.46");
        assert_eq!(feed.cell(2, Column::Extra(2), price), "Bullish");
        assert_eq!(feed.cell(1, Column::Extra(2), price), "Bearish");
        assert_eq!(feed.cell(0, Column::Extra(0), price), "—");
        assert_eq!(feed.cell(9, Column::Close, price), "");
    }

    #[test]
    fn a_pinned_price_format_is_used() {
        let feed = feed();
        let pinned = PriceFormat {
            decimals: Some(4),
            ..PriceFormat::AUTO
        };
        assert_eq!(feed.cell(2, Column::Close, pinned), "102.0000");
    }

    #[test]
    fn titles_name_the_columns() {
        let feed = feed();
        assert_eq!(feed.title(Column::Close), "Close");
        assert_eq!(feed.title(Column::Extra(1)), "RSI");
        assert_eq!(feed.title(Column::Extra(9)), "");
    }

    #[test]
    fn a_script_series_ends_on_the_newest_bar() {
        let values = [Some(1.0), Some(2.0)];
        assert_eq!(align_right(&values, 4), [None, None, Some(1.0), Some(2.0)]);
        // A longer series is cut at its oldest end.
        let long = [Some(1.0), Some(2.0), Some(3.0)];
        assert_eq!(align_right(&long, 2), [Some(2.0), Some(3.0)]);
        assert_eq!(align_right(&[], 2), [None, None]);
    }

    #[test]
    fn time_cell_preserves_session_date_on_calendar_bars() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        let mut feed = feed();
        // 2026-07-01 00:00:00 UTC
        feed.bars[0].open_time = 1_782_864_000_000;
        let price = PriceFormat::default();

        with_timezone(ChartTimezone::NewYork, || {
            // Intraday: shifted to New York (UTC-4), displays June 30 at 20:00.
            feed.timeframe = Some(Timeframe::MINUTE_5);
            assert_eq!(feed.cell(0, Column::Time, price), "2026-06-30 20:00");

            // Daily (calendar bar): preserves session date (July 1), formatted as UTC.
            feed.timeframe = Some(Timeframe::DAY_1);
            assert_eq!(feed.cell(0, Column::Time, price), "2026-07-01 00:00");

            // A stock's week stamped on Labor Day, Monday 7 September, starts on Tuesday.
            feed.bars[0].open_time = 1_788_753_600_000;
            feed.timeframe = Some(Timeframe::WEEK_1);
            feed.grid = Grid::UsEquities;
            assert_eq!(feed.cell(0, Column::Time, price), "2026-09-08 00:00");
        });
    }

    #[test]
    fn a_currency_pairs_calendar_bar_is_written_as_the_date_it_trades_on() {
        let mut feed = feed();
        // Monday 30 Nov 2026's daily candle opens on Sunday 29 Nov at 22:00 UTC.
        feed.bars[0].open_time = 1_795_989_600_000;
        feed.timeframe = Some(Timeframe::DAY_1);
        feed.grid = Grid::Forex;
        assert_eq!(
            feed.cell(0, Column::Time, PriceFormat::default()),
            "2026-11-30 00:00"
        );
    }

    #[test]
    fn a_small_plain_reading_does_not_round_away() {
        for (value, written) in [
            (54.321, "54.32"),
            (-0.5, "-0.50"),
            (0.0, "0.00"),
            (0.05, "0.0500"),
            (-0.000_012_34, "-0.0000123"),
        ] {
            assert_eq!(plain_reading(value), written, "{value}");
        }
    }
}
