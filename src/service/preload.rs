//! Background OHLCV preloading for the Favorites markets, so a favorite shows
//! its candles the moment it is selected.
//!
//! The cache is process-wide and in memory only: it is filled when the app starts (and kept warm
//! while it runs) and is gone when the app quits, which is fine — the chart's own refresh and live
//! subscription take over from the selection on. Candidates are the canonical Favorites list in
//! watchlist order, at the active chart timeframe, which is followed
//! as focus or interval changes. Work is deduplicated across every tab and window by provider,
//! canonical market identity ([`InstrumentId::key`]) and timeframe, and runs on workers of its own
//! ([`work_queue::PRELOAD`]) so a user-initiated chart load always keeps the general workers and
//! the providers' lanes. Both queued work and retained series are bounded ([`MAX_QUEUED`],
//! [`MAX_ENTRIES`], [`FETCH_LIMIT`]).
//!
//! A cache hit seeds the chart through its normal market-switch path (`Chart::fetch` reads
//! [`lookup`]); a miss leaves the existing loading flow alone.

use crate::service::work_queue;
use crate::service::{self, LiveCandles};
use degenview_market::error::ProviderError;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Series retained at once, least recently used first. A hard bound well above any real Favorites
/// list, so every favorite stays cached; the eviction only bites past it.
const MAX_ENTRIES: usize = 64;
/// Work queued at once. The queue drains as preloads finish and is refilled from what is still
/// missing, so the cap paces the work without leaving any favorite unfetched.
const MAX_QUEUED: usize = 16;
/// The candles one preloaded series holds: the same limit a chart fetches (`CANDLE_LIMIT`).
const FETCH_LIMIT: u32 = 500;
/// A series older than this is fetched again, so a seed is never minutes stale.
const FRESH_FOR: Duration = Duration::from_secs(5 * 60);
/// How long a failed preload is left alone before it is asked again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// The workers [`work_queue::PRELOAD`] runs, so at most this many preloads fetch at once.
const WORKERS: usize = 2;

/// Identity of one preloaded series: provider, canonical market, timeframe.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: DataSource,
    market: String,
    timeframe: Timeframe,
}

impl Key {
    fn of(instrument: &InstrumentId, timeframe: Timeframe) -> Self {
        Self {
            source: instrument.source,
            market: instrument.key(),
            timeframe,
        }
    }
}

/// One candidate: its identity, and the instrument the provider is asked by.
#[derive(Clone, PartialEq)]
struct Candidate {
    key: Key,
    instrument: InstrumentId,
}

struct Entry {
    live: LiveCandles,
    fetched: Instant,
    /// Last read (seeded from or fetched), for the least-recently-used eviction.
    used: Instant,
}

struct State {
    /// The current demand, in watchlist order. Compared whole to tell a changed demand from the
    /// same one asked again by another window.
    candidates: Vec<Candidate>,
    /// Bumped whenever the demand changes; a job queued for an older one is not fetched.
    generation: u64,
    entries: HashMap<Key, Entry>,
    /// The preloads running now; also the deduplication set, and bounded by [`WORKERS`] in count.
    in_flight: HashSet<Key>,
    queue: VecDeque<Candidate>,
    /// When a failed preload was last tried, so a miss is not retried every frame.
    failed_at: HashMap<Key, Instant>,
    /// Jobs waiting to be run by the test that staged them (see `Inner::spawn`).
    #[cfg(test)]
    manual: Vec<(Candidate, u64)>,
}

/// How a series is fetched; the app uses [`service::fetch_klines_live`], tests a fake.
type Fetch = Arc<
    dyn Fn(DataSource, &str, Timeframe, u32) -> Result<LiveCandles, ProviderError> + Send + Sync,
>;

struct Inner {
    state: Mutex<State>,
    fetch: Fetch,
    /// False in a test instance, whose `set_demand` stages the jobs instead of spawning them.
    #[cfg(test)]
    spawn: bool,
}

/// The app-wide preload cache and scheduler. Clone-cheap: every clone is the same cache.
#[derive(Clone)]
pub struct Preload {
    inner: Arc<Inner>,
}

/// The one cache the app, and every tab and window in it, shares.
pub fn shared() -> &'static Preload {
    static SHARED: LazyLock<Preload> = LazyLock::new(|| Preload {
        inner: Arc::new(Inner {
            state: Mutex::new(State {
                candidates: Vec::new(),
                generation: 0,
                entries: HashMap::new(),
                in_flight: HashSet::new(),
                queue: VecDeque::new(),
                failed_at: HashMap::new(),
                #[cfg(test)]
                manual: Vec::new(),
            }),
            fetch: Arc::new(|source, symbol, timeframe, limit| {
                service::fetch_klines_live(source, symbol, timeframe, limit)
            }),
            #[cfg(test)]
            spawn: true,
        }),
    });
    &SHARED
}

/// The Favorites markets of `favorites` (watchlist order, however spelled), deduplicated, as
/// candidates at `timeframe`.
fn candidates(favorites: &[InstrumentId], timeframe: Timeframe) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for instrument in favorites {
        let key = Key::of(instrument, timeframe);
        if seen.insert(key.clone()) {
            out.push(Candidate {
                key,
                instrument: instrument.clone(),
            });
        }
    }
    out
}

impl Preload {
    /// Sets the demand: the Favorites `favorites` at `timeframe`. An unchanged demand queues
    /// nothing new; a changed one stops the queued work that is no longer wanted (the timeframe
    /// or the Favorites membership moved) and queues what is missing — not held, or held but
    /// stale, and neither queued nor in flight.
    pub fn set_demand(&self, favorites: &[InstrumentId], timeframe: Timeframe) {
        let wanted = candidates(favorites, timeframe);
        let to_run = {
            let mut state = lock(&self.inner.state);
            if state.candidates != wanted {
                state.generation += 1;
                // Obsolete work is dropped from the queue, not run.
                state
                    .queue
                    .retain(|queued| wanted.iter().any(|candidate| candidate.key == queued.key));
                state.candidates = wanted;
            }
            let current = state.candidates.clone();
            state.enqueue_missing(&current);
            state.pop_runnable()
        };
        self.run(to_run);
    }

    /// The preloaded series of `source`/`symbol` at `timeframe`, if one is held. The market is
    /// matched by its canonical key, so any spelling the provider takes finds it.
    pub fn lookup(
        &self,
        source: DataSource,
        symbol: &str,
        timeframe: Timeframe,
    ) -> Option<LiveCandles> {
        let key = Key::of(&InstrumentId::new(source, symbol), timeframe);
        let mut state = lock(&self.inner.state);
        let entry = state.entries.get_mut(&key)?;
        entry.used = Instant::now();
        Some(entry.live.clone())
    }

    /// Submits `jobs` to the preload workers (a test instance stages them instead).
    fn run(&self, jobs: Vec<(Candidate, u64)>) {
        #[cfg(test)]
        if !self.inner.spawn {
            lock(&self.inner.state).manual.extend(jobs);
            return;
        }
        for (candidate, generation) in jobs {
            let preload = self.clone();
            work_queue::PRELOAD.submit(move || preload.job(candidate, generation));
        }
    }

    /// One preload: fetches the candidate unless the demand moved on since it was queued, then
    /// records the answer and starts whatever is next in line.
    fn job(&self, candidate: Candidate, generation: u64) {
        let still_wanted = {
            let state = lock(&self.inner.state);
            state.generation == generation
                && state
                    .candidates
                    .iter()
                    .any(|wanted| wanted.key == candidate.key)
        };
        let result = if still_wanted {
            let api = candidate.instrument.venue_symbol();
            Some((self.inner.fetch)(
                candidate.instrument.source,
                api.as_str(),
                candidate.key.timeframe,
                FETCH_LIMIT,
            ))
        } else {
            None
        };
        self.finish(candidate, result);
    }

    /// Records one preload's end: stores what it fetched (bounded), forgets failures for
    /// [`RETRY_AFTER`], and runs the next queued candidate.
    fn finish(&self, candidate: Candidate, result: Option<Result<LiveCandles, ProviderError>>) {
        let to_run = {
            let mut state = lock(&self.inner.state);
            state.in_flight.remove(&candidate.key);
            match result {
                Some(Ok(live)) => {
                    state.store_entry(candidate.key.clone(), live);
                    state.failed_at.remove(&candidate.key);
                }
                Some(Err(_)) => {
                    state
                        .failed_at
                        .insert(candidate.key.clone(), Instant::now());
                }
                None => {}
            }
            // A demand that changed while this job was out can have made a still-wanted key
            // missing again: queue what is missing, then run the next in line.
            let current = state.candidates.clone();
            state.enqueue_missing(&current);
            state.pop_runnable()
        };
        self.run(to_run);
    }
}

impl State {
    /// Queues the `candidates` that are missing: not held (or held but stale), and neither queued
    /// nor in flight nor failed recently, up to [`MAX_QUEUED`] in the queue.
    fn enqueue_missing(&mut self, candidates: &[Candidate]) {
        for candidate in candidates {
            let held = self
                .entries
                .get(&candidate.key)
                .is_some_and(|entry| entry.fetched.elapsed() < FRESH_FOR);
            let queued = self.queue.iter().any(|queued| queued.key == candidate.key);
            let flying = self.in_flight.contains(&candidate.key);
            let failed_recently = self
                .failed_at
                .get(&candidate.key)
                .is_some_and(|at| at.elapsed() < RETRY_AFTER);
            if !held && !queued && !flying && !failed_recently && self.queue.len() < MAX_QUEUED {
                self.queue.push_back(candidate.clone());
            }
        }
    }

    /// Keeps `live` for `key`, evicting the least recently used series past [`MAX_ENTRIES`].
    fn store_entry(&mut self, key: Key, live: LiveCandles) {
        if self.entries.len() >= MAX_ENTRIES
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest);
        }
        let now = Instant::now();
        self.entries.insert(
            key,
            Entry {
                live,
                fetched: now,
                used: now,
            },
        );
    }

    /// Takes up to [`WORKERS`] queued candidates off the queue and marks them in flight.
    fn pop_runnable(&mut self) -> Vec<(Candidate, u64)> {
        let mut taken = Vec::new();
        while self.in_flight.len() < WORKERS
            && let Some(candidate) = self.queue.pop_front()
        {
            self.in_flight.insert(candidate.key.clone());
            taken.push((candidate, self.generation));
        }
        taken
    }
}

#[cfg(test)]
impl Preload {
    /// A preload whose fetches answer through `fetch` and whose jobs are staged for the test to
    /// run, so nothing touches the network or a worker thread.
    pub(crate) fn new_for_test(fetch: Fetch) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    candidates: Vec::new(),
                    generation: 0,
                    entries: HashMap::new(),
                    in_flight: HashSet::new(),
                    queue: VecDeque::new(),
                    failed_at: HashMap::new(),
                    manual: Vec::new(),
                }),
                fetch,
                spawn: false,
            }),
        }
    }

    /// Stores a series as if a preload had just fetched it (the chart tests seed the shared cache).
    pub(crate) fn testing_store(
        &self,
        instrument: &InstrumentId,
        timeframe: Timeframe,
        live: LiveCandles,
    ) {
        lock(&self.inner.state).store_entry(Key::of(instrument, timeframe), live);
    }

    /// Runs the staged jobs — the ones the workers would have run — until none are left.
    pub(crate) fn run_staged(&self) {
        loop {
            let jobs = {
                let mut state = lock(&self.inner.state);
                std::mem::take(&mut state.manual)
            };
            if jobs.is_empty() {
                return;
            }
            for (candidate, generation) in jobs {
                self.job(candidate, generation);
            }
        }
    }

    /// The staged jobs, for assertions.
    pub(crate) fn testing_staged(&self) -> Vec<String> {
        let state = lock(&self.inner.state);
        state
            .manual
            .iter()
            .map(|(candidate, _)| {
                format!(
                    "{:?}:{}:{}",
                    candidate.key.source, candidate.key.market, candidate.key.timeframe
                )
            })
            .collect()
    }

    /// What is queued, in flight and held, for assertions.
    pub(crate) fn testing_state(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let state = lock(&self.inner.state);
        let show = |key: &Key| format!("{:?}:{}:{}", key.source, key.market, key.timeframe);
        (
            state
                .queue
                .iter()
                .map(|candidate| show(&candidate.key))
                .collect(),
            state.in_flight.iter().map(show).collect(),
            state.entries.keys().map(show).collect(),
        )
    }

    pub(crate) fn testing_generation(&self) -> u64 {
        lock(&self.inner.state).generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Kline;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn market(symbol: &str) -> InstrumentId {
        InstrumentId::new(DataSource::Binance, symbol)
    }

    fn series(count: usize) -> LiveCandles {
        LiveCandles {
            candles: (0..count)
                .map(|index| Kline {
                    open_time: index as i64 * 3_600_000,
                    close_time: index as i64 * 3_600_000 + 3_599_999,
                    open: 1.0,
                    high: 2.0,
                    low: 0.5,
                    close: 1.5,
                    volume: 3.0,
                })
                .collect(),
            bars: Vec::new(),
        }
    }

    fn counting_fetch(calls: Arc<AtomicUsize>, delay: Duration) -> (Fetch, Arc<AtomicUsize>) {
        let counter = Arc::clone(&calls);
        let fetch: Fetch = Arc::new(move |_, _, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            Ok(series(10))
        });
        (fetch, calls)
    }

    #[test]
    fn all_favorites_are_preloaded_deduplicated_and_in_watchlist_order() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        let mut favorites: Vec<InstrumentId> = (0..12)
            .map(|index| market(&format!("C{index:02}USDT")))
            .collect();
        // Two spellings of one market are one candidate.
        favorites.push(market("btc"));
        favorites.push(market("BTCUSDT"));
        let unique = 13;
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        let (queued, in_flight, held) = preload.testing_state();
        assert_eq!(held.len(), 0);
        // The first two workers took the first two candidates, the rest is queued.
        assert_eq!(in_flight.len(), WORKERS);
        assert_eq!(queued.len(), unique - WORKERS);
        assert!(queued[0].contains("C02USDT"), "watchlist order: {queued:?}");
        assert_eq!(
            counter.load(Ordering::SeqCst),
            0,
            "nothing fetches before a job runs"
        );

        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), unique);
        let (_, in_flight, held) = preload.testing_state();
        assert!(in_flight.is_empty());
        assert_eq!(held.len(), unique);
    }

    /// Past the queue cap the rest waits for a worker instead of being dropped: every favorite is
    /// still fetched, just paced.
    #[test]
    fn a_long_favorites_list_is_queued_in_paced_batches_not_dropped() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        let favorites: Vec<InstrumentId> = (0..MAX_QUEUED + 10)
            .map(|index| market(&format!("C{index:03}USDT")))
            .collect();
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        let (queued, in_flight, _) = preload.testing_state();
        assert_eq!(in_flight.len(), WORKERS);
        assert_eq!(queued.len(), MAX_QUEUED - WORKERS);

        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), favorites.len());
        let (_, in_flight, held) = preload.testing_state();
        assert!(in_flight.is_empty());
        assert_eq!(held.len(), favorites.len());
    }

    #[test]
    fn the_same_demand_from_another_window_queues_nothing_new() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, _counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        let other_window = preload.clone();
        let favorites = vec![market("BTCUSDT"), market("ETHUSDT")];
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        let generation = preload.testing_generation();
        let (queued, in_flight, _) = preload.testing_state();
        let staged = preload.testing_staged();
        // Another tab or window asks for the same: no duplicate work, no new generation.
        other_window.set_demand(&favorites, Timeframe::HOUR_1);
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        assert_eq!(preload.testing_generation(), generation);
        let (queued_again, in_flight_again, _) = preload.testing_state();
        assert_eq!(queued, queued_again);
        assert_eq!(in_flight, in_flight_again);
        assert_eq!(preload.testing_staged(), staged);
    }

    #[test]
    fn a_timeframe_change_stops_the_obsolete_queued_work() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        let favorites = vec![market("BTCUSDT"), market("ETHUSDT"), market("SOLUSDT")];
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        let generation = preload.testing_generation();
        let staged = preload.testing_staged();
        assert!(staged.iter().all(|key| key.ends_with("1h")), "{staged:?}");

        // The active timeframe moved on: what is queued for the old one is dropped.
        preload.set_demand(&favorites, Timeframe::DAY_1);
        assert!(preload.testing_generation() > generation);
        let (queued, _, _) = preload.testing_state();
        assert!(queued.iter().all(|key| key.ends_with("1D")), "{queued:?}");

        // The old jobs, when they run, do not fetch; the new timeframe's work does.
        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), 3);
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::DAY_1)
                .is_some()
        );
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::HOUR_1)
                .is_none()
        );

        // A job still holding the old generation never fetches.
        let before = counter.load(Ordering::SeqCst);
        let candidate = Candidate {
            key: Key::of(&market("BTCUSDT"), Timeframe::HOUR_1),
            instrument: market("BTCUSDT"),
        };
        preload.job(candidate, generation);
        assert_eq!(
            counter.load(Ordering::SeqCst),
            before,
            "obsolete work is not fetched"
        );
    }

    #[test]
    fn a_favorites_membership_change_drops_its_queued_work() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        preload.set_demand(
            &[market("BTCUSDT"), market("ETHUSDT"), market("SOLUSDT")],
            Timeframe::HOUR_1,
        );
        let generation = preload.testing_generation();
        preload.set_demand(&[market("BTCUSDT")], Timeframe::HOUR_1);
        assert!(preload.testing_generation() > generation);
        let (queued, _, _) = preload.testing_state();
        assert!(
            queued.iter().all(|key| key.contains("BTCUSDT")),
            "{queued:?}"
        );
        // The dropped favorite's job, when it runs, does not fetch; the kept one does.
        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::HOUR_1)
                .is_some()
        );
        assert!(
            preload
                .lookup(DataSource::Binance, "ETHUSDT", Timeframe::HOUR_1)
                .is_none()
        );
    }

    #[test]
    fn a_finished_preload_is_held_and_found_by_any_spelling_of_the_market() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        preload.set_demand(&[market("BTC")], Timeframe::HOUR_1);
        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), 1);

        // Stored under the canonical key; a chart spelled any other way finds it.
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::HOUR_1)
                .is_some()
        );
        assert!(
            preload
                .lookup(DataSource::Binance, "btc/usdt", Timeframe::HOUR_1)
                .is_some()
        );
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::DAY_1)
                .is_none(),
            "another timeframe is another series"
        );
        assert!(
            preload
                .lookup(DataSource::Coinbase, "BTC-USD", Timeframe::HOUR_1)
                .is_none(),
            "another provider is another market"
        );
        let (_, in_flight, held) = preload.testing_state();
        assert!(in_flight.is_empty());
        assert_eq!(held.len(), 1);
    }

    #[test]
    fn held_series_are_bounded_and_the_least_recently_used_goes_first() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, _counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        for index in 0..MAX_ENTRIES + 4 {
            preload.testing_store(
                &market(&format!("M{index:02}USDT")),
                Timeframe::HOUR_1,
                series(2),
            );
            // Keep the order of use: the first stored is the first evicted.
            std::thread::sleep(Duration::from_millis(1));
        }
        let (_, _, held) = preload.testing_state();
        assert_eq!(held.len(), MAX_ENTRIES);
        assert!(
            held.iter()
                .all(|key| !key.contains("M00USDT") && !key.contains("M01USDT"))
        );
        assert!(held.iter().any(|key| key.contains("M19USDT")));
    }

    #[test]
    fn a_failed_preload_is_not_retried_until_the_retry_after() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetch: Fetch = Arc::new({
            let calls = calls.clone();
            move |_, _, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(ProviderError::unsupported(
                    DataSource::Binance,
                    Timeframe::HOUR_1,
                ))
            }
        });
        let preload = Preload::new_for_test(fetch);
        let favorites = vec![market("BTCUSDT")];
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        preload.run_staged();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let (queued, in_flight, held) = preload.testing_state();
        assert!(queued.is_empty() && in_flight.is_empty() && held.is_empty());
        // The next frame's demand does not hammer the provider again.
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        let (queued, _, _) = preload.testing_state();
        assert!(
            queued.is_empty() && preload.testing_staged().is_empty(),
            "{queued:?}"
        );
    }

    #[test]
    fn a_stale_held_series_is_preloaded_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, counter) = counting_fetch(calls, Duration::ZERO);
        let preload = Preload::new_for_test(fetch);
        preload.testing_store(&market("BTCUSDT"), Timeframe::HOUR_1, series(4));
        // Fresh: not queued.
        preload.set_demand(&[market("BTCUSDT")], Timeframe::HOUR_1);
        let (queued, _, held) = preload.testing_state();
        assert!(queued.is_empty() && held.len() == 1);
        // Older than FRESH_FOR: queued again.
        {
            let mut state = lock(&preload.inner.state);
            state
                .entries
                .get_mut(&Key::of(&market("BTCUSDT"), Timeframe::HOUR_1))
                .expect("held")
                .fetched = Instant::now() - FRESH_FOR - Duration::from_secs(1);
        }
        preload.set_demand(&[market("BTCUSDT")], Timeframe::HOUR_1);
        assert_eq!(preload.testing_staged().len(), 1);
        assert_eq!(counter.load(Ordering::SeqCst), 0, "queued, not fetched yet");
        preload.run_staged();
        assert_eq!(counter.load(Ordering::SeqCst), 1);
    }

    /// Warm and cold time to first candles under the same conditions: a provider that answers in
    /// `delay`. Cold is the preload fetch; warm is a lookup of what it stored.
    #[test]
    fn warm_and_cold_time_to_first_candles() {
        let delay = Duration::from_millis(250);
        let calls = Arc::new(AtomicUsize::new(0));
        let (fetch, _counter) = counting_fetch(calls, delay);
        let preload = Preload::new_for_test(fetch);
        let favorites = vec![market("BTCUSDT")];

        // Cold: the series is fetched, so the first candles arrive with the provider's answer.
        let cold_started = Instant::now();
        preload.set_demand(&favorites, Timeframe::HOUR_1);
        preload.run_staged();
        let cold = cold_started.elapsed();
        assert!(
            preload
                .lookup(DataSource::Binance, "BTCUSDT", Timeframe::HOUR_1)
                .is_some()
        );

        // Warm: the series is held, a switch seeds from it without any provider round trip.
        let warm_started = Instant::now();
        let seeded = preload.lookup(DataSource::Binance, "BTCUSDT", Timeframe::HOUR_1);
        let warm = warm_started.elapsed();
        assert!(seeded.is_some());

        println!(
            "time to first candles — cold (provider answered after {delay:?}): {cold:?}; warm (cache hit): {warm:?}"
        );
        assert!(
            cold >= delay,
            "the cold switch waits for the provider: {cold:?}"
        );
        assert!(
            warm < delay / 5,
            "the warm switch renders from the cache while the provider is still pending: {warm:?}"
        );
    }
}
