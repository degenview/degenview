//! What a stretch of stored portfolio history leaves out, and when it is asked for again.
//!
//! A rebuild that could not price an asset stores the stretch without it and keeps an
//! [`UnpricedHistory`] mark, so the gap is shown, and filled in once the prices come, after a
//! restart too. The mark says why each asset is missing ([`HistoryGap`]) and which transactions
//! the stretch was built from, so `history::rebuild_start` does not ask for it again before there
//! is a reason to: a pause that passed, a key that was saved, or a change to the ledger.

use super::history::RebuiltHistory;
use super::{PortfolioAsset, PortfolioHolding, PortfolioLedgerSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// The first wait before a gap is asked for again.
pub const RETRY_FIRST_MS: i64 = 10 * 60_000;
/// The longest wait: a long outage is asked about this often.
pub const RETRY_LONGEST_MS: i64 = 2 * 60 * 60_000;

/// What makes asking for a gap again worthwhile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    /// A pause: the venue may recover, or stop refusing a client that asked too often.
    After,
    /// The person saving an API key; no pause mends it.
    WhenKeysChange,
    /// Nothing that can be known: the gap is only reported.
    Never,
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
            Self::NoKey | Self::Denied => Retry::WhenKeysChange,
            Self::Blocked | Self::Unreachable | Self::Refused | Self::CutShort => Retry::After,
            Self::NotListed | Self::StartsLate => Retry::Never,
        }
    }

    /// Whether asking again may fill the gap in, which is whether it is worth the requests.
    pub fn is_retried(self) -> bool {
        self.retry() != Retry::Never
    }

    /// Whether the asset has prices, but only from a day on: the days it was held before are
    /// left out.
    pub fn begins_late(self) -> bool {
        matches!(self, Self::CutShort | Self::StartsLate)
    }
}

/// A stretch of stored history that leaves out assets (see [`HistoryGap`]). The stretch is rebuilt
/// again from `from` when `retry_at` comes, until a rebuild prices every asset; see
/// `history::rebuild_start`.
///
/// A mark an older version wrote has no `basis` and no `through`, so it never says its stretch was
/// tried, and a gap of an asset that begins late has no day to name: it is dropped when read, and
/// the next rebuild of the stretch writes it again.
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
    /// How many rebuilds in a row left a gap that waits for the clock, which sets the wait.
    pub attempts: u32,
    /// [`transactions_fingerprint`](super::history::transactions_fingerprint) of the portfolio's
    /// transactions the stretch was last built from.
    pub basis: u64,
    /// When the stretch was last built: it reached this moment, no later.
    pub through: i64,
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
}

impl From<StoredMark> for UnpricedHistory {
    fn from(stored: StoredMark) -> Self {
        let mut gaps = stored.gaps;
        gaps.retain(|key, gap| !gap.begins_late() || stored.priced_from.contains_key(key));
        Self {
            from: stored.from,
            gaps,
            priced_from: stored.priced_from,
            retry_at: stored.retry_at,
            attempts: stored.attempts,
            basis: stored.basis,
            through: stored.through,
        }
    }
}

impl UnpricedHistory {
    /// The wait after the `attempts`-th failed rebuild: ten minutes, doubling up to two hours.
    pub fn wait_after(attempts: u32) -> i64 {
        let doublings = attempts.saturating_sub(1).min(16);
        (RETRY_FIRST_MS << doublings).min(RETRY_LONGEST_MS)
    }

    fn waits_for_the_clock(gaps: &BTreeMap<String, HistoryGap>) -> bool {
        gaps.values().any(|gap| gap.retry() == Retry::After)
    }

    /// What is left unpriced once `rebuilt` replaces the stored stretch, given the mark before
    /// (`previous`), the keys of the assets the portfolio still has transactions of (`held`) and
    /// the fingerprint of its transactions (`basis`).
    ///
    /// A stretch that starts at or before the previous one replaces it; one that starts later
    /// keeps the earlier days' gaps, but only for assets still in the ledger: a remapped or
    /// deleted one leaves nothing to price. Each rebuild that leaves a gap that waits for the
    /// clock waits longer than the one before. A later stretch that priced an asset an earlier one
    /// found unlisted is evidence the verdict was wrong, so the earlier stretch is asked for once
    /// more.
    pub fn settle(
        previous: Option<&Self>,
        rebuilt: &RebuiltHistory,
        held: &HashSet<&str>,
        basis: u64,
        now_ms: i64,
    ) -> Option<Self> {
        let earlier = previous.filter(|previous| previous.from < rebuilt.from);
        let mut gaps: BTreeMap<String, HistoryGap> = earlier
            .map(|earlier| {
                earlier
                    .gaps
                    .iter()
                    .filter(|(key, _)| held.contains(key.as_str()))
                    .map(|(key, gap)| (key.clone(), *gap))
                    .collect()
            })
            .unwrap_or_default();
        let doubted = gaps
            .iter()
            .any(|(key, gap)| *gap == HistoryGap::NotListed && rebuilt.priced.contains(key));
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
        if gaps.is_empty() {
            return None;
        }
        let (attempts, retry_at) = if Self::waits_for_the_clock(&rebuilt.gaps) {
            let attempts = previous.map_or(0, |previous| previous.attempts) + 1;
            (attempts, Some(now_ms + Self::wait_after(attempts)))
        } else if Self::waits_for_the_clock(&gaps) {
            earlier.map_or((0, None), |earlier| (earlier.attempts, earlier.retry_at))
        } else {
            (0, None)
        };
        let retry_at = if doubted {
            Some(retry_at.map_or(now_ms, |at| at.min(now_ms)))
        } else {
            retry_at
        };
        Some(Self {
            from: earlier.map_or(rebuilt.from, |earlier| earlier.from),
            gaps,
            priced_from,
            retry_at,
            attempts,
            basis,
            through: rebuilt.through,
        })
    }

    /// Whether the stretch is due to be rebuilt again.
    pub fn is_due(&self, now_ms: i64) -> bool {
        self.retry_at.is_some_and(|at| now_ms >= at)
    }

    /// Whether a rebuild from `start` was already made from the transactions `basis` identifies,
    /// and nothing since gives a reason to make it again: it reached `start`, and the mark is not
    /// due. What it could not price is waiting, not missing.
    pub fn has_tried(&self, start: i64, basis: u64, now_ms: i64) -> bool {
        !self.is_due(now_ms) && self.basis == basis && (self.from..=self.through).contains(&start)
    }

    /// Makes the gaps only a saved key can mend due now: the person saved or removed one.
    /// Whether anything changed.
    pub fn retry_for_keys(&mut self, now_ms: i64) -> bool {
        let waiting = self
            .gaps
            .values()
            .any(|gap| gap.retry() == Retry::WhenKeysChange);
        let due = Some(self.retry_at.map_or(now_ms, |at| at.min(now_ms)));
        let changed = waiting && self.retry_at != due;
        if changed {
            self.retry_at = due;
        }
        changed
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
/// for different reasons is listed once, by the reason that comes first; one that begins late for
/// both is dated by the later day.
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
                .and_modify(|(known, known_since)| {
                    if *gap < *known {
                        *known = *gap;
                    }
                    *known_since = (*known_since).max(since);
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

/// The keys of the assets `snapshot` has transactions of in `portfolio_id`.
pub fn held_keys(snapshot: &PortfolioLedgerSnapshot, portfolio_id: u64) -> HashSet<&str> {
    snapshot
        .transactions
        .iter()
        .filter(|tx| tx.portfolio_id == portfolio_id)
        .map(|tx| tx.asset.key.as_str())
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

    fn held<'a>(keys: &[&'a str]) -> HashSet<&'a str> {
        keys.iter().copied().collect()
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
        UnpricedHistory::settle(previous, rebuilt, &held(keys), 7, now)
    }

    #[test]
    fn the_wait_doubles_from_ten_minutes_to_two_hours() {
        let minutes: Vec<i64> = (1..=8)
            .map(|attempts| UnpricedHistory::wait_after(attempts) / 60_000)
            .collect();
        assert_eq!(minutes, [10, 20, 40, 80, 120, 120, 120, 120]);
        assert_eq!(UnpricedHistory::wait_after(u32::MAX), RETRY_LONGEST_MS);
    }

    #[test]
    fn what_a_gap_waits_for_depends_on_what_can_mend_it() {
        for gap in [Blocked, Unreachable, Refused, CutShort] {
            assert_eq!(gap.retry(), Retry::After, "{gap:?}");
        }
        for gap in [NoKey, Denied] {
            assert_eq!(gap.retry(), Retry::WhenKeysChange, "{gap:?}");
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

    #[test]
    fn a_key_or_a_plan_is_waited_for_not_asked_about_on_a_timer() {
        let mut mark = settle(
            None,
            &stretch(100, 150, &[("aapl", NoKey), ("msft", Denied)]),
            &["aapl", "msft"],
            1_000,
        )
        .unwrap();
        assert_eq!((mark.retry_at, mark.attempts), (None, 0));
        assert!(!mark.is_due(i64::MAX));
        // A key saved makes it due at once, once.
        assert!(mark.retry_for_keys(5_000));
        assert!(mark.is_due(5_000));
        assert!(!mark.retry_for_keys(6_000), "already due");
        // Asked and still without: waiting again.
        let again = settle(
            Some(&mark),
            &stretch(100, 160, &[("aapl", NoKey)]),
            &["aapl"],
            6_000,
        )
        .unwrap();
        assert_eq!(again.retry_at, None);
    }

    #[test]
    fn a_saved_key_brings_forward_a_wait_for_the_clock_and_leaves_other_marks_alone() {
        let mut waiting = mark(1, &[("a", NoKey), ("b", Unreachable)], Some(9_000), 1);
        assert!(waiting.retry_for_keys(5_000));
        assert_eq!(waiting.retry_at, Some(5_000));
        let mut only_clock = mark(1, &[("b", Unreachable)], Some(9_000), 1);
        assert!(!only_clock.retry_for_keys(5_000));
        assert_eq!(only_clock.retry_at, Some(9_000));
        let mut only_listing = mark(1, &[("c", NotListed)], None, 0);
        assert!(!only_listing.retry_for_keys(5_000));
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
    fn a_stretch_was_tried_for_the_transactions_it_was_built_from_until_the_mark_is_due() {
        let mark = UnpricedHistory {
            from: 100,
            through: 300,
            basis: 7,
            retry_at: Some(1_000),
            gaps: gaps(&[("btc", Unreachable)]),
            ..Default::default()
        };
        assert!(mark.has_tried(100, 7, 999) && mark.has_tried(300, 7, 999));
        assert!(!mark.has_tried(99, 7, 999), "before the stretch");
        assert!(!mark.has_tried(301, 7, 999), "a day it did not reach");
        assert!(!mark.has_tried(150, 8, 999), "other transactions");
        assert!(!mark.has_tried(150, 7, 1_000), "due");
        let waiting_for_a_change = UnpricedHistory {
            retry_at: None,
            ..mark
        };
        assert!(waiting_for_a_change.has_tried(150, 7, i64::MAX));
    }

    #[test]
    fn a_marks_older_shapes_still_read() {
        // The first shape: a list of keys and a time.
        let old = r#"{"from":86400000,"assets":["binance:BTCUSDT"],"retry_at":600000}"#;
        let read: UnpricedHistory = serde_json::from_str(old).unwrap();
        assert_eq!(read.from, 86_400_000);
        assert!(read.gaps.is_empty() && read.attempts == 0);
        assert!(read.is_due(600_000) && !read.is_due(599_999));
        assert!(!read.has_tried(86_400_000, 0, 0), "never says it was tried");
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
        // The current one round-trips.
        let current = UnpricedHistory {
            from: 1,
            gaps: gaps(&[("a", StartsLate), ("b", NoKey)]),
            priced_from: [("a".to_owned(), 0)].into(),
            retry_at: None,
            attempts: 0,
            basis: 9,
            through: 3,
        };
        let written = serde_json::to_string(&current).unwrap();
        assert_eq!(
            serde_json::from_str::<UnpricedHistory>(&written).unwrap(),
            current
        );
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
