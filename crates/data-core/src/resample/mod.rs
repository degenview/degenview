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
use crate::observation::{Observation, Scanned, Values};
use crate::store::{ObservationStore, Range, StoreError};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Kline, Timeframe};
use thiserror::Error;

/// The newest observations looked at for a series' value before the whole series is.
const NEWEST_LOOKED_AT: usize = 16;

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

/// Observations folded into bars as they come, ascending by when they became known.
struct Fold<'a> {
    definition: &'a SymbolDefinition,
    field: Option<&'a FieldName>,
    timeframe: Timeframe,
    grid: Grid,
    bars: Vec<Kline>,
    /// Where the last bar ends.
    next_open: i64,
    /// At most about twice this many bars are held; the oldest are let go.
    keep: usize,
    /// Whether bars were let go.
    dropped: bool,
}

impl<'a> Fold<'a> {
    /// Goes on from `bars`.
    fn onto(
        bars: Vec<Kline>,
        definition: &'a SymbolDefinition,
        field: Option<&'a FieldName>,
        timeframe: Timeframe,
        keep: usize,
    ) -> Self {
        let next_open = bars.last().map_or(i64::MIN, |bar| bar.close_time + 1);
        Self {
            definition,
            field,
            timeframe,
            grid: definition.grid(),
            bars,
            next_open,
            keep,
            dropped: false,
        }
    }

    fn push(&mut self, available_ms: i64, values: &Values) {
        // The grid still has a bucket for a time outside the session: after the close it is the
        // last one of the session again, which would be made a second time.
        if self.timeframe.is_intraday() && !self.grid.is_traded(self.timeframe, available_ms) {
            return;
        }
        let Some(part) = contribution(values, self.definition, self.field) else {
            return;
        };
        match self.bars.last_mut() {
            Some(bar) if available_ms < self.next_open => bar.absorb(&part),
            _ => {
                let open_time = self.grid.bucket_start_ms(self.timeframe, available_ms);
                self.next_open = self.grid.next_bucket_start_ms(self.timeframe, open_time);
                self.bars.push(Kline {
                    open_time,
                    close_time: self.next_open - 1,
                    ..part
                });
                if self.bars.len() >= self.keep.saturating_mul(2) {
                    self.trim();
                }
            }
        }
    }

    fn trim(&mut self) {
        let over = self.bars.len().saturating_sub(self.keep);
        if over > 0 {
            self.bars.drain(..over);
            self.dropped = true;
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
    let mut fold = Fold::onto(Vec::new(), definition, field, timeframe, usize::MAX);
    for observation in observations {
        fold.push(observation.available_ms, &observation.values);
    }
    fold.bars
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

impl<'a> CandleQuery<'a> {
    fn check(&self) -> Result<(), ReadError> {
        if !self.definition.has_field(self.field) {
            return Err(ReadError::Field);
        }
        if !serves(self.definition, self.timeframe) {
            return Err(ReadError::Timeframe);
        }
        Ok(())
    }
}

/// The candles `query` names, oldest first. The series is read once, in memory that grows with the
/// candles asked for and not with the observations behind them.
pub fn candles(
    store: &dyn ObservationStore,
    query: CandleQuery<'_>,
) -> Result<Vec<Kline>, ReadError> {
    query.check()?;
    if query.count == 0 {
        return Ok(Vec::new());
    }
    Ok(Folded::read(store, query)?.bars)
}

/// A series folded into bars up to some moment, from where folding can go on.
struct Folded {
    bars: Vec<Kline>,
    /// Everything folded became known before this.
    after_ms: i64,
    /// The newest period read, for a series that is published late.
    period_ms: i64,
    /// Whether the bars reach back to the first observation.
    whole: bool,
}

/// More bars than this are not looked for one at a time: the series is read from its start.
const BARS_SOUGHT: usize = 20_000;

/// Where the newest `bars` bars before `end_ms` start, by looking up the newest observation before
/// each bar in turn; and whether there is nothing older.
fn reach_back(
    store: &dyn ObservationStore,
    query: &CandleQuery<'_>,
    floor_ms: Option<i64>,
    end_ms: Option<i64>,
    bars: usize,
) -> Result<(Option<i64>, bool), StoreError> {
    if bars > BARS_SOUGHT {
        return Ok((floor_ms, true));
    }
    let grid = query.definition.grid();
    let mut start_ms = end_ms;
    for _ in 0..bars {
        let range = Range {
            from_ms: floor_ms,
            until_ms: start_ms,
            newest: Some(1),
        };
        let Some(last) = store.read(&query.definition.code, range)?.pop() else {
            return Ok((floor_ms, true));
        };
        let known = last.available_ms;
        start_ms = Some(grid.bucket_start_ms(query.timeframe, known).min(known));
    }
    Ok((start_ms.max(floor_ms), false))
}

/// `older` followed by `newer`; a bar cut between them is joined.
fn join(mut older: Vec<Kline>, newer: Vec<Kline>) -> Vec<Kline> {
    let mut newer = newer.into_iter();
    for bar in newer.by_ref() {
        match older.last_mut() {
            Some(last) if last.open_time == bar.open_time => last.absorb(&bar),
            _ => {
                older.push(bar);
                break;
            }
        }
    }
    older.extend(newer);
    older
}

impl Folded {
    fn read(store: &dyn ObservationStore, query: CandleQuery<'_>) -> Result<Self, StoreError> {
        let mut folded = Self {
            bars: Vec::new(),
            after_ms: i64::MIN,
            period_ms: i64::MIN,
            whole: false,
        };
        if query.definition.availability.is_point_in_time() {
            // A revision is only known to be one beside the periods published before it, so a
            // series that is published late is read from its start.
            let dropped = folded.fold(store, &query, None, query.until_ms)?;
            folded.whole = !dropped;
        } else {
            folded.read_newest(store, &query)?;
        }
        if let Some(from) = query.from_ms {
            folded.bars.retain(|bar| bar.open_time >= from);
        }
        folded.trim(query.count);
        Ok(folded)
    }

    /// Reads only as far back as the bars asked for. Observations without the field asked for
    /// make no bar, so it may take more than one reach.
    fn read_newest(
        &mut self,
        store: &dyn ObservationStore,
        query: &CandleQuery<'_>,
    ) -> Result<(), StoreError> {
        let floor_ms = query.from_ms.map(|from| {
            query
                .definition
                .grid()
                .bucket_start_ms(query.timeframe, from)
        });
        let mut end_ms = query.until_ms;
        loop {
            let wanted = query.count - self.bars.len();
            let (start_ms, reached) = reach_back(store, query, floor_ms, end_ms, wanted)?;
            let mut part = Fold::onto(
                Vec::new(),
                query.definition,
                query.field,
                query.timeframe,
                wanted.saturating_add(1),
            );
            let mut after_ms = i64::MIN;
            store.scan(&query.definition.code, start_ms, end_ms, &mut |seen| {
                after_ms = after_ms.max(seen.available_ms.saturating_add(1));
                part.push(seen.available_ms, &seen.values);
            })?;
            // Only the first reach holds the newest observations.
            if end_ms == query.until_ms {
                self.after_ms = after_ms;
            }
            let dropped = part.dropped;
            self.bars = join(part.bars, std::mem::take(&mut self.bars));
            self.whole = reached && floor_ms.is_none() && !dropped;
            if reached || dropped || self.bars.len() >= query.count || start_ms == end_ms {
                return Ok(());
            }
            end_ms = start_ms;
        }
    }

    /// Folds what became known in `[from_ms, until_ms)` onto the bars held, and says whether old
    /// bars were let go.
    fn fold(
        &mut self,
        store: &dyn ObservationStore,
        query: &CandleQuery<'_>,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
    ) -> Result<bool, StoreError> {
        let bars = std::mem::take(&mut self.bars);
        let mut fold = Fold::onto(
            bars,
            query.definition,
            query.field,
            query.timeframe,
            query.count,
        );
        let mut after_ms = self.after_ms;
        let point_in_time = query.definition.availability.is_point_in_time();
        let mut known = history::AsKnown::<Scanned>::after(self.period_ms);
        store.scan(&query.definition.code, from_ms, until_ms, &mut |seen| {
            after_ms = after_ms.max(seen.available_ms.saturating_add(1));
            let read = if point_in_time {
                known.take(seen)
            } else {
                Some(seen)
            };
            if let Some(read) = read {
                fold.push(read.available_ms, &read.values);
            }
        })?;
        if let Some(read) = known.finish() {
            fold.push(read.available_ms, &read.values);
        }
        self.after_ms = after_ms;
        self.period_ms = known.period_ms();
        let dropped = fold.dropped;
        self.bars = fold.bars;
        Ok(dropped)
    }

    fn trim(&mut self, count: usize) {
        let over = self.bars.len().saturating_sub(count);
        if over > 0 {
            self.bars.drain(..over);
            self.whole = false;
        }
    }

    /// Brings the bars up to `query`, after the changes from `changed_ms` on, reading only what
    /// they do not already hold. `false` where that cannot be done and the series is read again.
    fn bring_up(
        &mut self,
        store: &dyn ObservationStore,
        query: &CandleQuery<'_>,
        changed_ms: Option<i64>,
    ) -> Result<bool, StoreError> {
        let mut from_ms = self.after_ms;
        if let Some(changed) = changed_ms.filter(|changed| *changed < self.after_ms) {
            // Something already folded was rewritten: fold again from the bar it is in.
            if query.definition.availability.is_point_in_time() || changed == i64::MIN {
                return Ok(false);
            }
            let start = query
                .definition
                .grid()
                .bucket_start_ms(query.timeframe, changed);
            let oldest = self.bars.first().map(|bar| bar.open_time);
            if start > changed || oldest.is_none_or(|oldest| start <= oldest) {
                return Ok(false);
            }
            self.bars.retain(|bar| bar.open_time < start);
            from_ms = start;
        }
        let from_ms = (from_ms > i64::MIN).then_some(from_ms);
        if self.fold(store, query, from_ms, query.until_ms)? {
            self.whole = false;
        }
        self.trim(query.count);
        Ok(true)
    }
}

mod cache;

pub use cache::CandleCache;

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
    let value = |available_ms: i64, values: &Values| {
        contribution(values, definition, field).map(|part| (available_ms, part.close))
    };
    let point_in_time = definition.availability.is_point_in_time();
    if !point_in_time {
        // Nearly always among the newest few.
        let range = Range {
            from_ms: None,
            until_ms,
            newest: Some(NEWEST_LOOKED_AT),
        };
        let read = store.read(&definition.code, range)?;
        let found = read
            .iter()
            .rev()
            .find_map(|o| value(o.available_ms, &o.values));
        if found.is_some() || read.len() < NEWEST_LOOKED_AT {
            return Ok(found);
        }
    }
    let mut found = None;
    let mut known = history::AsKnown::<Scanned>::default();
    store.scan(&definition.code, None, until_ms, &mut |seen| {
        let read = if point_in_time {
            known.take(seen)
        } else {
            Some(seen)
        };
        if let Some(read) = read {
            found = value(read.available_ms, &read.values).or(found);
        }
    })?;
    if let Some(read) = known.finish() {
        found = value(read.available_ms, &read.values).or(found);
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
