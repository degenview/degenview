//! The service's wire shapes. Every answer is a set of tables, `{"name": {"columns": [...],
//! "data": [[...]]}}`, and a row is read by the name of its column, never by its place: the
//! service adds columns without notice.

use crate::error::ProviderError;
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::bucket::{Grid, MOSCOW_ZONE};
use degenview_market_core::{Kline, Timeframe};
use serde_json::Value;

/// The service's `interval` for one of this venue's own candle lengths.
pub(super) fn interval(base: Timeframe) -> u32 {
    match base {
        Timeframe::MINUTE_10 => 10,
        Timeframe::HOUR_1 => 60,
        Timeframe::DAY_1 => 24,
        Timeframe::WEEK_1 => 7,
        Timeframe::MONTH_1 => 31,
        Timeframe::MONTH_3 => 4,
        _ => 1,
    }
}

/// One table of an answer: its column names and its rows.
pub(super) struct Table<'a> {
    columns: Vec<&'a str>,
    rows: &'a [Value],
}

/// The table `name` of a body, empty when the answer holds none: the service answers an unknown
/// security with a table that has no rows.
pub(super) fn table<'a>(value: &'a Value, name: &str) -> Table<'a> {
    let table = value.get(name);
    Table {
        columns: table
            .and_then(|table| table.get("columns"))
            .and_then(Value::as_array)
            .map(|columns| columns.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default(),
        rows: table
            .and_then(|table| table.get("data"))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice),
    }
}

/// One row, read by column name.
pub(super) struct Row<'a> {
    table: &'a Table<'a>,
    cells: &'a [Value],
}

impl<'a> Table<'a> {
    pub(super) fn rows(&'a self) -> impl Iterator<Item = Row<'a>> {
        self.rows.iter().filter_map(|row| {
            Some(Row {
                table: self,
                cells: row.as_array()?,
            })
        })
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }
}

impl Row<'_> {
    fn cell(&self, column: &str) -> Option<&Value> {
        let index = self.table.columns.iter().position(|name| *name == column)?;
        self.cells.get(index).filter(|cell| !cell.is_null())
    }

    pub(super) fn text(&self, column: &str) -> Option<&str> {
        self.cell(column)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    /// A finite number, `None` where the cell is empty (the service writes `null` for a price that
    /// has not formed).
    pub(super) fn number(&self, column: &str) -> Option<f64> {
        number(self.cell(column)).filter(|n| n.is_finite())
    }
}

/// A time the service writes, `2026-12-14 06:00:00`, on the Moscow clock, as the instant it names.
pub(super) fn instant(text: &str) -> Option<i64> {
    let local = parse_iso8601(&format!("{}Z", text.trim().replacen(' ', "T", 1)))?;
    Some(MOSCOW_ZONE.utc_ms(local))
}

/// One answer's page of candles: what it holds and how many rows it had, since a row with no close
/// is left out and the page is still as long as the service made it.
pub(super) struct Page {
    pub candles: Vec<Kline>,
    pub rows: usize,
}

/// The candles of a `candles` answer, oldest first as the service writes them. A row with no close
/// has not traded and is left out; an open, high or low that is missing is the close, as the
/// exchange's own charts draw it.
pub(super) fn parse_candles(body: &str, base: Timeframe) -> Result<Page, ProviderError> {
    let value = json(DataSource::Moex, body)?;
    let candles = table(&value, "candles");
    let grid = Grid::Zoned(&MOSCOW_ZONE);
    let mut parsed = Vec::with_capacity(candles.len());
    for row in candles.rows() {
        let (Some(begin), Some(close)) = (row.text("begin").and_then(instant), row.number("close"))
        else {
            continue;
        };
        parsed.push(Kline {
            open_time: begin,
            close_time: grid.next_bucket_start_ms(base, begin) - 1,
            open: row.number("open").unwrap_or(close),
            high: row.number("high").unwrap_or(close),
            low: row.number("low").unwrap_or(close),
            close,
            volume: row.number("volume").unwrap_or(0.0),
        });
    }
    Ok(Page {
        candles: parsed,
        rows: candles.len(),
    })
}
