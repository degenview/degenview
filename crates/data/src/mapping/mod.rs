//! Which parts of a record are which, and a record as an observation. A mapping only names parts
//! and says how to read them: there is nothing in it to run.

use crate::decode::{Cell, Record};
use crate::time::{TimeError, TimeFormat, TimeReader};
use degenview_data_core::{
    Availability, DataKind, FieldName, Observation, ObservationError, SymbolDefinition, Values,
};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The parts of a record that are the values, by the kind of data.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ValueColumns {
    Candles {
        open: String,
        high: String,
        low: String,
        close: String,
        #[serde(default)]
        volume: Option<String>,
    },
    Trades {
        price: String,
        #[serde(default)]
        size: Option<String>,
    },
    Ticks {
        price: String,
    },
    Quotes {
        #[serde(default)]
        bid: Option<String>,
        #[serde(default)]
        ask: Option<String>,
        #[serde(default)]
        bid_size: Option<String>,
        #[serde(default)]
        ask_size: Option<String>,
    },
    Values {
        fields: Vec<(FieldName, String)>,
    },
}

impl ValueColumns {
    pub fn kind(&self) -> DataKind {
        match self {
            Self::Candles { .. } => DataKind::Candles,
            Self::Trades { .. } => DataKind::Trades,
            Self::Ticks { .. } => DataKind::Ticks,
            Self::Quotes { .. } => DataKind::Quotes,
            Self::Values { .. } => DataKind::Values,
        }
    }
}

fn utc() -> String {
    "UTC".to_owned()
}

fn one() -> f64 {
    1.0
}

/// How records become observations.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Mapping {
    /// The part that holds each observation's time.
    pub time: String,
    #[serde(default)]
    pub time_format: TimeFormat,
    /// The zone of times written without an offset.
    #[serde(default = "utc")]
    pub time_zone: String,
    /// The time is when a candle closed, not when it opened.
    #[serde(default)]
    pub time_is_close: bool,
    /// The part that holds when a value was published, in the same format as `time`.
    #[serde(default)]
    pub published: Option<String>,
    /// The part that says which series a record is of, for data that holds several.
    #[serde(default)]
    pub symbol: Option<String>,
    /// The part that tells observations of one time apart: a trade id or a sequence number.
    #[serde(default)]
    pub key: Option<String>,
    pub values: ValueColumns,
    /// Numbers are written `1.234,5`.
    #[serde(default)]
    pub decimal_comma: bool,
    /// What prices and values are multiplied by, for data in cents or basis points. Amounts are
    /// taken as written.
    #[serde(default = "one")]
    pub scale: f64,
}

impl Mapping {
    /// The mapping of a source that reads nothing: what a push source is sent is already in the
    /// shape of its series.
    pub fn unused() -> Self {
        Self::new(String::new(), ValueColumns::Values { fields: Vec::new() })
    }

    /// A mapping of `values` with the time in `time`, and nothing else said.
    pub fn new(time: impl Into<String>, values: ValueColumns) -> Self {
        Self {
            time: time.into(),
            time_format: TimeFormat::default(),
            time_zone: utc(),
            time_is_close: false,
            published: None,
            symbol: None,
            key: None,
            values,
            decimal_comma: false,
            scale: one(),
        }
    }
}

/// Why a mapping cannot be used for a series.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum MappingError {
    #[error("the columns are mapped for a different kind of data than the series holds")]
    Kind,
    #[error(transparent)]
    Time(#[from] TimeError),
    #[error("the series is published late: say which column has the publication time")]
    NoPublicationColumn,
    #[error("closing times need the length of one candle")]
    NoResolution,
    #[error("the series has no field {0}")]
    UnknownField(FieldName),
    #[error("the scale must be a number other than zero")]
    Scale,
}

/// Why one record was refused.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum RowError {
    #[error("the line could not be read")]
    Unreadable,
    #[error("{column}: {error}")]
    Time { column: String, error: TimeError },
    #[error("{column} is missing")]
    Missing { column: String },
    #[error("{column} is not a number")]
    NotANumber { column: String },
    #[error(transparent)]
    Invalid(#[from] ObservationError),
}

/// A mapping checked against a series and ready to read records.
#[derive(Clone, Debug)]
pub struct Converter {
    mapping: Mapping,
    time: TimeReader,
    kind: DataKind,
    availability: Availability,
    /// The length of a candle and the grid it opens on, where times are closes.
    closes: Option<(Timeframe, Grid)>,
}

/// What is written where there is no value.
fn is_blank(text: &str) -> bool {
    matches!(
        text.to_ascii_lowercase().as_str(),
        "" | "." | "-" | "na" | "n/a" | "nan" | "null" | "none"
    )
}

/// Whether `text` is digits grouped in threes by `separator`, `1,234,567`.
fn is_grouped(text: &str, separator: char) -> bool {
    let digits = text.trim_start_matches(['-', '+']);
    let mut groups = digits.split(separator);
    let first = groups.next().unwrap_or_default();
    let all_digits = |group: &str| group.bytes().all(|byte| byte.is_ascii_digit());
    (1..=3).contains(&first.len())
        && all_digits(first)
        && groups.all(|group| group.len() == 3 && all_digits(group))
}

/// `text` as a number. Thousands separators are taken only where they group in threes, so that a
/// decimal comma read with the wrong setting is refused and not read a thousand times too large.
pub(crate) fn number(text: &str, decimal_comma: bool) -> Option<f64> {
    let (decimal, thousands) = if decimal_comma {
        (',', '.')
    } else {
        ('.', ',')
    };
    let (whole, fraction) = match text.split_once(decimal) {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let whole = if whole.contains(thousands) {
        if !is_grouped(whole, thousands) {
            return None;
        }
        whole.replace(thousands, "")
    } else {
        whole.to_owned()
    };
    let parsed = match fraction {
        Some(fraction) => format!("{whole}.{fraction}").parse::<f64>(),
        None => whole.parse::<f64>(),
    };
    parsed.ok().filter(|value| value.is_finite())
}

impl Converter {
    pub fn new(definition: &SymbolDefinition, mapping: &Mapping) -> Result<Self, MappingError> {
        let kind = mapping.values.kind();
        if kind != definition.kind {
            return Err(MappingError::Kind);
        }
        if definition.availability == Availability::Published && mapping.published.is_none() {
            return Err(MappingError::NoPublicationColumn);
        }
        let closes = match (mapping.time_is_close, definition.resolution) {
            (true, Some(length)) => Some((length, definition.grid())),
            (true, None) => return Err(MappingError::NoResolution),
            (false, _) => None,
        };
        if let ValueColumns::Values { fields } = &mapping.values
            && let Some((field, _)) = fields
                .iter()
                .find(|(field, _)| !definition.fields.contains(field))
        {
            return Err(MappingError::UnknownField(field.clone()));
        }
        if !mapping.scale.is_finite() || mapping.scale == 0.0 {
            return Err(MappingError::Scale);
        }
        Ok(Self {
            time: TimeReader::new(mapping.time_format.clone(), &mapping.time_zone)?,
            kind,
            availability: definition.availability,
            closes,
            mapping: mapping.clone(),
        })
    }

    fn time(&self, record: &Record<'_>, column: &str) -> Result<i64, RowError> {
        let read = match record.get(column) {
            Some(Cell::Text(text)) => self.time.read(text),
            Some(Cell::Number(number)) => self.time.read(&number.to_string()),
            None => Err(TimeError::Missing),
        };
        read.map_err(|error| RowError::Time {
            column: column.to_owned(),
            error,
        })
    }

    fn optional(
        &self,
        record: &Record<'_>,
        column: Option<&String>,
    ) -> Result<Option<f64>, RowError> {
        let Some(column) = column else {
            return Ok(None);
        };
        let bad = || RowError::NotANumber {
            column: column.clone(),
        };
        match record.get(column) {
            None => Ok(None),
            Some(Cell::Number(value)) => value.as_f64().map(Some).ok_or_else(bad),
            Some(Cell::Text(text)) => {
                let text = text.trim();
                if is_blank(text) {
                    return Ok(None);
                }
                number(text, self.mapping.decimal_comma)
                    .map(Some)
                    .ok_or_else(bad)
            }
        }
    }

    fn required(&self, record: &Record<'_>, column: &String) -> Result<f64, RowError> {
        self.optional(record, Some(column))?
            .ok_or_else(|| RowError::Missing {
                column: column.clone(),
            })
    }

    fn values(&self, record: &Record<'_>) -> Result<Values, RowError> {
        let scale = self.mapping.scale;
        let price = |column| Ok::<_, RowError>(self.required(record, column)? * scale);
        let side = |column: &Option<String>| {
            Ok::<_, RowError>(
                self.optional(record, column.as_ref())?
                    .map(|value| value * scale),
            )
        };
        let amount = |column: &Option<String>| self.optional(record, column.as_ref());
        Ok(match &self.mapping.values {
            ValueColumns::Candles {
                open,
                high,
                low,
                close,
                volume,
            } => Values::Bar {
                open: price(open)?,
                // A negative scale turns the range over.
                high: price(if scale < 0.0 { low } else { high })?,
                low: price(if scale < 0.0 { high } else { low })?,
                close: price(close)?,
                volume: amount(volume)?,
            },
            ValueColumns::Trades { price: at, size } => Values::Trade {
                price: price(at)?,
                size: amount(size)?,
            },
            ValueColumns::Ticks { price: at } => Values::Tick { price: price(at)? },
            ValueColumns::Quotes {
                bid,
                ask,
                bid_size,
                ask_size,
            } => Values::Quote {
                bid: side(bid)?,
                ask: side(ask)?,
                bid_size: amount(bid_size)?,
                ask_size: amount(ask_size)?,
            },
            ValueColumns::Values { fields } => {
                let mut present = Vec::with_capacity(fields.len());
                for (field, column) in fields {
                    if let Some(value) = self.optional(record, Some(column))? {
                        present.push((field.clone(), value * scale));
                    }
                }
                Values::Fields(present)
            }
        })
    }

    /// Whether `record` is a candle with no bar in it: open, high, low and close are all there and
    /// all written blank (an empty cell, `NaN`, `-`). Feeds send such a row as a marker (dxFeed ends
    /// each snapshot with one), so it is a gap and not a row that could not be read. A column the
    /// record does not have is not blank but wrongly named, which [`Self::observation`] reports,
    /// and a single price written blank stays refused: it is more likely a mistake than a marker.
    pub fn holds_nothing(&self, record: &Record<'_>) -> bool {
        let ValueColumns::Candles {
            open,
            high,
            low,
            close,
            ..
        } = &self.mapping.values
        else {
            return false;
        };
        [open, high, low, close].iter().all(
            |column| matches!(record.get(column), Some(Cell::Text(text)) if is_blank(text.trim())),
        )
    }

    /// The series a record names, when the data holds several.
    pub fn symbol_of(&self, record: &Record<'_>) -> Option<String> {
        match record.get(self.mapping.symbol.as_deref()?)? {
            Cell::Text(text) => Some(text.trim().to_owned()),
            Cell::Number(number) => Some(number.to_string()),
        }
    }

    /// `record` as an observation that arrived at `ingested_ms`.
    pub fn observation(
        &self,
        record: &Record<'_>,
        ingested_ms: i64,
    ) -> Result<Observation, RowError> {
        if matches!(record, Record::Broken) {
            return Err(RowError::Unreadable);
        }
        let mut event_ms = self.time(record, &self.mapping.time)?;
        if let Some((length, grid)) = self.closes {
            // A closing time may be written as the next opening or as its last millisecond.
            let close_ms = (event_ms + 999).div_euclid(1_000) * 1_000;
            // A day is not always as long, and a month never: those open where the calendar says.
            // So does an intraday candle the session cuts short, as a stock's last hour from 15:30
            // or a future's last 4 hours before the 17:00 break: counted back its full length it
            // would open in the bucket before. One that closes inside a bucket is not cut by the
            // grid (hours kept on the half hour, on the UTC grid) and keeps its own minute.
            let start = grid.bucket_start_ms(length, close_ms - 1);
            event_ms = if length.is_intraday() {
                let nominal = close_ms - length.nominal_ms();
                // A stock's last bucket ends at the close. A future's runs on into the hourly
                // break, where nothing trades.
                let ends_its_bucket = close_ms >= grid.next_bucket_start_ms(length, close_ms - 1)
                    || (grid.is_forex_day() && !grid.trades_at(close_ms));
                if ends_its_bucket {
                    start.max(nominal)
                } else {
                    nominal
                }
            } else {
                start
            };
        }
        let available_ms = match (self.availability, &self.mapping.published) {
            (Availability::Published, Some(column)) => self.time(record, column)?,
            (Availability::Lag { ms }, _) => event_ms.saturating_add(ms),
            _ => event_ms,
        };
        let values = self.values(record)?;
        values.check(self.kind)?;
        let key = self
            .mapping
            .key
            .as_deref()
            .and_then(|column| record.get(column))
            .map_or_else(String::new, |cell| match cell {
                Cell::Text(text) => text.trim().chars().take(64).collect(),
                Cell::Number(number) => number.to_string(),
            });
        Ok(Observation {
            event_ms,
            available_ms,
            ingested_ms,
            key,
            values,
        })
    }
}

#[cfg(test)]
mod tests;
