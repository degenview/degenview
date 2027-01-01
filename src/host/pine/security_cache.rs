//! The series `request.security` asked for, kept between runs. Asking again fetches what is newer
//! than the candles held, never the history a second time: a live chart asks every 30 seconds, and a
//! series can be tens of thousands of candles, many pages of most venues. Where a chart starts only
//! says how far back its answer reaches: one that comes to start elsewhere (older history paged in,
//! another timeframe) is answered from the candles held, with only the older ones asked for. Whoever
//! asks for what is being fetched waits and takes that answer.
//!
//! The cache only finds series; who reads one keeps it ([`SeriesHold`]). A series nothing holds any
//! more (the script or its chart removed, another market or timeframe) is released with its last
//! holder.

use crate::model::chart::synthetic::ticker;
use crate::service::custom::changes::{self, Version};
#[cfg(doc)]
use degenview_market_core::DataSource;
use degenview_market_core::Kline;
use degenview_market_core::lock::lock;
use degenview_pine::runtime::support::{ChartSpan, SecurityKey};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// How long an answer is given again without asking the source, so scripts that read the same
/// series do not each fetch it.
const TTL_MS: i64 = 30_000;

/// Avoid repeat calls from independent runs that use the same temporarily unavailable market.
const ALERT_RETRY: Duration = Duration::from_secs(5);

/// One series as one chart reads it: where the chart starts decides how far back it reaches, and its
/// bar length whether the series is of intrabars.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Slot {
    key: SecurityKey,
    /// The chart's start and bar length.
    chart: Option<(i64, i64)>,
}

impl Slot {
    fn series(&self) -> Series {
        Series {
            key: self.key.clone(),
            intrabars: self
                .chart
                .map(|(_, spacing_ms)| is_finer(&self.key, spacing_ms)),
        }
    }
}

/// The candles at the source that slots are views of: which they are, not how far back they go.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Series {
    key: SecurityKey,
    /// Whether the chart's bars are longer than the series' candles; None without a chart.
    intrabars: Option<bool>,
}

/// Whether `key`'s candles are finer than a chart's bars of `spacing_ms`, so intrabars of them.
pub(super) fn is_finer(key: &SecurityKey, spacing_ms: i64) -> bool {
    key.interval * 1_000.0 < spacing_ms as f64
}

/// What a series held for another reach gives one that starts elsewhere.
#[derive(Debug, PartialEq)]
pub(super) enum Reach {
    /// The candles from where this one begins: cut, or with older ones put before them.
    Series(Vec<Kline>),
    /// Nothing can be made of them: the whole series is to be fetched.
    Whole,
    /// The source did not answer for the older candles.
    Failed,
}

/// Held by whoever is asking the source for one slot: when that last failed.
type Ask = Mutex<Option<Instant>>;

#[derive(Clone)]
struct Held {
    candles: Vec<Kline>,
    /// Where the chart ended at the last ask.
    end_ms: Option<i64>,
    fetched_at: i64,
    /// The open of the first candle that may have changed since it was fetched
    /// ([`first_unsettled`]); None when all are final.
    unsettled_from: Option<i64>,
    /// The version of the user's series it was fetched from; None for a provider's.
    version: Option<Version>,
    /// The feed revision noted before it was fetched ([`DataSource::feed_revision`]).
    feed: u64,
}

/// The version now of the series `key` reads, if it is one of the user's own.
fn version_of(key: &SecurityKey) -> Option<Version> {
    let (plain, _) = ticker::split(&key.symbol);
    let market = super::resolve_symbol(plain)?;
    market
        .source()
        .restates_history(market.as_str())
        .then(|| changes::version_of(market.source(), market.as_str()))
}

/// The feed revision now of the series `key` reads.
fn feed_of(key: &SecurityKey) -> u64 {
    let (plain, _) = ticker::split(&key.symbol);
    super::resolve_symbol(plain).map_or(0, |market| market.source().feed_revision(market.as_str()))
}

/// How many of `candles` open before the chart's end. A chart that ends earlier than the last one
/// (bar replay) is not given what came after.
fn before_end(candles: &[Kline], end_ms: Option<i64>) -> usize {
    candles.partition_point(|candle| end_ms.is_none_or(|end| candle.open_time < end))
}

impl Held {
    fn read(&self) -> Read {
        Read {
            version: self.version,
            feed: self.feed,
        }
    }

    /// The answer for a chart ending at `end_ms` that needs nothing from the source.
    fn answer(
        &self,
        end_ms: Option<i64>,
        settle_ms: Option<i64>,
        now_ms: i64,
        folded: bool,
    ) -> Option<Vec<Kline>> {
        let count = before_end(&self.candles, end_ms);
        // A candle folded from finer ones that the chart's end cuts through holds what came
        // after that end, unless it was fetched for a chart ending there.
        let cut = folded
            && self.end_ms != end_ms
            && self.candles[..count]
                .last()
                .zip(end_ms)
                .is_some_and(|(newest, end)| newest.close_time >= end);
        if cut {
            return None;
        }
        // Final candles up to the chart's end, with one held past them, are the whole answer
        // however long ago they came: a bar replay of a chart that was live is answered from
        // memory, step after step.
        let complete = settle_ms.is_some() && count < self.candles.len() && self.is_final(count);
        // A candle fetched while it was forming is not given again once it has closed: a
        // script takes a closed candle into its history for good.
        let closed_since = self.candles[..count].last().is_some_and(|newest| {
            newest.close_time >= self.fetched_at && newest.close_time < now_ms
        });
        let fresh = now_ms - self.fetched_at < TTL_MS && end_ms <= self.end_ms && !closed_since;
        (complete || fresh).then(|| self.candles[..count].to_vec())
    }

    /// The open of the candle to ask the source from, for a chart ending at `end_ms`: the newest
    /// held before it, or the first that may have changed if that is older. None when nothing held
    /// opens before the end.
    fn ask_from(&self, end_ms: Option<i64>) -> Option<i64> {
        let newest = self.candles[..before_end(&self.candles, end_ms)].last()?;
        Some(
            self.unsettled_from
                .map_or(newest.open_time, |from| from.min(newest.open_time)),
        )
    }

    /// Whether the oldest `count` candles are final.
    fn is_final(&self, count: usize) -> bool {
        let newest = count
            .checked_sub(1)
            .and_then(|index| self.candles.get(index));
        newest.is_some_and(|newest| {
            self.unsettled_from
                .is_none_or(|from| newest.open_time < from)
        })
    }
}

/// The open of the first of `candles`, fetched at `now_ms` for a chart ending at `end_ms`, that may
/// still change: one the source may yet correct (it closed less than `settle_ms` ago,
/// [`DataSource::settle_delay_ms`]), or one the ask cut off at the chart's end, which a source that
/// folds finer candles gives half formed.
fn first_unsettled(
    candles: &[Kline],
    settle_ms: i64,
    now_ms: i64,
    end_ms: Option<i64>,
) -> Option<i64> {
    candles
        .iter()
        .find(|candle| {
            candle.close_time.saturating_add(settle_ms) >= now_ms
                || end_ms.is_some_and(|end| candle.close_time >= end)
        })
        .map(|candle| candle.open_time)
}

/// One series in memory, alive while a [`SeriesHold`] keeps it.
type Entry = Mutex<Held>;

/// What a run first read a series as: a series another reader has read anew since is, for this
/// one, still the one it computed from.
#[derive(Clone, Copy)]
struct Read {
    version: Option<Version>,
    feed: u64,
}

/// The series one consumer of the cache (a script's run) reads, kept while any clone of the hold
/// lives. It keeps the latest of each series it asked for: a chart that came to start elsewhere
/// (older history paged in) lets go of what was fetched for where it started before.
#[derive(Clone, Default)]
pub struct SeriesHold(Arc<Mutex<Holding>>);

#[derive(Clone, Default)]
struct Holding {
    /// What the replay going on, or the last one, asked for.
    asked: HashMap<SecurityKey, (Arc<Entry>, Read)>,
    /// What was read before it, by this run or the one it replaces, until [`SeriesHold::settle`].
    inherited: Vec<Arc<Entry>>,
    /// The run, or one it replaces, asked for a series of the user's own data. It stays set: what
    /// such a run drew or counted may carry those values.
    read_own: bool,
}

impl SeriesHold {
    /// A hold for the run that replaces this one's. It keeps this one's series, so the new run
    /// finds them instead of fetching them again, until it has replayed and [`settle`](Self::settle)s.
    pub fn succeeding(&self) -> Self {
        let holding = lock(&self.0).clone();
        let next = Self(Arc::new(Mutex::new(holding)));
        next.retire();
        next
    }

    /// The run starts over: what it asked for is kept, but no longer counts as read.
    pub fn retire(&self) {
        let mut holding = lock(&self.0);
        let Holding {
            asked, inherited, ..
        } = &mut *holding;
        for (_, (entry, _)) in asked.drain() {
            if !inherited.iter().any(|held| Arc::ptr_eq(held, &entry)) {
                inherited.push(entry);
            }
        }
    }

    /// Whether a series the run has read was rewritten since, or is served by another feed: what
    /// it computed from the earlier bars no longer holds.
    pub fn restated(&self) -> bool {
        lock(&self.0).asked.iter().any(|(key, (_, read))| {
            read.feed != feed_of(key)
                || read.version.is_some_and(|read| {
                    version_of(key).is_some_and(|now| now.restated != read.restated)
                })
        })
    }

    /// The run asks for a series of the user's own data.
    pub(super) fn note_own_data(&self) {
        lock(&self.0).read_own = true;
    }

    /// Marks the hold as having read own data, as a run that reached it would.
    #[cfg(test)]
    pub fn mark_own_data_for_tests(&self) {
        self.note_own_data();
    }

    /// Whether what the run computed may carry the user's own data.
    pub fn read_own_data(&self) -> bool {
        lock(&self.0).read_own
    }

    /// The run has asked for what it reads: lets go of the rest.
    pub fn settle(&self) {
        lock(&self.0).inherited = Vec::new();
    }

    /// Keeps `entry`, noting what it was read as unless this replay has read the series before.
    fn keep(&self, key: &SecurityKey, entry: &Arc<Entry>, read: Read) {
        let mut holding = lock(&self.0);
        match holding.asked.get_mut(key) {
            Some((held, _)) => *held = Arc::clone(entry),
            None => {
                holding.asked.insert(key.clone(), (Arc::clone(entry), read));
            }
        }
    }
}

#[derive(Default)]
pub(super) struct SeriesCache {
    entries: Mutex<HashMap<Slot, Weak<Entry>>>,
    /// The slots somebody is asking the source for. Only the same ask is waited for: a chart that
    /// reads another reach of the series is never behind it.
    asks: Mutex<HashMap<Slot, Arc<Ask>>>,
    failures: Mutex<HashMap<Slot, Instant>>,
}

/// Makes a series that starts elsewhere out of the candles held for it.
type Reaching<'a> = &'a dyn Fn(&[Kline]) -> Reach;

/// The cache as one consumer reads it: what it asks for, `hold` keeps.
pub(super) struct Reader<'a> {
    cache: &'a SeriesCache,
    hold: &'a SeriesHold,
    reach: Reaching<'a>,
    folded: bool,
    backs_off: bool,
    /// [`feed_of`], which a test moves.
    feed: &'a dyn Fn(&SecurityKey) -> u64,
}

impl SeriesCache {
    /// A reader that fetches the whole series for a chart that starts where none was held, unless
    /// it is [`reaching`](Reader::reaching).
    pub(super) fn held_by<'a>(&'a self, hold: &'a SeriesHold) -> Reader<'a> {
        Reader {
            cache: self,
            hold,
            reach: &|_| Reach::Whole,
            folded: false,
            backs_off: false,
            feed: &feed_of,
        }
    }

    /// The turn to ask the source for `slot`.
    fn ask(&self, slot: &Slot) -> Arc<Ask> {
        let mut asks = lock(&self.asks);
        asks.retain(|_, ask| Arc::strong_count(ask) > 1);
        Arc::clone(asks.entry(slot.clone()).or_default())
    }

    /// What is held of `slot`'s series for another start or bar length: the one asked last, and of
    /// those the one that reaches furthest back.
    fn relative(&self, slot: &Slot, feed: u64) -> Option<Held> {
        let series = slot.series();
        let relatives: Vec<Arc<Entry>> = lock(&self.entries)
            .iter()
            .filter(|(other, _)| *other != slot && other.series() == series)
            .filter_map(|(_, entry)| entry.upgrade())
            .collect();
        let now = version_of(&slot.key);
        relatives
            .iter()
            .map(|entry| lock(entry).clone())
            .filter(|held| !held.candles.is_empty() && held.version == now && held.feed == feed)
            .max_by_key(|held| {
                let first = held.candles.first().map(|candle| candle.open_time);
                (held.fetched_at, std::cmp::Reverse(first))
            })
    }

    /// Puts `fetched` in `slot`'s entry, a new one when nothing holds the old, and forgets the slots
    /// whose series were released.
    fn store(&self, slot: Slot, fetched: Held) -> Arc<Entry> {
        let mut entries = lock(&self.entries);
        entries.retain(|_, entry| entry.strong_count() > 0);
        match entries.get(&slot).and_then(Weak::upgrade) {
            Some(entry) => {
                *lock(&entry) = fetched;
                entry
            }
            None => {
                let entry = Arc::new(Mutex::new(fetched));
                entries.insert(slot, Arc::downgrade(&entry));
                entry
            }
        }
    }

    /// How many series are in memory.
    #[cfg(test)]
    pub(super) fn live(&self) -> usize {
        lock(&self.entries)
            .values()
            .filter(|entry| entry.strong_count() > 0)
            .count()
    }

    /// Asks for a one-candle series of `symbol` on behalf of `hold`.
    #[cfg(test)]
    pub(super) fn seed(&self, hold: &SeriesHold, symbol: &str) {
        let key = SecurityKey {
            symbol: symbol.to_owned(),
            interval: 60.0,
            depth: degenview_pine::runtime::support::SeriesDepth::Chart,
        };
        let candle = Kline {
            open_time: 0,
            close_time: 59,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        };
        self.held_by(hold)
            .candles(&key, None, None, 0, || Some(vec![candle]), |_| None);
    }
}

impl<'a> Reader<'a> {
    pub(super) fn backing_off(self, backs_off: bool) -> Self {
        Self { backs_off, ..self }
    }

    /// The series' candles are folded from finer ones, so the chart's end decides what the one it
    /// falls inside of holds. A venue's own candle is whole wherever the chart ends.
    pub(super) fn folded(self, folded: bool) -> Self {
        Self { folded, ..self }
    }

    /// Answers a chart that starts where no series is held out of one held for elsewhere.
    pub(super) fn reaching(self, reach: Reaching<'a>) -> Self {
        Self { reach, ..self }
    }

    /// What `slot` holds, which the consumer reads from now on.
    fn held(&self, slot: &Slot) -> Option<Held> {
        let entry = lock(&self.cache.entries)
            .get(slot)
            .and_then(Weak::upgrade)?;
        let mut held = lock(&entry).clone();
        // Another feed's series is as good as not held.
        if held.feed != (self.feed)(&slot.key) {
            return None;
        }
        if let (Some(then), Some(now)) = (held.version, version_of(&slot.key)) {
            // A series rewritten since is as good as not held.
            if then.restated != now.restated {
                return None;
            }
            // One only added to is asked for from its newest candle on, however fresh.
            if then.any != now.any {
                held.fetched_at = i64::MIN / 2;
            }
        }
        // Before anything is asked of the source: a series it fails to extend is still read.
        self.hold.keep(&slot.key, &entry, held.read());
        Some(held)
    }

    fn keep(&self, slot: Slot, held: Held) {
        let (key, read) = (slot.key.clone(), held.read());
        self.hold.keep(&key, &self.cache.store(slot, held), read);
    }

    /// The candles of `key` that open before the chart's end, oldest first. `all` fetches the whole
    /// series; `since(from)` the candles from the one opening at `from` on, and runs instead when
    /// an older part is already held. `settle_ms` is how long after a candle's close the source may
    /// still change it ([`DataSource::settle_delay_ms`]; None when it names no time). None when the
    /// source did not answer.
    pub(super) fn candles(
        &self,
        key: &SecurityKey,
        chart: Option<ChartSpan>,
        settle_ms: Option<i64>,
        now_ms: i64,
        all: impl FnOnce() -> Option<Vec<Kline>>,
        since: impl FnOnce(i64) -> Option<Vec<Kline>>,
    ) -> Option<Vec<Kline>> {
        let slot = Slot {
            key: key.clone(),
            chart: chart.map(|chart| (chart.start_ms, chart.spacing_ms)),
        };
        let end_ms = chart.map(|chart| chart.end_ms);
        let memory = |held: &Held| held.answer(end_ms, settle_ms, now_ms, self.folded);
        // What memory answers waits for nobody.
        if let Some(candles) = self.held(&slot).as_ref().and_then(memory) {
            return Some(candles);
        }
        let came = Instant::now();
        let ask = self.cache.ask(&slot);
        let mut failed = lock(&ask);
        // The one it waited for was not answered: nor is this, yet.
        if failed.is_some_and(|at| at >= came)
            || self.backs_off
                && lock(&self.cache.failures)
                    .get(&slot)
                    .is_some_and(|at| at.elapsed() < ALERT_RETRY)
        {
            return None;
        }
        let answer = self.ask_source(&slot, end_ms, settle_ms, now_ms, all, since);
        let mut failures = lock(&self.cache.failures);
        failures.retain(|_, at| at.elapsed() < ALERT_RETRY);
        if answer.is_none() {
            let now = Instant::now();
            *failed = Some(now);
            failures.insert(slot, now);
        } else {
            failures.remove(&slot);
        }
        answer
    }

    /// [`candles`](Self::candles), with the turn to ask the source.
    fn ask_source(
        &self,
        slot: &Slot,
        end_ms: Option<i64>,
        settle_ms: Option<i64>,
        now_ms: i64,
        all: impl FnOnce() -> Option<Vec<Kline>>,
        since: impl FnOnce(i64) -> Option<Vec<Kline>>,
    ) -> Option<Vec<Kline>> {
        // Noted before the source is read, so that what arrives meanwhile is read again.
        let version = version_of(&slot.key);
        let feed = (self.feed)(&slot.key);
        let fetched = |candles: Vec<Kline>| Held {
            version,
            feed,
            unsettled_from: settle_ms
                .and_then(|settle| first_unsettled(&candles, settle, now_ms, end_ms)),
            candles,
            end_ms,
            fetched_at: now_ms,
        };
        // This chart's own series, or the one held for another that this one's is made of.
        let (held, relative) = match self.held(slot) {
            Some(own) => (Some(own), false),
            None => (self.cache.relative(slot, feed), true),
        };
        let current = match held {
            Some(held) => match held.answer(end_ms, settle_ms, now_ms, self.folded) {
                Some(answer) if !relative => return Some(answer),
                // As old as it was: what is made of it is refreshed when it would have been.
                Some(_) => Some(held),
                None => match held.ask_from(end_ms) {
                    Some(from) => splice(held.candles, since(from)?, from).map(fetched),
                    None => None,
                },
            },
            None => None,
        };
        // Only once it is up to this chart's end is a relative cut or added to: how far back it
        // is to reach is counted from there, as by a fetch of the whole series.
        let current = match current {
            Some(current) if relative => match (self.reach)(&current.candles) {
                Reach::Series(candles) => Some(Held { candles, ..current }),
                Reach::Whole => None,
                Reach::Failed => return None,
            },
            current => current,
        };
        // A change of feed while the source was asked may have joined two feeds' candles: what
        // was joined is dropped for the series as a whole. A whole answer is given as it came,
        // and held under the feed noted before it, so that the next ask reads it again.
        let current = current.filter(|_| feed == (self.feed)(&slot.key));
        let current = match current {
            Some(current) => current,
            None => fetched(all()?),
        };
        let answer = current.candles[..before_end(&current.candles, end_ms)].to_vec();
        self.keep(slot.clone(), current);
        Some(answer)
    }
}

/// `held` with everything from `newer`'s first candle on replaced by `newer`. None when `newer`
/// starts after `from`, the held candle it was asked from: there would be a hole.
fn splice(mut held: Vec<Kline>, newer: Vec<Kline>, from: i64) -> Option<Vec<Kline>> {
    let first = newer.first()?.open_time;
    if first > from {
        return None;
    }
    held.truncate(held.partition_point(|candle| candle.open_time < first));
    held.extend(newer);
    Some(held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_pine::runtime::support::SeriesDepth;
    use std::cell::Cell;

    /// How long the source here may correct a candle.
    const SETTLE: Option<i64> = Some(30_000);
    /// When `seeded` fetched: long after its candles closed and settled.
    const SEEDED: i64 = 1_000_000;
    const LATER: i64 = SEEDED + TTL_MS + 1;

    fn key() -> SecurityKey {
        SecurityKey {
            symbol: "OKX:ETH-USDT".to_owned(),
            interval: 60.0,
            depth: SeriesDepth::Chart,
        }
    }

    fn chart(end_ms: i64) -> Option<ChartSpan> {
        Some(ChartSpan {
            start_ms: 0,
            end_ms,
            spacing_ms: 60,
        })
    }

    /// Candles opening at `times`, all closing at `close`.
    fn candles(times: &[i64], close: f64) -> Vec<Kline> {
        times
            .iter()
            .map(|&open_time| Kline {
                open_time,
                close_time: open_time + 59,
                open: close,
                high: close,
                low: close,
                close,
                volume: 1.0,
            })
            .collect()
    }

    fn closes(candles: &[Kline]) -> Vec<(i64, f64)> {
        candles.iter().map(|c| (c.open_time, c.close)).collect()
    }

    fn never() -> Option<Vec<Kline>> {
        panic!("the whole series was fetched again")
    }

    fn no_tail(_: i64) -> Option<Vec<Kline>> {
        panic!("newer candles were fetched")
    }

    fn seeded() -> (SeriesCache, SeriesHold) {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED, all, no_tail);
        (cache, hold)
    }

    /// Asks for the seeded series on feed revision `feed`, the source answering `closes` and
    /// moving to `moves_to` while it does.
    fn ask_on_feed(
        cache: &SeriesCache,
        hold: &SeriesHold,
        feed: &Cell<u64>,
        moves_to: u64,
        close: f64,
    ) -> Vec<(i64, f64)> {
        let revision = |_: &SecurityKey| feed.get();
        let mut reader = cache.held_by(hold);
        reader.feed = &revision;
        let answer = |times: &[i64]| {
            feed.set(moves_to);
            Some(candles(times, close))
        };
        let all = || answer(&[0, 60, 120, 180]);
        let got = reader.candles(&key(), chart(240), SETTLE, LATER, all, |_| {
            answer(&[120, 180])
        });
        closes(&got.expect("candles"))
    }

    #[test]
    fn a_series_is_never_joined_across_feeds() {
        // Another feed than the one held: the whole series again.
        let (cache, hold) = seeded();
        let feed = Cell::new(7);
        let got = ask_on_feed(&cache, &hold, &feed, 7, 2.0);
        assert_eq!(got, [(0, 2.0), (60, 2.0), (120, 2.0), (180, 2.0)]);
        // The feed moves while the newest are asked for: they are not joined to what is held.
        let (cache, hold) = seeded();
        let feed = Cell::new(0);
        let got = ask_on_feed(&cache, &hold, &feed, 7, 2.0);
        assert_eq!(got, [(0, 2.0), (60, 2.0), (120, 2.0), (180, 2.0)]);
    }

    #[test]
    fn an_answer_the_feed_moved_under_is_given_and_asked_again() {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let feed = Cell::new(0);
        assert_eq!(ask_on_feed(&cache, &hold, &feed, 7, 1.0).len(), 4);
        assert_eq!(ask_on_feed(&cache, &hold, &feed, 7, 2.0)[0], (0, 2.0));
    }

    #[test]
    fn a_run_replays_though_another_has_read_its_series_anew() {
        // A series both runs hold, read by one of them on a feed that has since moved.
        let (cache, first) = (SeriesCache::default(), SeriesHold::default());
        let feed = Cell::new(7);
        ask_on_feed(&cache, &first, &feed, 7, 1.0);
        let second = SeriesHold::default();
        ask_on_feed(&cache, &second, &Cell::new(0), 0, 2.0);
        assert!(!second.restated());
        assert!(first.restated(), "whatever the series is read as now");
    }

    #[test]
    fn a_candle_fetched_forming_is_asked_for_again_once_it_closed() {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let asked = Cell::new(0);
        let ask = |now: i64| {
            cache.held_by(&hold).candles(
                &key(),
                chart(180),
                None,
                now,
                || {
                    asked.set(asked.get() + 1);
                    Some(candles(&[0, 60, 120], 1.0))
                },
                |_| {
                    asked.set(asked.get() + 1);
                    Some(candles(&[120], 2.0))
                },
            )
        };
        ask(150);
        ask(170);
        assert_eq!(asked.get(), 1, "still forming: the answer stands");
        let closed = ask(200).expect("candles");
        assert_eq!(asked.get(), 2);
        assert_eq!(closes(&closed).last(), Some(&(120, 2.0)));
    }

    #[test]
    fn the_users_series_is_extended_when_added_to_and_fetched_whole_when_rewritten() {
        let code = degenview_data_core::SymbolCode::parse("CACHE_REWRITE").unwrap();
        let key = SecurityKey {
            symbol: "CUSTOM:CACHE_REWRITE".to_owned(),
            interval: 60.0,
            depth: SeriesDepth::Chart,
        };
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let ask = |all: Vec<Kline>, tail: Vec<Kline>| {
            cache
                .held_by(&hold)
                .candles(
                    &key,
                    chart(240),
                    SETTLE,
                    SEEDED,
                    || Some(all),
                    |_| Some(tail),
                )
                .map(|answer| closes(&answer))
                .unwrap()
        };
        let first = candles(&[0, 60], 1.0);
        assert_eq!(ask(first, Vec::new()), [(0, 1.0), (60, 1.0)]);

        // Added to: still fresh by the clock, yet asked from the newest candle on.
        crate::service::custom::changes::note_for_test(&code, false);
        assert!(!hold.restated());
        assert_eq!(
            ask(Vec::new(), candles(&[60, 120], 2.0)),
            [(0, 1.0), (60, 2.0), (120, 2.0)]
        );

        // Rewritten: the run is told, and nothing held is used.
        crate::service::custom::changes::note_for_test(&code, true);
        assert!(hold.restated());
        hold.retire();
        assert_eq!(
            ask(candles(&[0, 60], 9.0), Vec::new()),
            [(0, 9.0), (60, 9.0)]
        );
        assert!(!hold.restated());
    }

    #[test]
    fn asking_again_fetches_only_from_the_newest_held_candle() {
        let (cache, hold) = seeded();
        let asked = Cell::new(0);
        let tail = |from| {
            asked.set(from);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail)
            .unwrap();
        assert_eq!(asked.get(), 120);
        // The candle that was forming is replaced, the older ones stay.
        assert_eq!(
            closes(&answer),
            [(0, 1.0), (60, 1.0), (120, 2.0), (180, 2.0)]
        );
    }

    #[test]
    fn an_answer_is_given_again_while_it_is_fresh() {
        let (cache, hold) = seeded();
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail)
            .unwrap();
        assert_eq!(answer.len(), 3);
    }

    #[test]
    fn a_new_chart_bar_asks_for_newer_candles_while_the_answer_is_fresh() {
        let (cache, hold) = seeded();
        let tail = |_| Some(candles(&[120, 180], 2.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, SEEDED + 1, never, tail)
            .unwrap();
        assert_eq!(answer.len(), 4);
    }

    #[test]
    fn a_chart_that_ends_earlier_is_not_given_what_came_after() {
        let (cache, hold) = seeded();
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(120), SETTLE, SEEDED + 1, never, no_tail)
            .unwrap();
        assert_eq!(closes(&answer), [(0, 1.0), (60, 1.0)]);
    }

    /// A replay that stops inside a candle folded from finer ones must not read what came after:
    /// the same series on another chart that reached further holds the whole candle.
    #[test]
    fn a_folded_candle_the_chart_ends_inside_is_asked_for_again() {
        let (cache, hold) = seeded();
        // The candle from 60 to 119, from one held for the chart that ran to 180.
        let half = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 9.0))
        };
        let answer = cache
            .held_by(&hold)
            .folded(true)
            .candles(&key(), chart(90), SETTLE, SEEDED + 1, never, half)
            .unwrap();
        assert_eq!(closes(&answer), [(0, 1.0), (60, 9.0)]);
        // Asked again for the same end, it is what was fetched for it.
        let again = cache
            .held_by(&hold)
            .folded(true)
            .candles(&key(), chart(90), SETTLE, SEEDED + 2, never, no_tail)
            .unwrap();
        assert_eq!(again, answer);
    }

    #[test]
    fn a_venues_own_candle_and_a_folded_one_that_closed_are_read_from_memory() {
        let (cache, hold) = seeded();
        // A venue's own candle is whole wherever the chart ends; a folded one that closed by the
        // chart's end is not cut.
        for (folded, end) in [(false, 90), (true, 120)] {
            let answer = cache
                .held_by(&hold)
                .folded(folded)
                .candles(&key(), chart(end), SETTLE, SEEDED + 1, never, no_tail)
                .unwrap();
            assert_eq!(answer.len(), 2);
        }
    }

    #[test]
    fn a_replay_stepping_through_held_candles_asks_nothing() {
        let (cache, hold) = seeded();
        for (end, held) in [(60, 1), (120, 2)] {
            let answer = cache
                .held_by(&hold)
                .candles(&key(), chart(end), SETTLE, LATER, never, no_tail)
                .unwrap();
            assert_eq!(answer.len(), held);
        }
        // Past what is held, the newest is asked for from where it stood.
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    /// A cache that fetched 0, 60 and 120 when only the first had settled.
    fn seeded_while_settling(settle: Option<i64>) -> (SeriesCache, SeriesHold, i64) {
        let fetched = 30_100;
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), settle, fetched, all, no_tail);
        (cache, hold, fetched + TTL_MS + 1)
    }

    #[test]
    fn a_candle_the_source_may_still_correct_is_asked_for_again() {
        // A candle held past it says nothing: Coinbase corrects bars that have a successor.
        let (cache, hold, later) = seeded_while_settling(SETTLE);
        let corrected = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 9.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(120), SETTLE, later, never, corrected);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 9.0)]);
    }

    #[test]
    fn newer_candles_are_asked_for_from_the_first_that_may_have_changed() {
        let (cache, hold, later) = seeded_while_settling(SETTLE);
        let corrected = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60, 120, 180], 9.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(240), SETTLE, later, never, corrected);
        assert_eq!(
            closes(&answer.unwrap()),
            [(0, 1.0), (60, 9.0), (120, 9.0), (180, 9.0)]
        );
    }

    #[test]
    fn a_source_with_no_settling_time_is_asked_again_for_the_newest() {
        let (cache, hold, later) = seeded_while_settling(None);
        let tail = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 9.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(120), None, later, never, tail);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 9.0)]);
    }

    #[test]
    fn a_candle_cut_off_at_the_charts_end_is_not_final() {
        // Asked for with the chart ending inside the second candle: a folded one is half formed.
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(90), SETTLE, SEEDED, all, no_tail);
        let whole = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 2.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(120), SETTLE, SEEDED + 1, never, whole);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 2.0)]);
    }

    #[test]
    fn newer_candles_that_leave_a_hole_fetch_the_series_again() {
        let (cache, hold) = seeded();
        let all = || Some(candles(&[300, 360], 3.0));
        let tail = |_| Some(candles(&[360], 3.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(420), SETTLE, LATER, all, tail)
            .unwrap();
        assert_eq!(closes(&answer), [(300, 3.0), (360, 3.0)]);
    }

    #[test]
    fn a_source_that_does_not_answer_leaves_the_held_candles() {
        let (cache, hold) = seeded();
        let failed = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, |_| None);
        assert!(failed.is_none());
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    #[test]
    fn a_chart_that_starts_elsewhere_fetches_its_own_series() {
        let (cache, hold) = seeded();
        let longer = Some(ChartSpan {
            start_ms: -600,
            end_ms: 180,
            spacing_ms: 60,
        });
        let all = || Some(candles(&[-600, -540], 4.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), longer, SETTLE, SEEDED + 1, all, no_tail)
            .unwrap();
        assert_eq!(answer.len(), 2);
    }

    /// The seeded series asked for by `hold`, with a chart that starts at `start_ms`.
    fn ask(cache: &SeriesCache, hold: &SeriesHold, start_ms: i64) {
        let span = Some(ChartSpan {
            start_ms,
            end_ms: 180,
            spacing_ms: 60,
        });
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(hold)
            .candles(&key(), span, SETTLE, SEEDED, all, no_tail);
    }

    #[test]
    fn a_series_is_released_with_its_last_holder() {
        let (cache, first) = seeded();
        let second = SeriesHold::default();
        // The second reader is answered from what the first fetched, and keeps it too.
        cache
            .held_by(&second)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        drop(first);
        assert_eq!(cache.live(), 1);
        drop(second);
        assert_eq!(cache.live(), 0);
        // The next series stored forgets the released slot.
        let third = SeriesHold::default();
        ask(&cache, &third, -600);
        assert_eq!(lock(&cache.entries).len(), 1);
    }

    #[test]
    fn a_chart_that_starts_elsewhere_lets_go_of_the_old_series() {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        for start_ms in [0, -600, -1_200] {
            ask(&cache, &hold, start_ms);
            assert_eq!(cache.live(), 1);
        }
    }

    #[test]
    fn a_replacing_run_finds_the_series_and_settling_lets_go_of_the_unread() {
        let (cache, first) = seeded();
        let next = first.succeeding();
        drop(first);
        assert_eq!(cache.live(), 1);
        // Replaced again before it asked for anything: still there.
        let last = next.succeeding();
        drop(next);
        cache
            .held_by(&last)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        last.settle();
        assert_eq!(cache.live(), 1, "what was asked for again stays");

        let other = last.succeeding();
        drop(last);
        ask(&cache, &other, -600);
        assert_eq!(cache.live(), 2);
        other.settle();
        assert_eq!(cache.live(), 1, "only what the new run reads is left");
    }

    #[test]
    fn a_source_that_does_not_answer_a_new_holder_leaves_it_the_candles() {
        let (cache, first) = seeded();
        let second = SeriesHold::default();
        let failed =
            cache
                .held_by(&second)
                .candles(&key(), chart(240), SETTLE, LATER, never, |_| None);
        assert!(failed.is_none());
        drop(first);
        assert_eq!(cache.live(), 1);
    }

    #[test]
    fn a_replay_lets_go_of_what_it_no_longer_asks_for() {
        let (cache, hold) = seeded();
        cache.seed(&hold, "OKX:BTC-USDT");
        assert_eq!(cache.live(), 2);
        hold.retire();
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        assert_eq!(cache.live(), 2, "kept while the replay goes on");
        hold.settle();
        assert_eq!(cache.live(), 1);
    }

    /// A chart that starts at `start_ms`, bars `spacing_ms` long.
    fn from(start_ms: i64, spacing_ms: i64) -> Option<ChartSpan> {
        Some(ChartSpan {
            start_ms,
            end_ms: 180,
            spacing_ms,
        })
    }

    fn no_reach(_: &[Kline]) -> Reach {
        panic!("nothing held is of this series")
    }

    #[test]
    fn a_chart_that_starts_elsewhere_is_answered_from_the_candles_held() {
        let (cache, hold) = seeded();
        let older = |held: &[Kline]| {
            let mut all = candles(&[-60], 1.0);
            all.extend_from_slice(held);
            Reach::Series(all)
        };
        let answer = cache
            .held_by(&hold)
            .reaching(&older)
            .candles(&key(), from(-60, 60), SETTLE, SEEDED + 1, never, no_tail)
            .unwrap();
        assert_eq!(
            closes(&answer),
            [(-60, 1.0), (0, 1.0), (60, 1.0), (120, 1.0)]
        );
        // The hold reads the new view, so what it was made of is released.
        assert_eq!(cache.live(), 1);
    }

    /// What was made of an older answer is refreshed as that one would have been.
    #[test]
    fn a_series_made_of_a_stale_one_gets_its_newest_candles() {
        let (cache, hold) = seeded();
        let cut = |held: &[Kline]| Reach::Series(held[1..].to_vec());
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .reaching(&cut)
            .candles(&key(), from(60, 60), SETTLE, LATER, never, tail)
            .unwrap();
        assert_eq!(closes(&answer), [(60, 1.0), (120, 2.0)]);
    }

    /// A series held for a chart that ends earlier (bar replay) is brought up to the new end
    /// before it is cut: it reaches back as far as a fetch of the new ask, not further.
    #[test]
    fn a_series_held_short_of_the_end_is_brought_up_to_it_before_it_is_cut() {
        let (cache, hold) = seeded();
        // The newest two before the chart's end, as a fetch by count gives them.
        let newest_two =
            |held: &[Kline]| Reach::Series(held[held.len().saturating_sub(2)..].to_vec());
        let chart = Some(ChartSpan {
            start_ms: 60,
            end_ms: 360,
            spacing_ms: 60,
        });
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180, 240, 300], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .reaching(&newest_two)
            .candles(&key(), chart, SETTLE, LATER, never, tail)
            .unwrap();
        assert_eq!(closes(&answer), [(240, 2.0), (300, 2.0)]);
    }

    #[test]
    fn what_no_held_series_can_make_is_fetched_whole() {
        let (cache, hold) = seeded();
        let answer = cache
            .held_by(&hold)
            .reaching(&|_| Reach::Whole)
            .candles(
                &key(),
                from(-60, 60),
                SETTLE,
                SEEDED + 1,
                || Some(candles(&[-60, 0], 2.0)),
                no_tail,
            )
            .unwrap();
        assert_eq!(closes(&answer), [(-60, 2.0), (0, 2.0)]);
    }

    #[test]
    fn older_candles_the_source_did_not_give_are_not_made_up_for() {
        let (cache, hold) = seeded();
        let answer = cache.held_by(&hold).reaching(&|_| Reach::Failed).candles(
            &key(),
            from(-60, 60),
            SETTLE,
            SEEDED + 1,
            never,
            no_tail,
        );
        assert_eq!(answer, None);
    }

    #[test]
    fn intrabars_are_not_made_of_a_series_of_its_own_length() {
        let (cache, hold) = seeded();
        // The chart's bars are longer than the series' minute candles.
        let answer = cache
            .held_by(&hold)
            .reaching(&no_reach)
            .candles(
                &key(),
                from(0, 120_000),
                SETTLE,
                SEEDED + 1,
                || Some(candles(&[0], 2.0)),
                no_tail,
            )
            .unwrap();
        assert_eq!(closes(&answer), [(0, 2.0)]);
    }

    /// How many consumers have, or wait for, the turn to ask for `slot`.
    fn askers(cache: &SeriesCache, slot: &Slot) -> usize {
        lock(&cache.asks)
            .get(slot)
            .map_or(0, |ask| Arc::strong_count(ask) - 1)
    }

    /// Asks for one series from two threads, the second while the first's fetch is going on, which
    /// `fetched` answers. Gives both answers; the second may ask the source for nothing.
    fn asked_twice_at_once(
        cache: &SeriesCache,
        fetched: Option<Vec<Kline>>,
    ) -> [Option<Vec<Kline>>; 2] {
        let slot = Slot {
            key: key(),
            chart: Some((0, 60)),
        };
        let (first, second) = (SeriesHold::default(), SeriesHold::default());
        let (asking, asked) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let one = scope.spawn(|| {
                let all = || {
                    asking.send(()).unwrap();
                    while askers(cache, &slot) < 2 {
                        std::thread::yield_now();
                    }
                    fetched
                };
                cache
                    .held_by(&first)
                    .candles(&key(), chart(180), SETTLE, SEEDED, all, no_tail)
            });
            asked.recv().unwrap();
            let other = scope.spawn(|| {
                cache
                    .held_by(&second)
                    .candles(&key(), chart(180), SETTLE, SEEDED, never, no_tail)
            });
            [one.join().unwrap(), other.join().unwrap()]
        })
    }

    #[test]
    fn two_asking_at_once_fetch_once() {
        let cache = SeriesCache::default();
        let [first, second] = asked_twice_at_once(&cache, Some(candles(&[0, 60], 1.0)));
        assert_eq!(first, Some(candles(&[0, 60], 1.0)));
        assert_eq!(second, first);
    }

    /// A short fetch is never behind a long one of the same series for another chart.
    #[test]
    fn a_chart_that_reads_another_reach_does_not_wait() {
        let cache = SeriesCache::default();
        let (long, short) = (SeriesHold::default(), SeriesHold::default());
        let answer = cache.held_by(&long).candles(
            &key(),
            from(-60, 60),
            SETTLE,
            SEEDED,
            // Asked while the long one is out: it would never come back if it waited.
            || {
                let other = cache.held_by(&short).candles(
                    &key(),
                    from(0, 60),
                    SETTLE,
                    SEEDED,
                    || Some(candles(&[0], 1.0)),
                    no_tail,
                );
                assert_eq!(other, Some(candles(&[0], 1.0)));
                Some(candles(&[-60, 0], 1.0))
            },
            no_tail,
        );
        assert_eq!(answer, Some(candles(&[-60, 0], 1.0)));
    }

    #[test]
    fn a_failure_is_shared_with_whoever_waited_and_no_longer() {
        let cache = SeriesCache::default();
        assert_eq!(asked_twice_at_once(&cache, None), [None, None]);
        let later = cache.held_by(&SeriesHold::default()).candles(
            &key(),
            chart(180),
            SETTLE,
            SEEDED,
            || Some(candles(&[0], 1.0)),
            no_tail,
        );
        assert_eq!(later, Some(candles(&[0], 1.0)));
    }

    #[test]
    fn one_hundred_alert_runs_and_a_chart_share_requested_candles() {
        let cache = SeriesCache::default();
        let chart_hold = SeriesHold::default();
        let alert_holds: Vec<_> = (0..100).map(|_| SeriesHold::default()).collect();
        let calls = Cell::new(0);
        for (index, hold) in std::iter::once(&chart_hold).chain(&alert_holds).enumerate() {
            let answer = cache.held_by(hold).backing_off(index > 0).candles(
                &key(),
                chart(180),
                SETTLE,
                SEEDED,
                || {
                    calls.set(calls.get() + 1);
                    Some(candles(&[0, 60, 120], 1.0))
                },
                no_tail,
            );
            assert_eq!(answer.unwrap().len(), 3);
        }
        assert_eq!(calls.get(), 1);
        drop(chart_hold);
        assert_eq!(cache.live(), 1);
        drop(alert_holds);
        assert_eq!(cache.live(), 0);
    }

    #[test]
    fn sequential_alert_runs_share_the_requested_series_failure_backoff() {
        let cache = SeriesCache::default();
        let calls = Cell::new(0);
        for _ in 0..100 {
            let answer = cache
                .held_by(&SeriesHold::default())
                .backing_off(true)
                .candles(
                    &key(),
                    chart(180),
                    SETTLE,
                    SEEDED,
                    || {
                        calls.set(calls.get() + 1);
                        None
                    },
                    no_tail,
                );
            assert!(answer.is_none());
        }
        assert_eq!(calls.get(), 1);
    }
}
