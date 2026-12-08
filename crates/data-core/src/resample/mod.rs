//! Observations as candles. This one conversion feeds charts, scripts, alerts and replay, so a
//! series reads the same in all of them.
//!
//! - A bar is placed at the time it became known, which is its own time unless the series is
//!   published late ([`history::as_known`]).
//! - Several observations in one bar make its open, high, low and close from the first, largest,
//!   smallest and last of them. Volume is the sum of the traded amounts the data has, and 0 for
//!   data that has none.
//! - A bar with no observation does not exist: nothing is carried forward or filled.
//! - On a session calendar an intraday bar holds only what became known while the market trades
//!   ([`Grid::is_traded`]); what came before the open or after the close is in no intraday bar.
//! - Candles are only ever joined into longer ones, never split into shorter ones.

use crate::code::FieldName;
use crate::definition::{DataKind, QuoteSide, SymbolDefinition};
use crate::history;
use crate::observation::{Observation, Values};
use crate::store::{ObservationStore, Range, StoreError};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Kline, Timeframe};
use thiserror::Error;

/// The most observations first read to fill a request; more are read until it is filled.
const FIRST_READ: usize = 4_096;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ReadError {
    #[error("the series has no candles of this length")]
    Timeframe,
    #[error("the series has no field of this name")]
    Field,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Whether the series has candles of `timeframe`. Data that is single points makes candles of any
/// length; candles make only lengths that are whole multiples of their own.
pub fn serves(definition: &SymbolDefinition, timeframe: Timeframe) -> bool {
    match (definition.kind, definition.resolution) {
        (DataKind::Candles, Some(base)) => Grid::Utc.fold_base(timeframe, &[base]).is_some(),
        (DataKind::Candles, None) => false,
        _ => true,
    }
}

/// What one observation adds to a bar: `None` where it has nothing of the field asked for.
fn contribution(
    values: &Values,
    definition: &SymbolDefinition,
    field: Option<&FieldName>,
) -> Option<Kline> {
    let point = |price: f64, volume: f64| Kline {
        open_time: 0,
        close_time: 0,
        open: price,
        high: price,
        low: price,
        close: price,
        volume,
    };
    match values {
        Values::Bar {
            open,
            high,
            low,
            close,
            volume,
        } => Some(Kline {
            open_time: 0,
            close_time: 0,
            open: *open,
            high: *high,
            low: *low,
            close: *close,
            volume: volume.unwrap_or(0.0),
        }),
        Values::Trade { price, size } => Some(point(*price, size.unwrap_or(0.0))),
        Values::Tick { price } => Some(point(*price, 0.0)),
        Values::Quote { bid, ask, .. } => {
            let mid = || Some((bid.as_ref()? + ask.as_ref()?) / 2.0);
            let price = match field.map(FieldName::as_str) {
                Some("BID") => *bid,
                Some("ASK") => *ask,
                Some("MID") => mid(),
                Some("SPREAD") => Some(ask.as_ref()? - bid.as_ref()?),
                _ => match definition.quote_side {
                    QuoteSide::Bid => *bid,
                    QuoteSide::Ask => *ask,
                    QuoteSide::Mid => mid(),
                },
            };
            price.map(|price| point(price, 0.0))
        }
        Values::Fields(fields) => {
            let wanted = field.or_else(|| definition.fields.first())?;
            fields
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| point(*value, 0.0))
        }
    }
}

/// The candles of `timeframe` that `observations`, ascending by when they became known, make.
pub fn resample(
    observations: &[Observation],
    definition: &SymbolDefinition,
    field: Option<&FieldName>,
    timeframe: Timeframe,
) -> Vec<Kline> {
    let grid = definition.grid();
    let mut bars: Vec<Kline> = Vec::new();
    let mut next_open = i64::MIN;
    for observation in observations {
        let at = observation.available_ms;
        // The grid still has a bucket for a time outside the session: after the close it is the
        // last one of the session again, which would be made a second time.
        if timeframe.is_intraday() && !grid.is_traded(timeframe, at) {
            continue;
        }
        let Some(part) = contribution(&observation.values, definition, field) else {
            continue;
        };
        match bars.last_mut() {
            Some(bar) if at < next_open => bar.absorb(&part),
            _ => {
                let open_time = grid.bucket_start_ms(timeframe, at);
                next_open = grid.next_bucket_start_ms(timeframe, open_time);
                bars.push(Kline {
                    open_time,
                    close_time: next_open - 1,
                    ..part
                });
            }
        }
    }
    bars
}

/// Which candles of a series are wanted.
#[derive(Clone, Copy, Debug)]
pub struct CandleQuery<'a> {
    pub definition: &'a SymbolDefinition,
    pub field: Option<&'a FieldName>,
    pub timeframe: Timeframe,
    /// Only what was known before this time: a replay's cursor, or where older history ends.
    pub until_ms: Option<i64>,
    /// Only candles that open at this time or later.
    pub from_ms: Option<i64>,
    /// The newest this many.
    pub count: usize,
}

/// The candles `query` names, oldest first.
pub fn candles(
    store: &dyn ObservationStore,
    query: CandleQuery<'_>,
) -> Result<Vec<Kline>, ReadError> {
    let CandleQuery {
        definition,
        field,
        timeframe,
        until_ms,
        from_ms,
        count,
    } = query;
    if !definition.has_field(field) {
        return Err(ReadError::Field);
    }
    if !serves(definition, timeframe) {
        return Err(ReadError::Timeframe);
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let point_in_time = definition.availability.is_point_in_time();
    // A revision is only known to be one beside the periods published before it, so a series that
    // is published late is read from its start. Such series are small: figures, not ticks.
    let read_from = from_ms
        .filter(|_| !point_in_time)
        .map(|from| definition.grid().bucket_start_ms(timeframe, from));
    let mut newest = (!point_in_time).then(|| count.max(FIRST_READ));
    loop {
        let range = Range {
            from_ms: read_from,
            until_ms,
            newest,
        };
        let mut read = store.read(&definition.code, range)?;
        let cut_short = newest.is_some_and(|newest| read.len() >= newest);
        if point_in_time {
            read = history::as_known(read);
        }
        let mut bars = resample(&read, definition, field, timeframe);
        // The oldest bar of a read that was cut short may be missing observations.
        if cut_short && !bars.is_empty() {
            bars.remove(0);
        }
        if let Some(from) = from_ms {
            bars.retain(|bar| bar.open_time >= from);
        }
        if bars.len() >= count || !cut_short {
            bars.drain(..bars.len().saturating_sub(count));
            return Ok(bars);
        }
        newest = newest.map(|newest| newest.saturating_mul(4));
    }
}

/// The newest value of a series and when it became known, as of `until_ms`.
pub fn latest_value(
    store: &dyn ObservationStore,
    definition: &SymbolDefinition,
    field: Option<&FieldName>,
    until_ms: Option<i64>,
) -> Result<Option<(i64, f64)>, ReadError> {
    if !definition.has_field(field) {
        return Err(ReadError::Field);
    }
    let point_in_time = definition.availability.is_point_in_time();
    let mut newest = (!point_in_time).then_some(1);
    loop {
        let range = Range {
            from_ms: None,
            until_ms,
            newest,
        };
        let mut read = store.read(&definition.code, range)?;
        let cut_short = newest.is_some_and(|newest| read.len() >= newest);
        if point_in_time {
            read = history::as_known(read);
        }
        let found = read.iter().rev().find_map(|observation| {
            contribution(&observation.values, definition, field)
                .map(|part| (observation.available_ms, part.close))
        });
        if found.is_some() || !cut_short {
            return Ok(found);
        }
        // The newest observations have nothing of this field: look further back.
        newest = newest.map(|newest| newest.saturating_mul(16));
    }
}

#[cfg(test)]
mod tests;
