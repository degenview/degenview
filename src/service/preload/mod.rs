//! Candles kept close at hand, so a market shows as soon as a chart opens on it: a
//! [`SeriesCache`] of what was lately seen, and the [`Preloader`] that fetches the Favorites into
//! it ahead of being asked for.
//!
//! The cache is only ever something to draw. What acts on a price (orders, alerts, scripts that
//! send) waits for the chart's own request.

mod cache;

pub use cache::{SeriesCache, SeriesKey};

use crate::service::notify::Notify;
use crate::service::work_queue;
use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Favorites fetched ahead, from the top of the list. Fewer than the cache holds, so that
/// preloading one never pushes another out.
const MAX_FAVORITES: usize = 48;
/// Fetched again from this age, a minute before the cache stops drawing it.
const REFETCH_AFTER_MS: i64 = cache::MAX_AGE_MS - 60_000;
/// How long a fetch that may work next time waits.
const RETRY_MS: i64 = 60_000;
/// How long one waits that the provider refused: no such market or timeframe, no key.
const REFUSED_RETRY_MS: i64 = 60 * 60_000;
/// Fetches out at once, one for each of [`work_queue::PRELOAD`]'s workers.
const WORKERS: usize = 2;

type Answer = Result<Vec<Kline>, ProviderError>;

/// Whether favorites of `source` are fetched ahead. Where requests are few or counted
/// (CoinMarketCap's by the month) they are kept for the charts on screen.
fn preloads(source: DataSource) -> bool {
    !crate::service::is_rationed(source) && source != DataSource::CoinMarketCap
}

struct Request {
    key: SeriesKey,
    answer: Receiver<(Answer, i64)>,
}

/// Fetches the Favorites into a [`SeriesCache`], a couple at a time, and again as they age.
#[derive(Default)]
pub struct Preloader {
    timeframe: Option<Timeframe>,
    /// What is kept fetched, in watchlist order.
    wanted: Vec<(InstrumentId, SeriesKey)>,
    out: Vec<Request>,
    /// When a series that failed may be asked for again.
    retry_at: HashMap<SeriesKey, i64>,
}

impl Preloader {
    /// Sets what to keep fetched: `favorites` at `timeframe`. Cheap when neither changed.
    pub fn want<'a>(
        &mut self,
        favorites: impl Iterator<Item = &'a InstrumentId> + Clone,
        timeframe: Timeframe,
    ) {
        let favorites = favorites
            .filter(|instrument| preloads(instrument.source))
            .take(MAX_FAVORITES);
        let held = self.wanted.iter().map(|(instrument, _)| instrument);
        if self.timeframe == Some(timeframe) && favorites.clone().eq(held) {
            return;
        }
        self.timeframe = Some(timeframe);
        self.wanted = favorites
            .map(|instrument| (instrument.clone(), SeriesKey::new(instrument, timeframe)))
            .collect();
    }

    /// Takes in what has arrived and starts what is due. Called each frame.
    pub fn run(&mut self, cache: &SeriesCache, notify: &Notify) {
        let now_ms = crate::clock::now_ms();
        self.receive(cache, now_ms);
        let Some(timeframe) = self.timeframe else {
            return;
        };
        for (instrument, key) in self.due(cache, now_ms) {
            let (sender, answer) = mpsc::channel();
            let notify = notify.clone();
            work_queue::PRELOAD.submit(move || {
                let candles = crate::service::fetch_klines_live(
                    instrument.source,
                    instrument.venue_symbol().as_str(),
                    timeframe,
                    crate::service::CANDLE_LIMIT,
                )
                .map(|live| live.candles);
                let _ = sender.send((candles, crate::clock::now_ms()));
                notify.notify();
            });
            self.out.push(Request { key, answer });
        }
    }

    /// The series to ask for now: wanted, not held fresh, not out and not waiting to be retried,
    /// as many as there are workers free.
    fn due(&self, cache: &SeriesCache, now_ms: i64) -> Vec<(InstrumentId, SeriesKey)> {
        let mut due: Vec<(InstrumentId, SeriesKey)> = Vec::new();
        let free = WORKERS.saturating_sub(self.out.len());
        for (instrument, key) in &self.wanted {
            if due.len() == free {
                break;
            }
            let asked = self.out.iter().any(|request| request.key == *key)
                || due.iter().any(|(_, other)| other == key);
            let waiting = self.retry_at.get(key).is_some_and(|at| now_ms < *at);
            if !asked && !waiting && !cache.seen_within(key, REFETCH_AFTER_MS, now_ms) {
                due.push((instrument.clone(), key.clone()));
            }
        }
        due
    }

    fn receive(&mut self, cache: &SeriesCache, now_ms: i64) {
        let mut index = 0;
        while index < self.out.len() {
            let answer = match self.out[index].answer.try_recv() {
                Ok(answer) => Some(answer),
                // The job died without answering.
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
            };
            let key = self.out.swap_remove(index).key;
            match answer {
                Some((Ok(candles), seen_ms)) if !candles.is_empty() => {
                    self.retry_at.remove(&key);
                    cache.put(key, candles, seen_ms);
                }
                Some((Err(error), _)) if error.is_transient() => {
                    self.retry_at.insert(key, now_ms + RETRY_MS);
                }
                None => {
                    self.retry_at.insert(key, now_ms + RETRY_MS);
                }
                Some(_) => {
                    self.retry_at.insert(key, now_ms + REFUSED_RETRY_MS);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
