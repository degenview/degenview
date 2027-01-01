//! Which price a market's change is measured from: the exchange's own figure, or the previous
//! daily close, which is looked up once a day (Settings ▸ Appearance).

use super::Config;
use crate::model::watchlist::daily_change::{DailyChange, day_of};
use crate::model::watchlist::quote::WatchlistQuote;
use degenview_market_core::DataSource;
use std::collections::{HashMap, HashSet};

/// How long a look-up of a market's previous close may run before it is asked for again.
pub(super) const REFERENCE_CLAIM_MS: i64 = 120_000;

/// The day of `source`'s own grid at `now`; `None` where the choice does not reach the source.
fn day(source: DataSource, now: i64) -> Option<i64> {
    DailyChange::day_grid(source).map(|grid| day_of(grid, now))
}

/// The price a market's change is measured from, for one day of its source's grid.
#[derive(Clone, Copy, Debug)]
pub struct DayReference {
    day: i64,
    /// `None` when the market gave none that day, as of `looked_up_ms`.
    price: Option<f64>,
    looked_up_ms: i64,
}

impl DayReference {
    /// What a look-up for a market of `source` found; `None` for a source with no such day.
    pub fn found(source: DataSource, price: Option<f64>, now: i64) -> Option<Self> {
        Some(Self {
            day: day(source, now)?,
            price,
            looked_up_ms: now,
        })
    }

    /// Whether a market of `source` needs a look-up, `held` being what the last one found.
    pub fn is_missing(source: DataSource, held: Option<&Self>, config: &Config, now: i64) -> bool {
        let Some(today) = day(source, now) else {
            return false;
        };
        held.is_none_or(|held| {
            held.day != today
                || (held.price.is_none() && now - held.looked_up_ms >= config.reference_retry_ms)
        })
    }
}

/// How changes are measured now, and the look-ups that takes.
#[derive(Default)]
pub struct DayChange {
    choice: DailyChange,
    /// The day of its own grid each source was last published on, so that the quotes of a source
    /// whose day has turned are shown again without waiting for a new price.
    shown: HashMap<DataSource, i64>,
    /// Markets whose look-up is running in the background, by instrument key, and when it was
    /// handed out: one the lane never ran, or that never came back, is asked again after
    /// `REFERENCE_CLAIM_MS`. Not part of a market's record, as a claim ends by its own clock.
    claims: HashMap<String, i64>,
}

impl DayChange {
    /// Takes the choice; whether it is another than before.
    pub fn choose(&mut self, choice: DailyChange) -> bool {
        std::mem::replace(&mut self.choice, choice) != choice
    }

    /// Whether changes are measured from a price that has to be looked up.
    pub fn takes_references(&self) -> bool {
        self.choice == DailyChange::PreviousClose
    }

    /// Forgets the look-ups that are taken for lost.
    pub fn drop_lapsed_claims(&mut self, now: i64) {
        self.claims
            .retain(|_, since| now - *since < REFERENCE_CLAIM_MS);
    }

    /// Takes the look-up of `key`, unless one is running.
    pub fn claim(&mut self, key: &str, now: i64) -> bool {
        if self.claims.contains_key(key) {
            return false;
        }
        self.claims.insert(key.to_owned(), now);
        true
    }

    pub fn claim_ended(&mut self, key: &str) {
        self.claims.remove(key);
    }

    /// `quote` as the book shows it: with `DailyChange::PreviousClose`, a crypto or forex
    /// market's change is measured from its previous daily close, once that is known for today.
    /// Until then it keeps the exchange's own rolling figure rather than going blank.
    pub fn measure(
        &self,
        source: DataSource,
        quote: &WatchlistQuote,
        held: Option<&DayReference>,
        now: i64,
    ) -> WatchlistQuote {
        let previous = held
            .filter(|_| self.takes_references())
            .filter(|held| Some(held.day) == day(source, now))
            .and_then(|held| held.price);
        match previous {
            Some(previous) => quote.since_previous_close(previous),
            None => quote.clone(),
        }
    }

    /// Those of `sources` whose day has turned since they were last published.
    pub fn turned(&mut self, sources: &HashSet<DataSource>, now: i64) -> HashSet<DataSource> {
        sources
            .iter()
            .copied()
            .filter(|source| {
                day(*source, now)
                    .is_some_and(|today| self.shown.insert(*source, today) != Some(today))
            })
            .collect()
    }
}
