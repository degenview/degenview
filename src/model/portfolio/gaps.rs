//! What a stretch of stored portfolio history leaves out, and when it is asked for again.
//!
//! A rebuild that could not price an asset stores the stretch without it and keeps an
//! [`UnpricedHistory`] mark, so the gap is shown, and filled in once the prices come, after a
//! restart too. The mark says why each asset is missing ([`HistoryGap`]), which transactions the
//! stretch was built from and what it waits for, so `history::rebuild_start` does not ask for it
//! again before there is a reason to: a pause that passed, a key that was saved, a change to the
//! ledger or a new day.

use super::history::{DAY_MS, RebuiltHistory, ZoneOffset, start_of_day};
use super::{PortfolioAsset, PortfolioHolding, PortfolioLedgerSnapshot};
use crate::model::DataSource;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The first wait before a gap is asked for again.
pub const RETRY_FIRST_MS: i64 = 10 * 60_000;
/// The longest wait while an outage may still pass: it is asked about this often.
pub const RETRY_LONGEST_MS: i64 = 2 * 60 * 60_000;
/// The failure whose doubled wait first reaches [`RETRY_LONGEST_MS`].
const CAPPED_FROM: u32 = {
    let mut attempts = 1;
    while RETRY_FIRST_MS << (attempts - 1) < RETRY_LONGEST_MS {
        attempts += 1;
    }
    attempts
};
/// The failure from which the wait is a day: it has been asked about at the longest wait for a
/// day, so what keeps failing looks permanent and is not worth more requests than that.
const DAILY_FROM: u32 = CAPPED_FROM + (DAY_MS / RETRY_LONGEST_MS) as u32;

/// What makes asking for a gap again worthwhile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    /// A pause that grows with each failure ([`UnpricedHistory::wait_after`]): the venue may
    /// recover, or stop refusing a client that asked too often. It reaches a day for what keeps
    /// failing.
    After,
    /// The person saving an API key; no pause mends it.
    WhenKeysChange,
    /// The person saving an API key, or a day: the venue may have changed what the key is good
    /// for (a plan upgraded) without the key changing, which nothing in the app shows.
    WhenKeysChangeOrDaily,
    /// Nothing that can be known: the gap is only reported.
    Never,
}

impl Retry {
    /// Whether a key saved, removed or replaced makes asking again worthwhile.
    pub fn waits_for_keys(self) -> bool {
        matches!(self, Self::WhenKeysChange | Self::WhenKeysChangeOrDaily)
    }

    /// Whether the clock makes asking again worthwhile.
    pub fn waits_for_the_clock(self) -> bool {
        matches!(self, Self::After | Self::WhenKeysChangeOrDaily)
    }

    /// The pause before asking again, once `attempts` rebuilds in a row left gaps that back off;
    /// none for a gap the clock does not mend.
    pub fn pause(self, attempts: u32) -> Option<i64> {
        match self {
            Self::After => Some(UnpricedHistory::wait_after(attempts)),
            Self::WhenKeysChangeOrDaily => Some(DAY_MS),
            Self::WhenKeysChange | Self::Never => None,
        }
    }
}

/// Why an asset's daily prices are missing from a stretch of history, or begin late in it. The
/// order is the order they are listed in: what the person can do something about comes first.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryGap {
    /// No key of the asset's venue is saved.
    NoKey,
    /// The venue refused the key or the plan.
    Denied,
    /// The venue's open endpoints refused the request: it is not available in the person's
    /// country, or it refuses a client that asks too often, which passes.
    Blocked,
    /// The venue could not be reached or was too busy.
    Unreachable,
    /// The venue refused the request or answered with something unreadable.
    Refused,
    /// Only the newest candles could be had, because the request for the whole range failed.
    CutShort,
    /// The venue does not list the market, or has no daily prices for it. Remapping is the fix.
    NotListed,
    /// The venue's candles begin after the first purchase, and asking cannot bring older ones.
    StartsLate,
}

impl HistoryGap {
    pub fn retry(self) -> Retry {
        match self {
            Self::NoKey => Retry::WhenKeysChange,
            Self::Denied => Retry::WhenKeysChangeOrDaily,
            Self::Blocked | Self::Unreachable | Self::Refused | Self::CutShort => Retry::After,
            Self::NotListed | Self::StartsLate => Retry::Never,
        }
    }

    /// Whether asking again may fill the gap in, which is whether it is worth the requests.
    pub fn is_retried(self) -> bool {
        self.retry() != Retry::Never
    }

    /// Whether the asset has prices, but only from a day on: the values of the days it was held
    /// before leave it out.
    pub fn begins_late(self) -> bool {
        matches!(self, Self::CutShort | Self::StartsLate)
    }
}

/// Whether the key a source needs is saved, and, within one run of the app, how many times it was
/// saved with another value or removed. A gap that waits for a key is woken by a key that is not as
/// it was when the stretch was built, not by the app starting or by the key of another source.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct KeyState {
    pub configured: bool,
    /// The run of the app that counted `revision`: a count means nothing in another run, whose
    /// keys it starts counting again from 0.
    #[serde(default)]
    pub run: u64,
    #[serde(default)]
    pub revision: u64,
}

impl KeyState {
    /// Whether `now` is a key saved, removed or, in the run that read `self`, replaced. A state
    /// read in another run counted nothing in this one, so it is a key replaced only once this run
    /// counts a change.
    pub fn differs_from(self, now: Self) -> bool {
        let counted = if self.run == now.run {
            self.revision
        } else {
            0
        };
        self.configured != now.configured || counted != now.revision
    }
}

/// Whether an asset's "not listed" verdict is to be asked about again, or was.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Doubt {
    /// A later stretch priced the asset: the earlier one is asked for again.
    Pending,
    /// It was asked for again, once, and the answer stands.
    Spent,
}

/// A stretch of stored history that leaves out assets (see [`HistoryGap`]). The stretch is rebuilt
/// again from `from` when `retry_at` comes, until a rebuild prices every asset; see
/// `history::rebuild_start`.
///
/// A mark an older version wrote has no `basis`, `through`, `keys` or `doubts`, so it never says
/// its stretch was tried or what it waits for, and a gap of an asset that begins late has no day to
/// name: it is dropped when read, and the next rebuild of the stretch writes it again.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(from = "StoredMark")]
pub struct UnpricedHistory {
    /// The first day of the stretch, a local midnight.
    pub from: i64,
    /// The assets the stretch leaves out, by key.
    pub gaps: BTreeMap<String, HistoryGap>,
    /// The day an asset's candles begin, by key, for the assets that begin late
    /// ([`HistoryGap::begins_late`]).
    pub priced_from: BTreeMap<String, i64>,
    /// When to rebuild the stretch again, epoch milliseconds; none when nothing is waiting for
    /// the clock.
    pub retry_at: Option<i64>,
    /// How many rebuilds in a row left a gap that backs off ([`Retry::After`]), which sets the
    /// wait.
    pub attempts: u32,
    /// [`transactions_fingerprint`](super::history::transactions_fingerprint) of the portfolio's
    /// transactions the stretch was last built from.
    pub basis: u64,
    /// When the stretch was last built: it reached this moment, no later.
    pub through: i64,
    /// The run of the app ([`key_standing::run`](crate::service::keychain::key_standing::run))
    /// that last asked the venues about the gaps that back off; none of an older version's.
    pub run: u64,
    /// The keys the gaps that wait for one (`NoKey`, `Denied`) wait for, by source, as they were
    /// when the stretch was built.
    pub keys: HashMap<DataSource, KeyState>,
    /// The assets of a `NotListed` gap whose verdict is doubted or was, by key.
    pub doubts: BTreeMap<String, Doubt>,
}

/// What [`UnpricedHistory::schedule`] works out.
struct Schedule {
    attempts: u32,
    retry_at: Option<i64>,
    run: u64,
}

/// [`UnpricedHistory`] as stored, every field after the first optional.
#[derive(Deserialize)]
struct StoredMark {
    from: i64,
    #[serde(default)]
    gaps: BTreeMap<String, HistoryGap>,
    #[serde(default)]
    priced_from: BTreeMap<String, i64>,
    #[serde(default)]
    retry_at: Option<i64>,
    #[serde(default)]
    attempts: u32,
    #[serde(default)]
    basis: u64,
    #[serde(default)]
    through: i64,
    #[serde(default)]
    run: u64,
    #[serde(default)]
    keys: HashMap<DataSource, KeyState>,
    #[serde(default)]
    doubts: BTreeMap<String, Doubt>,
}

/// The last moment a stored time may name, the end of the year 9999: what lies beyond is not a
/// time but a corrupt number, and doing sums with it overflows.
const LAST_MOMENT_MS: i64 = 253_402_300_799_000;

/// A stored time, kept within the years every calendar calculation can do sums on.
fn within_the_calendar(ms: i64) -> i64 {
    ms.clamp(-LAST_MOMENT_MS, LAST_MOMENT_MS)
}

impl From<StoredMark> for UnpricedHistory {
    /// Reads the mark as stored, with its times bounded by [`within_the_calendar`].
    fn from(stored: StoredMark) -> Self {
        let mut gaps = stored.gaps;
        gaps.retain(|key, gap| !gap.begins_late() || stored.priced_from.contains_key(key));
        Self {
            from: within_the_calendar(stored.from),
            gaps,
            priced_from: stored
                .priced_from
                .into_iter()
                .map(|(key, day)| (key, within_the_calendar(day)))
                .collect(),
            retry_at: stored.retry_at.map(within_the_calendar),
            attempts: stored.attempts,
            basis: stored.basis,
            through: within_the_calendar(stored.through),
            run: stored.run,
            keys: stored.keys,
            doubts: stored.doubts,
        }
    }
}

impl UnpricedHistory {
    /// A mark that only says the stretch from `from` is to be rebuilt now: what stands in for one
    /// that could not be read.
    pub fn to_rebuild_from(from: i64) -> Self {
        Self {
            from,
            retry_at: Some(0),
            ..Default::default()
        }
    }

    /// The wait after the `attempts`-th failed rebuild in a row: ten minutes, doubling up to two
    /// hours, which it stays at for a day, and then a day.
    pub fn wait_after(attempts: u32) -> i64 {
        if attempts >= DAILY_FROM {
            return DAY_MS;
        }
        (RETRY_FIRST_MS << attempts.saturating_sub(1)).min(RETRY_LONGEST_MS)
    }

    /// What is left unpriced once `rebuilt` replaces the stored stretch, given the mark before
    /// (`previous`), the assets the portfolio still has transactions of (`held`: their keys and
    /// sources), the fingerprint of its transactions (`basis`) and the moment of the first of them
    /// (`first_transaction`).
    ///
    /// A stretch never begins before the first transaction, so a previous stretch is taken to begin
    /// there when it says it began earlier (the transactions it began with are gone): one rebuilt
    /// from the first transaction replaces it. A stretch that starts at or before the previous
    /// one replaces it; one that starts later keeps the earlier days' gaps, but only for assets still in the ledger: a remapped or
    /// deleted one leaves nothing to price. The keys it waits for are those of the sources of the
    /// gaps that wait for one, each as it was when the wait began: the earlier stretch's, where it
    /// had one. Each rebuild that leaves a gap that backs off waits longer than the one before
    /// ([`Self::schedule`]). A later stretch that priced an asset an earlier one
    /// found unlisted is evidence the verdict was wrong, so the earlier stretch is asked for once
    /// more; the answer to that stands, and the doubt is not raised again for the asset.
    pub fn settle(
        previous: Option<&Self>,
        rebuilt: &RebuiltHistory,
        held: &HashMap<&str, DataSource>,
        basis: u64,
        first_transaction: Option<i64>,
        now_ms: i64,
    ) -> Option<Self> {
        let begins =
            |mark: &Self| first_transaction.map_or(mark.from, |first| mark.from.max(first));
        let earlier = previous.filter(|previous| begins(previous) < rebuilt.from);
        let mut gaps: BTreeMap<String, HistoryGap> = earlier
            .map(|earlier| {
                earlier
                    .gaps
                    .iter()
                    .filter(|(key, _)| held.contains_key(key.as_str()))
                    .map(|(key, gap)| (key.clone(), *gap))
                    .collect()
            })
            .unwrap_or_default();
        // Asked again by this very rebuild, or kept for the one that will: a doubt is spent once
        // its stretch has been asked for.
        let mut doubts: BTreeMap<String, Doubt> = match (earlier, previous) {
            (Some(earlier), _) => earlier.doubts.clone(),
            (None, Some(previous)) => previous
                .doubts
                .keys()
                .map(|key| (key.clone(), Doubt::Spent))
                .collect(),
            (None, None) => BTreeMap::new(),
        };
        let doubted: Vec<String> = gaps
            .iter()
            .filter(|(key, gap)| {
                **gap == HistoryGap::NotListed
                    && rebuilt.priced.contains(*key)
                    && !doubts.contains_key(*key)
            })
            .map(|(key, _)| key.clone())
            .collect();
        doubts.extend(doubted.iter().map(|key| (key.clone(), Doubt::Pending)));
        let mut priced_from: BTreeMap<String, i64> = earlier
            .map(|earlier| earlier.priced_from.clone())
            .unwrap_or_default();
        gaps.extend(rebuilt.gaps.iter().map(|(key, gap)| (key.clone(), *gap)));
        priced_from.extend(
            rebuilt
                .priced_from
                .iter()
                .map(|(key, day)| (key.clone(), *day)),
        );
        priced_from.retain(|key, _| gaps.get(key).is_some_and(|gap| gap.begins_late()));
        doubts.retain(|key, _| gaps.get(key) == Some(&HistoryGap::NotListed));
        // The earlier stretch's gaps this one did not find again still wait for their sources' keys,
        // as they were when that wait began; this stretch's own are in `rebuilt.keys`.
        let still_waiting: HashSet<DataSource> = gaps
            .iter()
            .filter(|(key, gap)| gap.retry().waits_for_keys() && !rebuilt.gaps.contains_key(*key))
            .filter_map(|(key, _)| held.get(key.as_str()).copied())
            .collect();
        let mut keys: HashMap<DataSource, KeyState> = earlier
            .map(|earlier| {
                earlier
                    .keys
                    .iter()
                    .filter(|(source, _)| still_waiting.contains(source))
                    .map(|(source, state)| (*source, *state))
                    .collect()
            })
            .unwrap_or_default();
        for (source, state) in &rebuilt.keys {
            keys.entry(*source).or_insert(*state);
        }
        if gaps.is_empty() {
            return None;
        }
        let Schedule {
            attempts,
            retry_at,
            run,
        } = Self::schedule(earlier, previous, rebuilt, &gaps, now_ms);
        let retry_at = if doubts.values().any(|doubt| *doubt == Doubt::Pending) {
            Some(retry_at.map_or(now_ms, |at| at.min(now_ms)))
        } else {
            retry_at
        };
        Some(Self {
            from: earlier.map_or(rebuilt.from, begins),
            gaps,
            priced_from,
            retry_at,
            attempts,
            basis,
            through: rebuilt.through,
            run,
            keys,
            doubts,
        })
    }

    /// How many failed rebuilds in a row the stretch has had, when it is asked again and which run
    /// of the app asked last, from the gaps that wait for the clock (`gaps`, those of `earlier` and `rebuilt` together). Each has
    /// its own wait, and the stretch is due at the first of them: this rebuild's gaps wait from
    /// `now_ms`; the earlier stretch's that it did not find again keep what they had, so a rebuild of
    /// a new day neither pushes them back nor starts their backoff over. Only gaps that back
    /// off count their rebuilds: a gap that waits a day does not lengthen the pause of one that
    /// waits a few minutes. The run is that of the rebuild that asked about the gaps that back off:
    /// this one's, or the earlier stretch's for those it kept.
    fn schedule(
        earlier: Option<&Self>,
        previous: Option<&Self>,
        rebuilt: &RebuiltHistory,
        gaps: &BTreeMap<String, HistoryGap>,
        now_ms: i64,
    ) -> Schedule {
        let kept = earlier.filter(|_| {
            gaps.iter().any(|(key, gap)| {
                gap.retry().waits_for_the_clock() && !rebuilt.gaps.contains_key(key)
            })
        });
        let backs_off = rebuilt.gaps.values().any(|gap| gap.retry() == Retry::After);
        let attempts = if backs_off {
            previous
                .map_or(0, |previous| previous.attempts)
                .saturating_add(1)
        } else {
            kept.map_or(0, |kept| kept.attempts)
        };
        let fresh = rebuilt
            .gaps
            .values()
            .filter_map(|gap| gap.retry().pause(attempts))
            .min()
            .map(|pause| now_ms + pause);
        let retry_at = [fresh, kept.and_then(|kept| kept.retry_at)]
            .into_iter()
            .flatten()
            .min();
        let run = match kept {
            Some(kept) if !backs_off => kept.run,
            _ => rebuilt.run,
        };
        Schedule {
            attempts,
            retry_at,
            run,
        }
    }

    /// The next moment after `now_ms` at which this stretch asks to be looked at, whether or not
    /// anything else is drawn by then: its retry, and the start of the day after the one it was
    /// built on, when the stretch is asked again for the new day.
    pub fn next_wake(&self, now_ms: i64, zone: impl ZoneOffset + Copy) -> Option<i64> {
        let next_day = (self.through <= now_ms)
            .then(|| start_of_day(start_of_day(self.through, zone) + DAY_MS + DAY_MS / 2, zone));
        [self.retry_at, next_day]
            .into_iter()
            .flatten()
            .filter(|at| *at > now_ms)
            .min()
    }

    /// Whether the stretch is due to be rebuilt again.
    pub fn is_due(&self, now_ms: i64) -> bool {
        self.retry_at.is_some_and(|at| now_ms >= at)
    }

    /// Whether a rebuild from `start` was already made from the transactions `basis` identifies,
    /// and nothing since gives a reason to make it again: it reached today and covers `start`, and
    /// the mark is not due. What it could not price is waiting, not missing; a day after it is
    /// new, and may be one the market can be priced on, so the next day asks again.
    pub fn has_tried(
        &self,
        start: i64,
        basis: u64,
        now_ms: i64,
        zone: impl ZoneOffset + Copy,
    ) -> bool {
        !self.is_due(now_ms)
            && self.basis == basis
            && self.from <= start
            && self.reached_today(now_ms, zone)
    }

    /// Whether the stretch was last built on the day `now_ms` is in, the person's own. A build
    /// that claims to reach a moment still to come was made by a clock that was ahead: it reached
    /// nothing yet.
    fn reached_today(&self, now_ms: i64, zone: impl ZoneOffset + Copy) -> bool {
        self.through <= now_ms && start_of_day(self.through, zone) >= start_of_day(now_ms, zone)
    }

    /// The assets a rebuild at `now_ms` of this very stretch (from `from`, for the transactions
    /// `basis` identifies) need not ask about: the venue does not list them, and it was asked for
    /// the same days today. The verdict is good for the day it was given, so the rebuild of a new
    /// day asks, which is how a market that is listed again is noticed, at most once a day. Not
    /// those whose verdict is doubted: asking again is the point.
    pub fn standing_unlisted(
        &self,
        from: i64,
        basis: u64,
        now_ms: i64,
        zone: impl ZoneOffset + Copy,
    ) -> BTreeSet<String> {
        if self.from != from || self.basis != basis || !self.reached_today(now_ms, zone) {
            return BTreeSet::new();
        }
        self.gaps
            .iter()
            .filter(|(key, gap)| {
                **gap == HistoryGap::NotListed && self.doubts.get(*key) != Some(&Doubt::Pending)
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Whether a key a gap waits for was saved, removed or replaced since the stretch was built,
    /// as `state` finds the keys now, and the mark is not already due.
    pub fn wakes_for_keys(
        &self,
        now_ms: i64,
        state: &dyn Fn(DataSource) -> Option<KeyState>,
    ) -> bool {
        !self.is_due(now_ms)
            && self.gaps.values().any(|gap| gap.retry().waits_for_keys())
            && self.keys.iter().any(|(source, recorded)| {
                state(*source).is_some_and(|now| recorded.differs_from(now))
            })
    }

    /// Whether the stretch has gaps that back off ([`Retry::After`]) that no rebuild of the app's
    /// run `run` has asked about, and is not already due: a venue that failed before the app
    /// started may be well now, whatever the wait says. Once per run, since the rebuild this wakes
    /// records the run it was made in; the wait it keeps counting.
    pub fn wakes_for_run(&self, now_ms: i64, run: u64) -> bool {
        !self.is_due(now_ms)
            && self.run != run
            && self.gaps.values().any(|gap| gap.retry() == Retry::After)
    }

    /// Makes the stretch due now if [`Self::wakes_for_run`]. Whether anything changed.
    pub fn retry_for_run(&mut self, now_ms: i64, run: u64) -> bool {
        let wakes = self.wakes_for_run(now_ms, run);
        if wakes {
            self.retry_at = Some(now_ms);
        }
        wakes
    }

    /// The sources whose keys the gaps that wait for one wait for.
    pub fn keys_waited_for(&self) -> impl Iterator<Item = DataSource> + '_ {
        let waits = self.gaps.values().any(|gap| gap.retry().waits_for_keys());
        self.keys.keys().copied().filter(move |_| waits)
    }

    /// Makes the stretch due now if [`Self::wakes_for_keys`]. Whether anything changed.
    pub fn retry_for_keys(
        &mut self,
        now_ms: i64,
        state: &dyn Fn(DataSource) -> Option<KeyState>,
    ) -> bool {
        let wakes = self.wakes_for_keys(now_ms, state);
        if wakes {
            self.retry_at = Some(now_ms);
        }
        wakes
    }
}

/// One asset a stored history leaves out or starts late for, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct UnpricedAsset {
    pub asset: PortfolioAsset,
    pub gap: HistoryGap,
    /// Whether the portfolios in view hold it now, which is where it can be remapped.
    pub is_held: bool,
    /// The day its candles begin, when [`HistoryGap::begins_late`].
    pub since: Option<i64>,
}

/// The assets of `portfolio_ids` whose stored history leaves them out somewhere, by reason and then
/// ticker, given what those portfolios hold now (`open`). An asset that two portfolios leave out
/// for different reasons is listed once, by the reason that comes first, and dated by that
/// portfolio's day; one that begins late for both is dated by the later day.
pub fn unpriced_assets(
    snapshot: &PortfolioLedgerSnapshot,
    portfolio_ids: &HashSet<u64>,
    open: &[PortfolioHolding],
) -> Vec<UnpricedAsset> {
    let mut gaps: BTreeMap<&str, (HistoryGap, Option<i64>)> = BTreeMap::new();
    for (_, unpriced) in snapshot
        .unpriced_history
        .iter()
        .filter(|(id, _)| portfolio_ids.contains(id))
    {
        for (key, gap) in &unpriced.gaps {
            let since = unpriced.priced_from.get(key).copied();
            gaps.entry(key.as_str())
                .and_modify(|(known, known_since)| match gap.cmp(known) {
                    Ordering::Less => (*known, *known_since) = (*gap, since),
                    Ordering::Equal => *known_since = (*known_since).max(since),
                    Ordering::Greater => {}
                })
                .or_insert((*gap, since));
        }
    }
    if gaps.is_empty() {
        return Vec::new();
    }
    let mut found: BTreeMap<&str, &PortfolioAsset> = BTreeMap::new();
    for tx in snapshot.transactions.iter().filter(|tx| {
        portfolio_ids.contains(&tx.portfolio_id) && gaps.contains_key(tx.asset.key.as_str())
    }) {
        found.entry(tx.asset.key.as_str()).or_insert(&tx.asset);
    }
    let mut assets: Vec<UnpricedAsset> = found
        .into_iter()
        .map(|(key, asset)| {
            let (gap, since) = gaps[key];
            UnpricedAsset {
                asset: asset.clone(),
                gap,
                is_held: open.iter().any(|holding| holding.asset.key == key),
                since,
            }
        })
        .collect();
    assets.sort_by(|a, b| {
        a.gap
            .cmp(&b.gap)
            .then_with(|| a.asset.display_ticker().cmp(&b.asset.display_ticker()))
            .then_with(|| a.asset.key.cmp(&b.asset.key))
    });
    assets
}

/// The assets `snapshot` has transactions of in `portfolio_id`: their keys, and where their
/// prices come from.
pub fn held_assets(
    snapshot: &PortfolioLedgerSnapshot,
    portfolio_id: u64,
) -> HashMap<&str, DataSource> {
    snapshot
        .transactions
        .iter()
        .filter(|tx| tx.portfolio_id == portfolio_id)
        .map(|tx| (tx.asset.key.as_str(), tx.asset.source))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DataSource;
    use crate::model::portfolio::{
        PortfolioCurrency, PortfolioSource, PortfolioTransaction, PortfolioTransactionType,
    };
    use HistoryGap::{
        Blocked, CutShort, Denied, NoKey, NotListed, Refused, StartsLate, Unreachable,
    };

    fn gaps(list: &[(&str, HistoryGap)]) -> BTreeMap<String, HistoryGap> {
        list.iter()
            .map(|(key, gap)| ((*key).to_owned(), *gap))
            .collect()
    }

    /// Where an asset of these tests is priced: the tests that wait for a key name theirs.
    fn source_of(key: &str) -> DataSource {
        match key {
            "aapl" | "msft" => DataSource::Alpaca,
            "eur" => DataSource::Oanda,
            _ => DataSource::Binance,
        }
    }

    fn held<'a>(keys: &[&'a str]) -> HashMap<&'a str, DataSource> {
        keys.iter().map(|key| (*key, source_of(key))).collect()
    }

    /// A stretch rebuilt from `from` at moment `through` that left `list` out.
    fn stretch(from: i64, through: i64, list: &[(&str, HistoryGap)]) -> RebuiltHistory {
        RebuiltHistory {
            from,
            through,
            gaps: gaps(list),
            ..Default::default()
        }
    }

    fn mark(
        from: i64,
        list: &[(&str, HistoryGap)],
        retry_at: Option<i64>,
        attempts: u32,
    ) -> UnpricedHistory {
        UnpricedHistory {
            from,
            gaps: gaps(list),
            retry_at,
            attempts,
            ..Default::default()
        }
    }

    /// What settling `rebuilt` over `previous` leaves, for an ledger holding `keys`, at `now`.
    fn settle(
        previous: Option<&UnpricedHistory>,
        rebuilt: &RebuiltHistory,
        keys: &[&str],
        now: i64,
    ) -> Option<UnpricedHistory> {
        UnpricedHistory::settle(previous, rebuilt, &held(keys), 7, None, now)
    }

    #[test]
    fn the_wait_doubles_to_two_hours_stays_there_for_a_day_and_then_is_a_day() {
        let minutes = |attempts| UnpricedHistory::wait_after(attempts) / 60_000;
        assert_eq!(
            (1..=5).map(minutes).collect::<Vec<_>>(),
            [10, 20, 40, 80, 120]
        );
        // Twelve waits of two hours are a day.
        let at_the_longest: Vec<u32> = (1..=40)
            .filter(|attempts| UnpricedHistory::wait_after(*attempts) == RETRY_LONGEST_MS)
            .collect();
        assert_eq!(at_the_longest, (5..=16).collect::<Vec<_>>());
        let waited: i64 = (1..=16).map(UnpricedHistory::wait_after).sum();
        assert_eq!(waited, 10 * 60_000 * (1 + 2 + 4 + 8) + DAY_MS);
        for attempts in [17, 18, 1_000, u32::MAX] {
            assert_eq!(UnpricedHistory::wait_after(attempts), DAY_MS, "{attempts}");
        }
    }

    #[test]
    fn what_a_gap_waits_for_depends_on_what_can_mend_it() {
        for gap in [Blocked, Unreachable, Refused, CutShort] {
            assert_eq!(gap.retry(), Retry::After, "{gap:?}");
        }
        assert_eq!(NoKey.retry(), Retry::WhenKeysChange);
        assert_eq!(Denied.retry(), Retry::WhenKeysChangeOrDaily);
        for gap in [NoKey, Denied] {
            assert!(gap.retry().waits_for_keys(), "{gap:?}");
        }
        for gap in [NotListed, StartsLate] {
            assert_eq!(gap.retry(), Retry::Never, "{gap:?}");
            assert!(!gap.is_retried(), "{gap:?}");
        }
        assert!(CutShort.begins_late() && StartsLate.begins_late() && !NotListed.begins_late());
    }

    #[test]
    fn a_failure_is_asked_about_again_after_a_longer_wait_each_time() {
        let list = [("btc", Unreachable)];
        let first = settle(None, &stretch(100, 150, &list), &["btc"], 1_000).unwrap();
        assert_eq!(
            (first.attempts, first.retry_at),
            (1, Some(1_000 + RETRY_FIRST_MS))
        );
        let second = settle(Some(&first), &stretch(100, 190, &list), &["btc"], 5_000).unwrap();
        assert_eq!(
            (second.attempts, second.retry_at),
            (2, Some(5_000 + 2 * RETRY_FIRST_MS))
        );
        assert_eq!((second.from, second.through), (100, 190));
    }

    #[test]
    fn a_gap_asking_cannot_mend_is_recorded_and_never_scheduled() {
        let rebuilt = stretch(100, 150, &[("btc", NotListed)]);
        let kept = settle(None, &rebuilt, &["btc"], 1_000).unwrap();
        assert_eq!(
            (kept.retry_at, kept.attempts, &kept.gaps),
            (None, 0, &gaps(&[("btc", NotListed)]))
        );
        assert!(!kept.is_due(i64::MAX));
        // However many rebuilds find it again, nothing is scheduled.
        let again = settle(Some(&kept), &rebuilt, &["btc"], 9_000).unwrap();
        assert_eq!(again, kept);
    }

    /// The keys as they stand now: Alpaca's is saved or not, and counted `revision` changes.
    fn keys_now(alpaca: bool, revision: u64) -> impl Fn(DataSource) -> Option<KeyState> {
        move |source| (source == DataSource::Alpaca).then_some(key_state(alpaca, revision))
    }

    /// The state of a key in the run these tests are in, and in another one.
    const RUN: u64 = 1;
    const ANOTHER_RUN: u64 = 2;

    fn key_state(configured: bool, revision: u64) -> KeyState {
        KeyState {
            configured,
            run: RUN,
            revision,
        }
    }

    /// A mark whose gap waits for Alpaca's key, which was `configured` when it was built, in a run
    /// that had counted `revision` changes.
    fn waiting_for_alpaca(configured: bool, revision: u64) -> UnpricedHistory {
        UnpricedHistory {
            gaps: gaps(&[("aapl", if configured { Denied } else { NoKey })]),
            keys: HashMap::from([(DataSource::Alpaca, key_state(configured, revision))]),
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_key_is_waited_for_not_asked_about_on_a_timer() {
        let mut rebuilt = stretch(100, 150, &[("aapl", NoKey)]);
        rebuilt.keys = HashMap::from([(DataSource::Alpaca, key_state(false, 0))]);
        let mut mark = settle(None, &rebuilt, &["aapl"], 1_000).unwrap();
        assert_eq!((mark.retry_at, mark.attempts), (None, 0));
        assert!(!mark.is_due(i64::MAX));
        // Nothing changed about the key, however often it is looked at: nothing is due.
        assert!(!mark.retry_for_keys(5_000, &keys_now(false, 0)));
        assert!(!mark.is_due(5_000));
        // A key saved makes it due at once, once.
        assert!(mark.retry_for_keys(5_000, &keys_now(true, 1)));
        assert!(mark.is_due(5_000));
        assert!(
            !mark.retry_for_keys(6_000, &keys_now(true, 2)),
            "already due"
        );
        // Asked and still without: waiting again.
        let mut again = stretch(100, 160, &[("aapl", NoKey)]);
        again.keys = HashMap::from([(DataSource::Alpaca, key_state(false, 2))]);
        let again = settle(Some(&mark), &again, &["aapl"], 6_000).unwrap();
        assert_eq!(again.retry_at, None);
    }

    #[test]
    fn a_refused_key_is_waited_for_and_asked_about_once_a_day() {
        let mut rebuilt = stretch(100, 150, &[("msft", Denied)]);
        rebuilt.keys = HashMap::from([(DataSource::Alpaca, key_state(true, 0))]);
        let mut mark = settle(None, &rebuilt, &["msft"], 1_000).unwrap();
        assert_eq!(
            (mark.retry_at, mark.attempts),
            (Some(1_000 + DAY_MS), 0),
            "the plan may be upgraded at the venue, and the key stays as it is"
        );
        assert!(!mark.is_due(1_000 + DAY_MS - 1) && mark.is_due(1_000 + DAY_MS));
        // A key replaced does not wait for the day.
        assert!(mark.retry_for_keys(5_000, &keys_now(true, 1)));
        assert_eq!(mark.retry_at, Some(5_000));
        // Asked and still refused: a day from then, however often it is.
        let mut again = stretch(100, 160, &[("msft", Denied)]);
        again.keys = HashMap::from([(DataSource::Alpaca, key_state(true, 1))]);
        let again = settle(Some(&mark), &again, &["msft"], 6_000).unwrap();
        assert_eq!((again.retry_at, again.attempts), (Some(6_000 + DAY_MS), 0));
    }

    #[test]
    fn a_wait_of_a_day_does_not_lengthen_the_pause_of_one_that_backs_off() {
        let list = [("msft", Denied), ("btc", Unreachable)];
        let first = settle(None, &stretch(100, 150, &list), &["msft", "btc"], 1_000).unwrap();
        assert_eq!(
            (first.attempts, first.retry_at),
            (1, Some(1_000 + RETRY_FIRST_MS)),
            "the shorter of the two"
        );
        // The venue recovers: only the plan is left, which starts the day's wait from nothing.
        let only_denied = stretch(100, 190, &[("msft", Denied)]);
        let next = settle(Some(&first), &only_denied, &["msft", "btc"], 5_000).unwrap();
        assert_eq!((next.attempts, next.retry_at), (0, Some(5_000 + DAY_MS)));
    }

    #[test]
    fn a_key_is_found_changed_by_being_saved_removed_or_saved_again() {
        let then = key_state(true, 3);
        assert!(!then.differs_from(key_state(true, 3)));
        assert!(then.differs_from(key_state(false, 4)), "removed");
        assert!(then.differs_from(key_state(true, 4)), "replaced");
        assert!(key_state(false, 0).differs_from(key_state(true, 1)));
    }

    #[test]
    fn a_count_of_another_run_is_nothing_in_this_one() {
        let in_this_run = |configured, revision| KeyState {
            run: ANOTHER_RUN,
            ..key_state(configured, revision)
        };
        // A run starts counting from 0: what an earlier run counted is not this run's, so the key
        // is as it was until this run replaces or removes it.
        let before = key_state(true, 7);
        assert!(!before.differs_from(in_this_run(true, 0)), "a launch");
        assert!(before.differs_from(in_this_run(true, 1)), "replaced");
        assert!(before.differs_from(in_this_run(false, 0)), "removed");
        // The same run keeps its count, so a state kept across a reload still tells.
        assert!(!before.differs_from(key_state(true, 7)));
        assert!(before.differs_from(key_state(true, 8)));
    }

    #[test]
    fn a_key_refused_before_a_restart_and_replaced_after_it_wakes_the_mark() {
        let written = serde_json::to_string(&waiting_for_alpaca(true, 7)).unwrap();
        let read: UnpricedHistory = serde_json::from_str(&written).unwrap();
        let new_run = |revision| {
            move |source| {
                (source == DataSource::Alpaca).then_some(KeyState {
                    run: ANOTHER_RUN,
                    ..key_state(true, revision)
                })
            }
        };
        assert!(!read.wakes_for_keys(9, &new_run(0)), "the app starting");
        assert!(
            read.wakes_for_keys(9, &new_run(1)),
            "a key saved in the new run"
        );
        assert!(
            !read.wakes_for_keys(9, &keys_now(true, 7)),
            "read back in the run that wrote it, nothing changed"
        );
        assert!(read.wakes_for_keys(9, &keys_now(true, 8)));
    }

    #[test]
    fn a_mark_that_knew_no_run_still_decodes_and_counts_from_where_a_run_starts() {
        let read: UnpricedHistory = serde_json::from_str(
            r#"{"from":1,"gaps":{"aapl":"denied"},"keys":{"alpaca":{"configured":true}}}"#,
        )
        .unwrap();
        assert!(!read.wakes_for_keys(9, &keys_now(true, 0)));
        assert!(read.wakes_for_keys(9, &keys_now(true, 1)));
    }

    #[test]
    fn the_app_starting_or_the_key_of_another_provider_does_not_wake_a_mark() {
        let denied = waiting_for_alpaca(true, 0);
        assert!(!denied.wakes_for_keys(9, &keys_now(true, 0)), "a launch");
        let other = |source| (source == DataSource::Oanda).then(|| key_state(true, 5));
        assert!(!denied.wakes_for_keys(9, &other), "another provider's key");
        assert!(!denied.wakes_for_keys(9, &|_| None), "a source with no key");
        assert!(
            denied.wakes_for_keys(9, &keys_now(false, 0)),
            "removed since"
        );
        // Not waiting for a key at all: a key changes nothing.
        let mut unlisted = waiting_for_alpaca(false, 0);
        unlisted.gaps = gaps(&[("old", NotListed)]);
        assert!(!unlisted.wakes_for_keys(9, &keys_now(true, 1)));
    }

    #[test]
    fn a_saved_key_brings_forward_a_wait_for_the_clock_and_leaves_other_marks_alone() {
        let saved = keys_now(true, 1);
        let mut waiting = waiting_for_alpaca(false, 0);
        waiting.gaps.insert("b".to_owned(), Unreachable);
        waiting.retry_at = Some(9_000);
        assert!(waiting.retry_for_keys(5_000, &saved));
        assert_eq!(waiting.retry_at, Some(5_000));
        let mut only_clock = mark(1, &[("b", Unreachable)], Some(9_000), 1);
        assert!(!only_clock.retry_for_keys(5_000, &saved));
        assert_eq!(only_clock.retry_at, Some(9_000));
        let mut only_listing = mark(1, &[("c", NotListed)], None, 0);
        assert!(!only_listing.retry_for_keys(5_000, &saved));
    }

    #[test]
    fn the_keys_a_mark_waits_for_are_those_of_the_gaps_that_wait_for_one() {
        let mut rebuilt = stretch(100, 150, &[("aapl", NoKey)]);
        rebuilt.keys = HashMap::from([(DataSource::Alpaca, key_state(false, 0))]);
        let first = settle(None, &rebuilt, &["aapl"], 0).unwrap();
        // A later stretch with a gap of its own for another provider keeps both.
        let mut later = stretch(200, 250, &[("eur", Denied)]);
        later.keys = HashMap::from([(DataSource::Oanda, key_state(true, 0))]);
        let both = settle(Some(&first), &later, &["aapl", "eur"], 0).unwrap();
        assert_eq!(both.keys.len(), 2);
        // Priced, nothing waits for a key any more.
        let healed = settle(
            Some(&both),
            &stretch(100, 300, &[("eur", Unreachable)]),
            &["aapl", "eur"],
            0,
        )
        .unwrap();
        assert!(healed.keys.is_empty());
    }

    #[test]
    fn a_key_nothing_waits_for_any_more_is_forgotten() {
        let mut rebuilt = stretch(100, 150, &[("aapl", NoKey), ("eur", Denied)]);
        rebuilt.keys = HashMap::from([
            (DataSource::Alpaca, key_state(false, 0)),
            (DataSource::Oanda, key_state(true, 0)),
        ]);
        let both = settle(None, &rebuilt, &["aapl", "eur"], 0).unwrap();
        assert_eq!(both.keys.len(), 2);
        // A later stretch leaves the earlier gaps in place, but the Oanda asset left the ledger
        // (a remap): nothing waits for its key.
        let later = stretch(200, 250, &[]);
        let alpaca = settle(Some(&both), &later, &["aapl"], 0).unwrap();
        assert_eq!(
            alpaca.keys,
            HashMap::from([(DataSource::Alpaca, key_state(false, 0))])
        );
        // The asset is still there, but a later stretch found a gap of another kind for it.
        let mut down = stretch(200, 250, &[("aapl", Unreachable)]);
        down.keys = HashMap::new();
        let oanda = settle(Some(&both), &down, &["aapl", "eur"], 0).unwrap();
        assert_eq!(
            oanda.keys,
            HashMap::from([(DataSource::Oanda, key_state(true, 0))])
        );
        assert_eq!(
            oanda.keys_waited_for().collect::<Vec<_>>(),
            [DataSource::Oanda]
        );
    }

    #[test]
    fn what_a_wait_began_with_is_not_overwritten_by_a_later_stretch() {
        // The key was missing when the earlier stretch was built; it is saved by the time a later
        // day is built, and that wake-up could not be stored. The later stretch must not hide it.
        let mut rebuilt = stretch(100, 150, &[("aapl", NoKey)]);
        rebuilt.keys = HashMap::from([(DataSource::Alpaca, key_state(false, 0))]);
        let first = settle(None, &rebuilt, &["aapl"], 0).unwrap();
        let mut later = stretch(200, 250, &[("msft", NoKey)]);
        later.keys = HashMap::from([(DataSource::Alpaca, key_state(true, 1))]);
        let both = settle(Some(&first), &later, &["aapl", "msft"], 0).unwrap();
        assert_eq!(
            both.keys,
            HashMap::from([(DataSource::Alpaca, key_state(false, 0))])
        );
        assert!(both.wakes_for_keys(9, &keys_now(true, 1)));
    }

    #[test]
    fn a_blocked_venue_is_asked_again_with_growing_waits() {
        let mark = settle(None, &stretch(1, 2, &[("gate:X", Blocked)]), &["gate:X"], 0).unwrap();
        assert_eq!(mark.retry_at, Some(RETRY_FIRST_MS));
    }

    #[test]
    fn pricing_everything_from_the_gaps_start_leaves_nothing() {
        let previous = mark(100, &[("btc", Unreachable)], Some(5), 3);
        assert_eq!(
            settle(Some(&previous), &stretch(100, 150, &[]), &["btc"], 9),
            None
        );
        assert_eq!(
            settle(Some(&previous), &stretch(50, 150, &[]), &["btc"], 9),
            None
        );
    }

    #[test]
    fn a_later_stretch_keeps_the_earlier_gap_and_its_schedule() {
        let previous = mark(100, &[("btc", Unreachable)], Some(5), 3);
        // Priced only later days: nothing about the earlier ones changed, but the stretch reached
        // further.
        let kept = settle(Some(&previous), &stretch(200, 250, &[]), &["btc"], 9).unwrap();
        assert_eq!(
            (kept.from, kept.retry_at, kept.attempts, kept.through),
            (100, Some(5), 3, 250)
        );
        // A permanent gap of its own is added, and the earlier one is still asked about.
        let merged = settle(
            Some(&previous),
            &stretch(200, 250, &[("eth", NotListed)]),
            &["btc", "eth"],
            9,
        )
        .unwrap();
        assert_eq!(
            merged.gaps,
            gaps(&[("btc", Unreachable), ("eth", NotListed)])
        );
        assert_eq!((merged.retry_at, merged.attempts), (Some(5), 3));
    }

    #[test]
    fn a_later_stretch_does_not_postpone_what_an_earlier_one_waits_to_ask_again() {
        // BTC has failed four times, and is asked again in an hour.
        let hour = 60 * 60_000;
        let previous = mark(100, &[("btc", Unreachable)], Some(1_000 + hour), 4);
        // A rebuild of the new day finds only a refused key: its own wait is a day, and the
        // earlier gap keeps the wait and the backoff it had, however many days do this.
        let mut next = previous.clone();
        for day in 1..=3 {
            let now = 1_000 + day * 1_000;
            next = settle(
                Some(&next),
                &stretch(200 + day, now, &[("msft", Denied)]),
                &["btc", "msft"],
                now,
            )
            .unwrap();
            assert_eq!(
                (next.attempts, next.retry_at),
                (4, Some(1_000 + hour)),
                "day {day}"
            );
        }
        // A rebuild of the new day that finds the same gap again has just asked about it: one
        // more failure, and the wait starts from now.
        let again = settle(
            Some(&previous),
            &stretch(200, 5_000, &[("btc", Unreachable)]),
            &["btc"],
            5_000,
        )
        .unwrap();
        assert_eq!(
            (again.attempts, again.retry_at),
            (5, Some(5_000 + RETRY_LONGEST_MS))
        );
        // What waits a day and is not found again keeps its day, not another one.
        let denied = mark(100, &[("msft", Denied)], Some(10_000 + DAY_MS), 0);
        let later = settle(
            Some(&denied),
            &stretch(200, 20_000, &[("eur", Denied)]),
            &["msft", "eur"],
            20_000,
        )
        .unwrap();
        assert_eq!(later.retry_at, Some(10_000 + DAY_MS));
    }

    #[test]
    fn a_stretch_that_reaches_a_moment_to_come_has_reached_nothing_yet() {
        let day = crate::model::portfolio::history::DAY_MS;
        let ahead = UnpricedHistory {
            from: 100,
            through: 10 * day + 5_000,
            basis: 7,
            gaps: gaps(&[("old", NotListed)]),
            ..Default::default()
        };
        // A clock set ahead built it, and was put right: the same day, but not yet.
        let now = 10 * day + 1_000;
        assert!(!ahead.has_tried(150, 7, now, 0));
        assert!(ahead.standing_unlisted(100, 7, now, 0).is_empty());
        assert!(ahead.has_tried(150, 7, ahead.through, 0), "from then on");
        assert_eq!(ahead.standing_unlisted(100, 7, ahead.through, 0).len(), 1);
    }

    #[test]
    fn a_venue_that_failed_is_asked_once_more_by_each_new_run_whatever_the_wait() {
        let list = [("btc", Unreachable)];
        let mut rebuilt = stretch(100, 150, &list);
        rebuilt.run = 7;
        let mut mark = settle(None, &rebuilt, &["btc"], 1_000).unwrap();
        assert_eq!((mark.run, mark.attempts), (7, 1));
        let waiting = mark.retry_at;
        assert!(!mark.wakes_for_run(2_000, 7), "the run that asked");
        assert!(!mark.retry_for_run(2_000, 7));
        assert_eq!(mark.retry_at, waiting);
        // The app starts again: the venue may be well, so ask now, and keep counting.
        assert!(mark.wakes_for_run(2_000, 8));
        assert!(mark.retry_for_run(2_000, 8));
        assert!(mark.is_due(2_000));
        assert!(!mark.wakes_for_run(2_000, 8), "already due");
        let mut again = stretch(100, 3_000, &list);
        again.run = 8;
        let again = settle(Some(&mark), &again, &["btc"], 3_000).unwrap();
        assert_eq!((again.run, again.attempts), (8, 2), "the backoff goes on");
        assert!(!again.wakes_for_run(4_000, 8), "once per run");
        // A mark an older version wrote did not know its run, and is asked once too.
        assert!(mark_without_a_run().wakes_for_run(0, 8));
    }

    fn mark_without_a_run() -> UnpricedHistory {
        mark(1, &[("btc", Refused)], Some(i64::MAX), 3)
    }

    #[test]
    fn only_gaps_the_clock_can_mend_are_asked_by_a_new_run() {
        for gap in [Blocked, Unreachable, Refused, CutShort] {
            assert!(
                mark(1, &[("a", gap)], Some(9_000), 1).wakes_for_run(0, 5),
                "{gap:?}"
            );
        }
        for gap in [NoKey, Denied, NotListed, StartsLate] {
            assert!(
                !mark(1, &[("a", gap)], Some(9_000), 1).wakes_for_run(0, 5),
                "{gap:?}"
            );
        }
    }

    #[test]
    fn a_later_stretch_that_did_not_ask_about_a_gap_leaves_its_run_alone() {
        let mut first = stretch(100, 150, &[("btc", Unreachable)]);
        first.run = 7;
        let first = settle(None, &first, &["btc"], 1_000).unwrap();
        // A new day's rebuild in another run finds only a refused key.
        let mut later = stretch(200, 250, &[("msft", Denied)]);
        later.run = 8;
        let kept = settle(Some(&first), &later, &["btc", "msft"], 2_000).unwrap();
        assert_eq!(kept.run, 7, "BTC was not asked about in run 8");
        assert!(kept.wakes_for_run(3_000, 8));
    }

    #[test]
    fn a_stretch_asks_to_be_looked_at_when_it_is_due_and_when_the_day_is_new() {
        let through = 3 * DAY_MS + 5_000;
        let mut waiting = mark(1, &[("btc", Unreachable)], Some(through + 600_000), 1);
        waiting.through = through;
        let now = through + 1_000;
        assert_eq!(waiting.next_wake(now, 0), Some(through + 600_000));
        // Not before the day's end, if that comes first.
        waiting.retry_at = Some(through + 2 * DAY_MS);
        assert_eq!(waiting.next_wake(now, 0), Some(4 * DAY_MS));
        // What is past is not waited for.
        assert_eq!(waiting.next_wake(5 * DAY_MS, 0), Some(through + 2 * DAY_MS));
        assert_eq!(waiting.next_wake(through + 3 * DAY_MS, 0), None);
        // A stretch with nothing to wait for on the clock still ends with its day.
        let recorded = UnpricedHistory {
            through,
            ..mark(1, &[("old", NotListed)], None, 0)
        };
        assert_eq!(recorded.next_wake(now, 0), Some(4 * DAY_MS));
    }

    #[test]
    fn a_stretch_that_began_before_the_first_transaction_begins_there() {
        let previous = mark(100, &[("btc", Unreachable)], Some(5), 3);
        let first = Some(300);
        let settle_with = |from| {
            UnpricedHistory::settle(
                Some(&previous),
                &stretch(from, 400, &[("btc", Unreachable)]),
                &held(&["btc"]),
                7,
                first,
                9,
            )
            .unwrap()
        };
        // Rebuilt from the first transaction, it is not a later stretch: it replaces the mark.
        let replaced = settle_with(300);
        assert_eq!((replaced.from, replaced.attempts), (300, 4));
        // A later one still is, and begins at the first transaction.
        let later = settle_with(500);
        assert_eq!((later.from, later.attempts), (300, 4));
        // The mark, read as it was stored, never names a moment past what calendars can do sums on.
        let corrupt: UnpricedHistory = serde_json::from_str(
            r#"{"from":9223372036854775807,"through":-9223372036854775808,"retry_at":9223372036854775807}"#,
        )
        .unwrap();
        assert_eq!(corrupt.from, LAST_MOMENT_MS);
        assert_eq!(corrupt.through, -LAST_MOMENT_MS);
        assert_eq!(corrupt.retry_at, Some(LAST_MOMENT_MS));
        assert!(!corrupt.has_tried(0, 0, 0, 3_600));
    }

    #[test]
    fn a_gap_of_an_asset_that_left_the_ledger_is_dropped() {
        let previous = mark(100, &[("btc", NotListed), ("eth", Unreachable)], Some(5), 2);
        let none = stretch(200, 250, &[]);
        // BTC was remapped away: only ETH is left to price, and it keeps its schedule.
        let eth = settle(Some(&previous), &none, &["eth", "sol"], 9).unwrap();
        assert_eq!(
            (eth.gaps, eth.retry_at, eth.attempts),
            (gaps(&[("eth", Unreachable)]), Some(5), 2)
        );
        // Both are gone.
        assert_eq!(settle(Some(&previous), &none, &["sol"], 9), None);
        // Only a permanent gap is left: the schedule goes with the asset that had it.
        let btc = settle(Some(&previous), &none, &["btc"], 9).unwrap();
        assert_eq!(
            (btc.gaps, btc.retry_at, btc.attempts),
            (gaps(&[("btc", NotListed)]), None, 0)
        );
    }

    #[test]
    fn the_day_candles_begin_is_kept_with_the_gap_it_belongs_to() {
        let mut late = stretch(100, 150, &[("btc", StartsLate), ("eth", CutShort)]);
        late.priced_from = [("btc".to_owned(), 90), ("eth".to_owned(), 95)].into();
        let first = settle(None, &late, &["btc", "eth"], 0).unwrap();
        assert_eq!(first.priced_from.len(), 2);
        // A later stretch that priced BTC keeps its earlier gap and day; ETH, now unlisted, has no
        // day to name any more.
        let later = stretch(200, 250, &[("eth", NotListed)]);
        let next = settle(Some(&first), &later, &["btc", "eth"], 0).unwrap();
        assert_eq!(next.gaps, gaps(&[("btc", StartsLate), ("eth", NotListed)]));
        assert_eq!(next.priced_from, BTreeMap::from([("btc".to_owned(), 90)]));
    }

    #[test]
    fn an_unlisted_market_a_later_stretch_priced_is_asked_for_once_more() {
        let previous = mark(
            100,
            &[("old", NotListed), ("btc", Unreachable)],
            Some(900),
            2,
        );
        let mut later = stretch(200, 250, &[]);
        later.priced = ["old".to_owned()].into();
        let doubted = settle(Some(&previous), &later, &["old", "btc"], 500).unwrap();
        assert_eq!(
            doubted.retry_at,
            Some(500),
            "due now, sooner than the clock's"
        );
        assert_eq!(doubted.attempts, 2, "a doubt is not a failed attempt");
        assert_eq!(doubted.gaps, previous.gaps, "until it is asked, it stands");
        assert_eq!(
            doubted.doubts,
            BTreeMap::from([("old".to_owned(), Doubt::Pending)])
        );
        assert!(doubted.is_due(500));
        // A market that begins late says nothing about its older days by pricing the new ones.
        let late = mark(100, &[("new", StartsLate)], None, 0);
        let mut later = stretch(200, 250, &[]);
        later.priced = ["new".to_owned()].into();
        let mut late_since = late.clone();
        late_since.priced_from.insert("new".to_owned(), 150);
        let kept = settle(Some(&late_since), &later, &["new"], 500).unwrap();
        assert_eq!(kept.retry_at, None);
        // The stretch that is asked again replaces the doubted gap.
        let mut again = stretch(100, 600, &[]);
        again.priced = ["old".to_owned(), "btc".to_owned()].into();
        assert_eq!(settle(Some(&doubted), &again, &["old", "btc"], 600), None);
    }

    #[test]
    fn a_doubt_that_was_asked_once_is_not_raised_again_for_the_same_market() {
        let previous = mark(100, &[("old", NotListed)], None, 0);
        let mut later = stretch(200, 250, &[]);
        later.priced = ["old".to_owned()].into();
        let doubted = settle(Some(&previous), &later, &["old"], 500).unwrap();
        assert_eq!(doubted.retry_at, Some(500));
        // Asked again from where it began, the venue still does not list it: the answer stands.
        let spent = settle(
            Some(&doubted),
            &stretch(100, 600, &[("old", NotListed)]),
            &["old"],
            600,
        )
        .unwrap();
        assert_eq!(
            spent.doubts,
            BTreeMap::from([("old".to_owned(), Doubt::Spent)])
        );
        assert_eq!(spent.retry_at, None, "waiting for nothing");
        // However many later days price it, it is not asked about again.
        let mut next_day = stretch(700, 750, &[]);
        next_day.priced = ["old".to_owned()].into();
        let after = settle(Some(&spent), &next_day, &["old"], 800).unwrap();
        assert_eq!(after.retry_at, None);
        assert_eq!(after.doubts, spent.doubts, "spent, still");
        // A market that is listed after all is forgotten, and a doubt may be raised anew.
        assert_eq!(
            settle(Some(&spent), &stretch(100, 900, &[]), &["old"], 900),
            None
        );
    }

    #[test]
    fn a_pending_doubt_stays_due_until_the_stretch_it_doubts_is_asked_for() {
        let previous = mark(100, &[("old", NotListed)], None, 0);
        let mut later = stretch(200, 250, &[]);
        later.priced = ["old".to_owned()].into();
        let doubted = settle(Some(&previous), &later, &["old"], 500).unwrap();
        // The new day's own rebuild comes before the old stretch is asked for.
        let day_after = settle(Some(&doubted), &stretch(300, 350, &[]), &["old"], 520).unwrap();
        assert_eq!(day_after.retry_at, Some(520), "still due");
        assert_eq!(day_after.doubts, doubted.doubts);
    }

    #[test]
    fn a_rebuild_of_the_very_stretch_need_not_ask_again_about_an_unlisted_market() {
        let mut previous = mark(
            100,
            &[
                ("old", NotListed),
                ("doubted", NotListed),
                ("btc", Unreachable),
            ],
            Some(900),
            1,
        );
        previous.basis = 7;
        previous.doubts = BTreeMap::from([("doubted".to_owned(), Doubt::Pending)]);
        let day = crate::model::portfolio::history::DAY_MS;
        previous.through = 3 * day + 5_000;
        let today = previous.through + 1_000;
        let standing = |from, basis| previous.standing_unlisted(from, basis, today, 0);
        assert_eq!(standing(100, 7), BTreeSet::from(["old".to_owned()]));
        assert!(standing(100, 8).is_empty(), "other transactions");
        assert!(
            standing(200, 7).is_empty(),
            "a later stretch asks, so a listing is noticed"
        );
        assert!(standing(50, 7).is_empty(), "days it did not ask about");
        assert!(
            previous
                .standing_unlisted(100, 7, today + day, 0)
                .is_empty(),
            "the verdict is of the day it was given: a new day asks"
        );
        // The day is the person's own: 21:00 UTC is already the next day in UTC+3.
        let midnight = 4 * day - 3 * 3_600_000;
        previous.through = midnight - 1_000;
        assert_eq!(previous.standing_unlisted(100, 7, midnight, 0).len(), 1);
        assert!(
            previous
                .standing_unlisted(100, 7, midnight, 3 * 3_600)
                .is_empty()
        );
        previous.through = 3 * day + 5_000;
        previous.doubts.insert("doubted".to_owned(), Doubt::Spent);
        assert_eq!(
            previous.standing_unlisted(100, 7, today, 0),
            BTreeSet::from(["old".to_owned(), "doubted".to_owned()])
        );
    }

    #[test]
    fn a_stretch_was_tried_for_the_transactions_it_was_built_from_until_the_mark_is_due() {
        let through = 3 * crate::model::portfolio::history::DAY_MS + 5_000;
        let mark = UnpricedHistory {
            from: 100,
            through,
            basis: 7,
            retry_at: Some(through + 1_000),
            gaps: gaps(&[("btc", Unreachable)]),
            ..Default::default()
        };
        let now = through + 999;
        assert!(mark.has_tried(100, 7, now, 0) && mark.has_tried(through, 7, now, 0));
        assert!(!mark.has_tried(99, 7, now, 0), "before the stretch");
        assert!(!mark.has_tried(150, 8, now, 0), "other transactions");
        assert!(!mark.has_tried(150, 7, through + 1_000, 0), "due");
        let waiting_for_a_change = UnpricedHistory {
            retry_at: None,
            ..mark.clone()
        };
        assert!(waiting_for_a_change.has_tried(150, 7, now, 0));
        // Not on the day after: the stretch did not reach it, and the market may be priced on it.
        let next_day = through + crate::model::portfolio::history::DAY_MS;
        assert!(!waiting_for_a_change.has_tried(150, 7, next_day, 0));
        // The day is the person's own: 21:00 UTC is already the next day in UTC+3.
        let midnight = 4 * crate::model::portfolio::history::DAY_MS - 3 * 3_600_000;
        let before_midnight = UnpricedHistory {
            through: midnight - 1_000,
            ..waiting_for_a_change
        };
        assert!(before_midnight.has_tried(150, 7, midnight, 0));
        assert!(!before_midnight.has_tried(150, 7, midnight, 3 * 3_600));
    }

    #[test]
    fn a_marks_older_shapes_still_read() {
        // The first shape: a list of keys and a time.
        let old = r#"{"from":86400000,"assets":["binance:BTCUSDT"],"retry_at":600000}"#;
        let read: UnpricedHistory = serde_json::from_str(old).unwrap();
        assert_eq!(read.from, 86_400_000);
        assert!(read.gaps.is_empty() && read.attempts == 0);
        assert!(read.is_due(600_000) && !read.is_due(599_999));
        assert!(
            !read.has_tried(86_400_000, 7, 0, 0),
            "built from no transactions it can name"
        );
        // The second: reasons without the day a late market begins, or the transactions.
        let older = r#"{"from":5,"gaps":{"a":"starts_late","b":"cut_short","c":"unreachable"},
            "retry_at":9,"attempts":1}"#;
        let read: UnpricedHistory = serde_json::from_str(older).unwrap();
        assert_eq!(
            read.gaps,
            gaps(&[("c", Unreachable)]),
            "no day to name for a and b"
        );
        assert_eq!((read.retry_at, read.attempts, read.basis), (Some(9), 1, 0));
        assert!(read.keys.is_empty() && read.doubts.is_empty());
        // The current one round-trips.
        let current = UnpricedHistory {
            from: 1,
            gaps: gaps(&[("a", StartsLate), ("b", NoKey)]),
            priced_from: [("a".to_owned(), 0)].into(),
            retry_at: None,
            attempts: 0,
            basis: 9,
            through: 3,
            run: 4,
            keys: HashMap::from([(DataSource::Alpaca, key_state(true, 0))]),
            doubts: BTreeMap::from([("b".to_owned(), Doubt::Spent)]),
        };
        let written = serde_json::to_string(&current).unwrap();
        assert_eq!(
            serde_json::from_str::<UnpricedHistory>(&written).unwrap(),
            current
        );
        // What a key was counted at is written with the run that counted it, so the next run
        // can tell it is not its own.
        let counted = UnpricedHistory {
            keys: HashMap::from([(DataSource::Alpaca, key_state(true, 4))]),
            ..current
        };
        let read: UnpricedHistory =
            serde_json::from_str(&serde_json::to_string(&counted).unwrap()).unwrap();
        assert_eq!(read, counted);
    }

    fn asset(key: &str, symbol: &str, source: DataSource) -> PortfolioAsset {
        PortfolioAsset {
            key: key.into(),
            symbol: symbol.into(),
            name: symbol.into(),
            source,
            quote_currency: PortfolioCurrency::Usd,
            metadata: Default::default(),
        }
    }

    fn buy(id: u64, portfolio_id: u64, asset: PortfolioAsset) -> PortfolioTransaction {
        PortfolioTransaction {
            id,
            portfolio_id,
            asset,
            kind: PortfolioTransactionType::Buy,
            quantity: 1.0,
            price: Some(1.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn holding(asset: PortfolioAsset) -> PortfolioHolding {
        PortfolioHolding {
            asset,
            quantity: 1.0,
            cost_basis: 1.0,
            average_cost: 1.0,
            realized_pnl: 0.0,
            current_price: None,
            previous_day_price: None,
            current_value: None,
            unrealized_pnl: None,
            allocation: 0.0,
            is_price_stale: false,
        }
    }

    #[test]
    fn unpriced_assets_come_by_reason_then_ticker_and_only_for_the_portfolios_in_view() {
        let binance = asset("binance:BTCUSDT", "BTC/USDT", DataSource::Binance);
        let coinbase = asset("coinbase:BTC-USD", "BTC/USD", DataSource::Coinbase);
        let alpaca = asset("alpaca:AAPL", "AAPL", DataSource::Alpaca);
        let mut ledger = PortfolioLedgerSnapshot {
            transactions: vec![
                buy(1, 1, binance.clone()),
                buy(2, 1, coinbase),
                buy(3, 1, alpaca),
                buy(
                    4,
                    2,
                    asset("binance:ETHUSDT", "ETH/USDT", DataSource::Binance),
                ),
            ],
            ..Default::default()
        };
        ledger.unpriced_history.insert(
            1,
            mark(
                0,
                &[
                    ("binance:BTCUSDT", NotListed),
                    ("coinbase:BTC-USD", Unreachable),
                    ("alpaca:AAPL", NoKey),
                ],
                Some(1),
                1,
            ),
        );
        ledger
            .unpriced_history
            .insert(2, mark(0, &[("binance:ETHUSDT", Unreachable)], Some(1), 1));

        let open = [holding(binance)];
        let listed = |ids: &[u64]| -> Vec<(String, HistoryGap, bool)> {
            unpriced_assets(&ledger, &ids.iter().copied().collect(), &open)
                .into_iter()
                .map(|found| (found.asset.key, found.gap, found.is_held))
                .collect()
        };
        assert_eq!(
            listed(&[1]),
            [
                ("alpaca:AAPL".to_owned(), NoKey, false),
                ("coinbase:BTC-USD".to_owned(), Unreachable, false),
                ("binance:BTCUSDT".to_owned(), NotListed, true),
            ]
        );
        assert_eq!(listed(&[2]).len(), 1);
        assert!(listed(&[3]).is_empty());
    }

    #[test]
    fn an_asset_two_portfolios_leave_out_is_listed_once_by_the_reason_that_comes_first() {
        let btc = asset("binance:BTCUSDT", "BTC/USDT", DataSource::Binance);
        let mut ledger = PortfolioLedgerSnapshot {
            transactions: vec![buy(1, 1, btc.clone()), buy(2, 2, btc)],
            ..Default::default()
        };
        for (id, gap) in [(1, NotListed), (2, NoKey)] {
            ledger
                .unpriced_history
                .insert(id, mark(0, &[("binance:BTCUSDT", gap)], None, 0));
        }
        let found = unpriced_assets(&ledger, &HashSet::from([1, 2]), &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].gap, NoKey);
    }

    #[test]
    fn an_asset_is_dated_by_the_portfolio_whose_reason_comes_first() {
        let btc = asset("binance:BTCUSDT", "BTC/USDT", DataSource::Binance);
        let mut ledger = PortfolioLedgerSnapshot {
            transactions: vec![buy(1, 1, btc.clone()), buy(2, 2, btc)],
            ..Default::default()
        };
        ledger
            .unpriced_history
            .insert(1, mark(0, &[("binance:BTCUSDT", Unreachable)], Some(1), 1));
        let mut late = mark(0, &[("binance:BTCUSDT", StartsLate)], None, 0);
        late.priced_from.insert("binance:BTCUSDT".to_owned(), 30);
        ledger.unpriced_history.insert(2, late);
        let found = unpriced_assets(&ledger, &HashSet::from([1, 2]), &[]);
        assert_eq!((found[0].gap, found[0].since), (Unreachable, None));
        // The same, whichever portfolio is met first.
        let found = unpriced_assets(&ledger, &HashSet::from([2, 1]), &[]);
        assert_eq!((found[0].gap, found[0].since), (Unreachable, None));
    }

    #[test]
    fn an_asset_that_begins_late_is_dated_by_the_later_day() {
        let btc = asset("binance:BTCUSDT", "BTC/USDT", DataSource::Binance);
        let mut ledger = PortfolioLedgerSnapshot {
            transactions: vec![buy(1, 1, btc.clone()), buy(2, 2, btc)],
            ..Default::default()
        };
        for (id, day) in [(1, 10), (2, 30)] {
            let mut late = mark(0, &[("binance:BTCUSDT", StartsLate)], None, 0);
            late.priced_from.insert("binance:BTCUSDT".to_owned(), day);
            ledger.unpriced_history.insert(id, late);
        }
        let found = unpriced_assets(&ledger, &HashSet::from([1, 2]), &[]);
        assert_eq!(found[0].since, Some(30));
    }
}
