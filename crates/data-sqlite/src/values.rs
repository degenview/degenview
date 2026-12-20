//! An observation's values as columns: a kind and up to five numbers, which stay plain `REAL`s a
//! person can query. Named fields are JSON, since their number is the series' own.

use degenview_data_core::{FieldName, Values};
use rusqlite::Row;
use rusqlite::types::Type;

const BAR: i64 = 1;
const TRADE: i64 = 2;
const TICK: i64 = 3;
const QUOTE: i64 = 4;
const FIELDS: i64 = 5;

pub(crate) struct Columns {
    pub kind: i64,
    pub numbers: [Option<f64>; 5],
    pub fields: Option<String>,
}

impl Columns {
    pub fn of(values: &Values) -> Self {
        let plain = |kind, numbers| Self {
            kind,
            numbers,
            fields: None,
        };
        match values {
            Values::Bar {
                open,
                high,
                low,
                close,
                volume,
            } => plain(
                BAR,
                [Some(*open), Some(*high), Some(*low), Some(*close), *volume],
            ),
            Values::Trade { price, size } => plain(TRADE, [Some(*price), None, None, None, *size]),
            Values::Tick { price } => plain(TICK, [Some(*price), None, None, None, None]),
            Values::Quote {
                bid,
                ask,
                bid_size,
                ask_size,
            } => plain(QUOTE, [*bid, *ask, *bid_size, *ask_size, None]),
            Values::Fields(fields) => {
                let pairs: Vec<(&str, f64)> = fields
                    .iter()
                    .map(|(name, value)| (name.as_str(), *value))
                    .collect();
                Self {
                    kind: FIELDS,
                    numbers: [None; 5],
                    fields: serde_json::to_string(&pairs).ok(),
                }
            }
        }
    }
}

/// The values in the columns `kind, a, b, c, d, e, fields` that start at `first`.
pub(crate) fn read(row: &Row<'_>, first: usize) -> rusqlite::Result<Values> {
    let kind: i64 = row.get(first)?;
    let required = |offset: usize| row.get::<_, f64>(first + offset);
    let optional = |offset: usize| row.get::<_, Option<f64>>(first + offset);
    let damaged = |message: &str| {
        rusqlite::Error::FromSqlConversionFailure(first, Type::Text, message.into())
    };
    Ok(match kind {
        BAR => Values::Bar {
            open: required(1)?,
            high: required(2)?,
            low: required(3)?,
            close: required(4)?,
            volume: optional(5)?,
        },
        TRADE => Values::Trade {
            price: required(1)?,
            size: optional(5)?,
        },
        TICK => Values::Tick {
            price: required(1)?,
        },
        QUOTE => Values::Quote {
            bid: optional(1)?,
            ask: optional(2)?,
            bid_size: optional(3)?,
            ask_size: optional(4)?,
        },
        FIELDS => {
            let text: String = row.get(first + 6)?;
            let pairs: Vec<(String, f64)> =
                serde_json::from_str(&text).map_err(|_| damaged("unreadable fields"))?;
            Values::Fields(
                pairs
                    .into_iter()
                    .map(|(name, value)| {
                        FieldName::parse(&name)
                            .map(|name| (name, value))
                            .map_err(|_| damaged("unreadable field name"))
                    })
                    .collect::<rusqlite::Result<_>>()?,
            )
        }
        _ => return Err(damaged("unknown kind of observation")),
    })
}
