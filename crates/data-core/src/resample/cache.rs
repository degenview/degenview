//! The newest candles of the series read lately, so that a series that grows is not read again
//! from the observations behind them: only what is new is folded in, and a correction folds again
//! from the bar it is in.

use super::{CandleQuery, Folded, ReadError};
use crate::code::FieldName;
use crate::definition::SymbolDefinition;
use crate::store::ObservationStore;
use degenview_market_core::{Kline, Timeframe};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The most readings kept: more than the charts and scripts a person has open on their own data.
const KEPT: usize = 64;

struct Held {
    /// As it was when the series was read: any edit of it reads the series again.
    definition: SymbolDefinition,
    field: Option<FieldName>,
    timeframe: Timeframe,
    /// The most bars asked for.
    count: usize,
    revision: u64,
    folded: Folded,
}

impl Held {
    fn is_of(&self, query: &CandleQuery<'_>) -> bool {
        self.timeframe == query.timeframe
            && self.field.as_ref() == query.field
            && self.definition == *query.definition
    }
}

/// [`super::candles`] that remembers what it read. It answers the same as that does.
#[derive(Default)]
pub struct CandleCache {
    /// The most recently used last.
    held: Mutex<Vec<Held>>,
}

impl CandleCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn held(&self) -> MutexGuard<'_, Vec<Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn candles(
        &self,
        store: &dyn ObservationStore,
        query: CandleQuery<'_>,
    ) -> Result<Vec<Kline>, ReadError> {
        query.check()?;
        // A range that starts somewhere is a page of the past, which is read as it is.
        if query.from_ms.is_some() || query.count == 0 {
            return super::candles(store, query);
        }
        let code = &query.definition.code;
        // Asked before reading: a write during the read is then seen again next time.
        let revision = store.revision(code)?;
        let taken = {
            let mut held = self.held();
            let at = held.iter().position(|held| held.is_of(&query));
            // A reading that ends before what is held (a replay's cursor) leaves that as it is.
            if let Some(at) = at
                && query
                    .until_ms
                    .is_some_and(|until| until < held[at].folded.after_ms)
            {
                drop(held);
                return super::candles(store, query);
            }
            at.map(|at| held.remove(at))
        };
        let count = taken
            .as_ref()
            .map_or(query.count, |held| held.count.max(query.count));
        let wider = CandleQuery { count, ..query };
        // Enough bars for this request, or all the series has.
        let serves = |folded: &Folded| folded.whole || folded.bars.len() >= query.count;
        let mut folded = None;
        if let Some(mut held) = taken
            && held.revision <= revision
            && serves(&held.folded)
        {
            let changed = if held.revision < revision {
                store
                    .changed_since(code, held.revision)?
                    .map(|change| change.from_ms)
            } else {
                None
            };
            // What was removed may leave too few: then older ones are read.
            if held.folded.bring_up(store, &wider, changed)? && serves(&held.folded) {
                folded = Some(held.folded);
            }
        }
        let folded = match folded {
            Some(folded) => folded,
            None => Folded::read(store, wider)?,
        };
        let from = folded.bars.len().saturating_sub(query.count);
        let answer = folded.bars[from..].to_vec();
        let mut held = self.held();
        held.retain(|held| !held.is_of(&query));
        if held.len() >= KEPT {
            held.remove(0);
        }
        held.push(Held {
            definition: query.definition.clone(),
            field: query.field.cloned(),
            timeframe: query.timeframe,
            count,
            revision,
            folded,
        });
        Ok(answer)
    }
}
