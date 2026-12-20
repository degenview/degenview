//! One observation: what was seen, the time it describes, when it became known and when it
//! arrived. Nothing is filled in: a value the data does not have is absent.

use crate::code::FieldName;
use crate::definition::DataKind;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// What was observed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Values {
    Bar {
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: Option<f64>,
    },
    Trade {
        price: f64,
        size: Option<f64>,
    },
    Tick {
        price: f64,
    },
    Quote {
        bid: Option<f64>,
        ask: Option<f64>,
        bid_size: Option<f64>,
        ask_size: Option<f64>,
    },
    Fields(Vec<(FieldName, f64)>),
}

/// An observation as [`crate::ObservationStore::scan`] shows it: without the key, which only tells
/// two observations of one moment apart in storage.
#[derive(Clone, Debug, PartialEq)]
pub struct Scanned {
    pub event_ms: i64,
    pub available_ms: i64,
    pub ingested_ms: i64,
    pub values: Values,
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ObservationError {
    #[error("the series holds a different kind of data")]
    WrongKind,
    #[error("a value is not a finite number")]
    NotFinite,
    #[error("the high is below the open or close, or the low above them")]
    ImpossibleRange,
    #[error("a volume or size cannot be negative")]
    NegativeAmount,
    #[error("there is no value")]
    Empty,
}

impl Values {
    pub fn kind(&self) -> DataKind {
        match self {
            Self::Bar { .. } => DataKind::Candles,
            Self::Trade { .. } => DataKind::Trades,
            Self::Tick { .. } => DataKind::Ticks,
            Self::Quote { .. } => DataKind::Quotes,
            Self::Fields(_) => DataKind::Values,
        }
    }

    /// Whether the values can belong to a series of `kind`. A faulty observation is refused, never
    /// repaired: widening a range or zeroing an amount would show a market that did not exist.
    pub fn check(&self, kind: DataKind) -> Result<(), ObservationError> {
        if self.kind() != kind {
            return Err(ObservationError::WrongKind);
        }
        let finite = |numbers: &[Option<f64>]| {
            numbers
                .iter()
                .flatten()
                .all(|number| number.is_finite())
                .then_some(())
                .ok_or(ObservationError::NotFinite)
        };
        let amounts = |amounts: &[Option<f64>]| {
            finite(amounts)?;
            amounts
                .iter()
                .flatten()
                .all(|amount| *amount >= 0.0)
                .then_some(())
                .ok_or(ObservationError::NegativeAmount)
        };
        match self {
            Self::Bar {
                open,
                high,
                low,
                close,
                volume,
            } => {
                finite(&[Some(*open), Some(*high), Some(*low), Some(*close)])?;
                amounts(&[*volume])?;
                if *high < open.max(*close) || *low > open.min(*close) {
                    return Err(ObservationError::ImpossibleRange);
                }
                Ok(())
            }
            Self::Trade { price, size } => {
                finite(&[Some(*price)])?;
                amounts(&[*size])
            }
            Self::Tick { price } => finite(&[Some(*price)]),
            Self::Quote {
                bid,
                ask,
                bid_size,
                ask_size,
            } => {
                if bid.is_none() && ask.is_none() {
                    return Err(ObservationError::Empty);
                }
                finite(&[*bid, *ask])?;
                amounts(&[*bid_size, *ask_size])
            }
            Self::Fields(fields) => {
                if fields.is_empty() {
                    return Err(ObservationError::Empty);
                }
                fields
                    .iter()
                    .all(|(_, value)| value.is_finite())
                    .then_some(())
                    .ok_or(ObservationError::NotFinite)
            }
        }
    }
}

/// One observation of a series. Times are milliseconds since the Unix epoch, negative before it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Observation {
    /// The time the values describe: a candle's open, a trade's execution, a figure's period.
    pub event_ms: i64,
    /// When they became known. Equal to `event_ms` where the data says nothing else.
    pub available_ms: i64,
    /// When they reached this computer.
    pub ingested_ms: i64,
    /// Tells apart observations of one time: a trade id or sequence number. Empty where a time
    /// holds one observation, so that sending it again corrects it.
    pub key: String,
    pub values: Values,
}

impl Observation {
    /// An observation known at the time it describes.
    pub fn at(event_ms: i64, values: Values) -> Self {
        Self {
            event_ms,
            available_ms: event_ms,
            ingested_ms: event_ms,
            key: String::new(),
            values,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(open: f64, high: f64, low: f64, close: f64) -> Values {
        Values::Bar {
            open,
            high,
            low,
            close,
            volume: None,
        }
    }

    #[test]
    fn faulty_values_are_refused_not_repaired() {
        let check = |values: Values| values.check(values.kind());
        assert_eq!(check(bar(1.0, 2.0, 0.5, 1.5)), Ok(()));
        assert_eq!(
            check(bar(1.0, 1.2, 0.5, 1.5)),
            Err(ObservationError::ImpossibleRange)
        );
        assert_eq!(
            check(Values::Tick { price: f64::NAN }),
            Err(ObservationError::NotFinite)
        );
        assert_eq!(
            check(Values::Trade {
                price: 1.0,
                size: Some(-1.0)
            }),
            Err(ObservationError::NegativeAmount)
        );
        assert_eq!(
            check(Values::Fields(Vec::new())),
            Err(ObservationError::Empty)
        );
        assert_eq!(
            Values::Tick { price: 1.0 }.check(DataKind::Trades),
            Err(ObservationError::WrongKind)
        );
    }

    #[test]
    fn negative_prices_and_values_are_real() {
        assert_eq!(Values::Tick { price: -37.6 }.check(DataKind::Ticks), Ok(()));
    }
}
