//! What a stretch of stored portfolio history leaves out, and when it is asked for again.
//!
//! A rebuild that could not price an asset stores the stretch without it and keeps an
//! [`UnpricedHistory`] mark, so the gap is shown, and filled in once the prices come, after a
//! restart too. The mark says why each asset is missing ([`HistoryGap`]): a failure that time or
//! the person can mend is asked for again with growing pauses, one that asking cannot mend is only
//! reported.

use super::{PortfolioAsset, PortfolioLedgerSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// The first wait before a gap is asked for again.
pub const RETRY_FIRST_MS: i64 = 10 * 60_000;
/// The longest wait: a long outage is asked about this often.
pub const RETRY_LONGEST_MS: i64 = 2 * 60 * 60_000;

/// Why an asset's daily prices are missing from a stretch of history, or begin late in it. The
/// order is the order they are listed in: what the person can do something about comes first.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryGap {
    /// No key of the asset's venue is saved. Asked again: the person may add it.
    NoKey,
    /// The venue refused the key or the plan, or the client. Asked again: the person may mend it.
    Denied,
    /// The venue could not be reached or was too busy. Asked again.
    Unreachable,
    /// The venue refused the request or answered with something unreadable. Asked again.
    Refused,
    /// Only the newest candles could be had, because the request for the whole range failed.
    /// Asked again.
    CutShort,
    /// The venue does not list the market, or has no daily prices for it. Remapping is the fix.
    NotListed,
    /// The venue's candles begin after the first purchase, and asking cannot bring older ones.
    StartsLate,
}

impl HistoryGap {
    /// Whether asking again later may fill the gap in, which is whether it is worth the requests.
    pub fn is_retried(self) -> bool {
        !matches!(self, Self::NotListed | Self::StartsLate)
    }
}

/// A stretch of stored history that leaves out assets (see [`HistoryGap`]). The stretch is rebuilt
/// again from `from` at `retry_at`, until a rebuild prices every asset; see `history::rebuild_start`.
///
/// Older stores wrote `assets` (a list of keys) and a plain `retry_at`: that list is ignored and
/// the time still sends the stretch to one more rebuild, which writes the mark again.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct UnpricedHistory {
    /// The first day of the stretch, a local midnight.
    pub from: i64,
    /// The assets the stretch leaves out, by key.
    #[serde(default)]
    pub gaps: BTreeMap<String, HistoryGap>,
    /// When to rebuild the stretch again, epoch milliseconds; none when no gap is worth asking
    /// about again.
    #[serde(default)]
    pub retry_at: Option<i64>,
    /// How many rebuilds in a row left a gap that is asked about again, which sets the wait.
    #[serde(default)]
    pub attempts: u32,
}

impl UnpricedHistory {
    /// The wait after the `attempts`-th failed rebuild: ten minutes, doubling up to two hours.
    pub fn wait_after(attempts: u32) -> i64 {
        let doublings = attempts.saturating_sub(1).min(16);
        (RETRY_FIRST_MS << doublings).min(RETRY_LONGEST_MS)
    }

    fn has_retried_gap(gaps: &BTreeMap<String, HistoryGap>) -> bool {
        gaps.values().any(|gap| gap.is_retried())
    }

    /// What is left unpriced once a rebuilt stretch from `from`, which left out `gaps`, replaces
    /// the stored one, given the mark before (`previous`) and the keys of the assets the portfolio
    /// still has transactions of (`held`).
    ///
    /// A stretch that starts at or before the previous one replaces it; one that starts later
    /// keeps the earlier days' gaps, but only for assets still in the ledger: a remapped or
    /// deleted one leaves nothing to price. Each rebuild that leaves a gap worth asking about
    /// again waits longer than the one before.
    pub fn settle(
        previous: Option<&Self>,
        from: i64,
        gaps: &BTreeMap<String, HistoryGap>,
        held: &HashSet<&str>,
        now_ms: i64,
    ) -> Option<Self> {
        let earlier = previous.filter(|previous| previous.from < from);
        let mut all: BTreeMap<String, HistoryGap> = earlier
            .map(|earlier| {
                earlier
                    .gaps
                    .iter()
                    .filter(|(key, _)| held.contains(key.as_str()))
                    .map(|(key, gap)| (key.clone(), *gap))
                    .collect()
            })
            .unwrap_or_default();
        all.extend(gaps.iter().map(|(key, gap)| (key.clone(), *gap)));
        if all.is_empty() {
            return None;
        }
        let (attempts, retry_at) = if Self::has_retried_gap(gaps) {
            let attempts = previous.map_or(0, |previous| previous.attempts) + 1;
            (attempts, Some(now_ms + Self::wait_after(attempts)))
        } else if Self::has_retried_gap(&all) {
            earlier.map_or((0, None), |earlier| (earlier.attempts, earlier.retry_at))
        } else {
            (0, None)
        };
        Some(Self {
            from: earlier.map_or(from, |earlier| earlier.from),
            gaps: all,
            retry_at,
            attempts,
        })
    }

    /// Whether the stretch is due to be rebuilt again.
    pub fn is_due(&self, now_ms: i64) -> bool {
        self.retry_at.is_some_and(|at| now_ms >= at)
    }
}

/// One asset a stored history leaves out or starts late for, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct UnpricedAsset {
    pub asset: PortfolioAsset,
    pub gap: HistoryGap,
}

/// The assets of `portfolio_ids` whose stored history leaves them out somewhere, by reason and then
/// ticker. An asset that two portfolios leave out for different reasons is listed once, by the
/// reason that comes first.
pub fn unpriced_assets(
    snapshot: &PortfolioLedgerSnapshot,
    portfolio_ids: &HashSet<u64>,
) -> Vec<UnpricedAsset> {
    let mut gaps: BTreeMap<&str, HistoryGap> = BTreeMap::new();
    for (_, unpriced) in snapshot
        .unpriced_history
        .iter()
        .filter(|(id, _)| portfolio_ids.contains(id))
    {
        for (key, gap) in &unpriced.gaps {
            gaps.entry(key.as_str())
                .and_modify(|known| *known = (*known).min(*gap))
                .or_insert(*gap);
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
        .map(|(key, asset)| UnpricedAsset {
            asset: asset.clone(),
            gap: gaps[key],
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
    use HistoryGap::{CutShort, NoKey, NotListed, StartsLate, Unreachable};

    fn gaps(list: &[(&str, HistoryGap)]) -> BTreeMap<String, HistoryGap> {
        list.iter()
            .map(|(key, gap)| ((*key).to_owned(), *gap))
            .collect()
    }

    fn held<'a>(keys: &[&'a str]) -> HashSet<&'a str> {
        keys.iter().copied().collect()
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
        }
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
    fn only_a_gap_that_asking_can_mend_is_asked_for_again() {
        for gap in [
            HistoryGap::NoKey,
            HistoryGap::Denied,
            Unreachable,
            HistoryGap::Refused,
            CutShort,
        ] {
            assert!(gap.is_retried(), "{gap:?}");
        }
        for gap in [NotListed, StartsLate] {
            assert!(!gap.is_retried(), "{gap:?}");
        }
    }

    #[test]
    fn a_failure_is_asked_about_again_after_a_longer_wait_each_time() {
        let btc = held(&["btc"]);
        let list = gaps(&[("btc", Unreachable)]);
        let first = UnpricedHistory::settle(None, 100, &list, &btc, 1_000).unwrap();
        assert_eq!(
            (first.attempts, first.retry_at),
            (1, Some(1_000 + RETRY_FIRST_MS))
        );
        let second = UnpricedHistory::settle(Some(&first), 100, &list, &btc, 5_000).unwrap();
        assert_eq!(
            (second.attempts, second.retry_at),
            (2, Some(5_000 + 2 * RETRY_FIRST_MS))
        );
        assert_eq!(second.from, 100);
    }

    #[test]
    fn a_gap_asking_cannot_mend_is_recorded_and_never_scheduled() {
        let btc = held(&["btc"]);
        let list = gaps(&[("btc", NotListed)]);
        let kept = UnpricedHistory::settle(None, 100, &list, &btc, 1_000).unwrap();
        assert_eq!(kept, mark(100, &[("btc", NotListed)], None, 0));
        assert!(!kept.is_due(i64::MAX));
        // However many rebuilds find it again, nothing is scheduled.
        let again = UnpricedHistory::settle(Some(&kept), 100, &list, &btc, 9_000).unwrap();
        assert_eq!(again, kept);
    }

    #[test]
    fn pricing_everything_from_the_gaps_start_leaves_nothing() {
        let previous = mark(100, &[("btc", Unreachable)], Some(5), 3);
        let none = BTreeMap::new();
        let btc = held(&["btc"]);
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 100, &none, &btc, 9),
            None
        );
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 50, &none, &btc, 9),
            None
        );
    }

    #[test]
    fn a_later_stretch_keeps_the_earlier_gap_and_its_schedule() {
        let previous = mark(100, &[("btc", Unreachable)], Some(5), 3);
        let btc = held(&["btc"]);
        // Priced only later days: nothing about the earlier ones changed.
        let none = BTreeMap::new();
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 200, &none, &btc, 9),
            Some(previous.clone())
        );
        // A permanent gap of its own is added, and the earlier one is still asked about.
        let eth = gaps(&[("eth", NotListed)]);
        let merged =
            UnpricedHistory::settle(Some(&previous), 200, &eth, &held(&["btc", "eth"]), 9).unwrap();
        assert_eq!(
            merged,
            mark(100, &[("btc", Unreachable), ("eth", NotListed)], Some(5), 3)
        );
    }

    #[test]
    fn a_gap_of_an_asset_that_left_the_ledger_is_dropped() {
        let previous = mark(100, &[("btc", NotListed), ("eth", Unreachable)], Some(5), 2);
        let none = BTreeMap::new();
        // BTC was remapped away: only ETH is left to price, and it keeps its schedule.
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 200, &none, &held(&["eth", "sol"]), 9),
            Some(mark(100, &[("eth", Unreachable)], Some(5), 2))
        );
        // Both are gone.
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 200, &none, &held(&["sol"]), 9),
            None
        );
        // Only a permanent gap is left: the schedule goes with the asset that had it.
        let only_btc = held(&["btc"]);
        assert_eq!(
            UnpricedHistory::settle(Some(&previous), 200, &none, &only_btc, 9),
            Some(mark(100, &[("btc", NotListed)], None, 0))
        );
    }

    #[test]
    fn a_marks_older_shape_still_reads() {
        let old = r#"{"from":86400000,"assets":["binance:BTCUSDT"],"retry_at":600000}"#;
        let read: UnpricedHistory = serde_json::from_str(old).unwrap();
        assert_eq!(read.from, 86_400_000);
        assert!(read.gaps.is_empty() && read.attempts == 0);
        assert!(read.is_due(600_000) && !read.is_due(599_999));
        let written = serde_json::to_string(&mark(1, &[("a", NoKey)], None, 0)).unwrap();
        assert_eq!(
            serde_json::from_str::<UnpricedHistory>(&written).unwrap(),
            mark(1, &[("a", NoKey)], None, 0)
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

    #[test]
    fn unpriced_assets_come_by_reason_then_ticker_and_only_for_the_portfolios_in_view() {
        let binance = asset("binance:BTCUSDT", "BTC/USDT", DataSource::Binance);
        let coinbase = asset("coinbase:BTC-USD", "BTC/USD", DataSource::Coinbase);
        let alpaca = asset("alpaca:AAPL", "AAPL", DataSource::Alpaca);
        let mut ledger = PortfolioLedgerSnapshot {
            transactions: vec![
                buy(1, 1, binance),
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

        let listed = |ids: &[u64]| -> Vec<(String, HistoryGap)> {
            unpriced_assets(&ledger, &ids.iter().copied().collect())
                .into_iter()
                .map(|found| (found.asset.key, found.gap))
                .collect()
        };
        assert_eq!(
            listed(&[1]),
            [
                ("alpaca:AAPL".to_owned(), NoKey),
                ("coinbase:BTC-USD".to_owned(), Unreachable),
                ("binance:BTCUSDT".to_owned(), NotListed),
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
        let found = unpriced_assets(&ledger, &HashSet::from([1, 2]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].gap, NoKey);
    }
}
