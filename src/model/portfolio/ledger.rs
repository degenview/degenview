//! Stateful portfolio ledger: the mutation surface over `PortfolioLedgerSnapshot`,
//! delegating accounting to `portfolio::accounting`. Ported from `PortfolioLedger`.

use std::collections::{HashMap, HashSet};

use crate::clock::now_ms;
use crate::model::portfolio::accounting::{holdings, validate};
use crate::model::portfolio::gaps::{KeyState, UnpricedHistory, held_assets};
use crate::model::portfolio::history::{
    RebuiltHistory, ZoneOffset, first_transaction, start_of_day, transactions_fingerprint,
};
use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioError, PortfolioHoldingsSort,
    PortfolioLedgerSnapshot, PortfolioSource, PortfolioTransaction, normalize_name,
    unique_copy_name,
};
use degenview_market_core::DataSource;

pub struct PortfolioLedger {
    snapshot: PortfolioLedgerSnapshot,
    next_id: u64,
}

impl PortfolioLedger {
    pub fn new(snapshot: PortfolioLedgerSnapshot) -> Self {
        let next_id = snapshot
            .portfolios
            .iter()
            .map(|portfolio| portfolio.id)
            .chain(snapshot.transactions.iter().map(|tx| tx.id))
            // Ids at or above the legacy limit belong to records that arrived from another Mac.
            .filter(|id| *id < crate::model::ids::LEGACY_LIMIT)
            .max()
            .map_or(1, |max| max + 1);
        Self { snapshot, next_id }
    }

    pub fn snapshot(&self) -> &PortfolioLedgerSnapshot {
        &self.snapshot
    }

    #[cfg(test)]
    pub fn into_snapshot(self) -> PortfolioLedgerSnapshot {
        self.snapshot
    }

    pub fn create_portfolio(
        &mut self,
        name: &str,
        currency: PortfolioCurrency,
    ) -> Result<u64, PortfolioError> {
        let name = normalize_name(name);
        let name = if name.is_empty() {
            "Unnamed Portfolio".to_owned()
        } else {
            name
        };
        let now = now_ms();
        let id = self.mint();
        let portfolio = Portfolio {
            id,
            name,
            base_currency: currency,
            created_at: now,
            updated_at: now,
            is_archived: false,
            sort: PortfolioHoldingsSort::CurrentValue,
        };
        self.snapshot.portfolios.push(portfolio);
        self.snapshot.selected_portfolio_id = Some(id);
        Ok(id)
    }

    pub fn select(&mut self, id: Option<u64>) -> Result<(), PortfolioError> {
        if let Some(id) = id
            && !self.snapshot.portfolios.iter().any(|p| p.id == id)
        {
            return Err(PortfolioError::PortfolioNotFound);
        }
        self.snapshot.selected_portfolio_id = id;
        Ok(())
    }

    pub fn update_portfolio(&mut self, portfolio: Portfolio) -> Result<(), PortfolioError> {
        let index = self
            .snapshot
            .portfolios
            .iter()
            .position(|p| p.id == portfolio.id)
            .ok_or(PortfolioError::PortfolioNotFound)?;
        let mut value = portfolio;
        value.updated_at = now_ms();
        self.snapshot.portfolios[index] = value;
        Ok(())
    }

    pub fn duplicate_portfolio(&mut self, id: u64) -> Result<u64, PortfolioError> {
        let original = self
            .snapshot
            .portfolios
            .iter()
            .find(|p| p.id == id)
            .ok_or(PortfolioError::PortfolioNotFound)?
            .clone();
        let now = now_ms();
        let copy_id = self.mint();
        let copy = Portfolio {
            id: copy_id,
            name: unique_copy_name(&original.name, &self.portfolio_names()),
            base_currency: original.base_currency,
            created_at: now,
            updated_at: now,
            is_archived: false,
            sort: original.sort,
        };

        // Collect sources first so the mint() calls below don't borrow the snapshot.
        let sources: Vec<PortfolioTransaction> = self
            .snapshot
            .transactions
            .iter()
            .filter(|tx| tx.portfolio_id == id)
            .cloned()
            .collect();
        let mut copied = Vec::with_capacity(sources.len());
        for tx in sources {
            copied.push(PortfolioTransaction {
                id: self.mint(),
                portfolio_id: copy_id,
                asset: tx.asset,
                kind: tx.kind,
                quantity: tx.quantity,
                price: tx.price,
                price_currency: tx.price_currency,
                fee: tx.fee,
                fee_currency: tx.fee_currency,
                timestamp: tx.timestamp,
                notes: tx.notes,
                source: PortfolioSource::Manual,
                external_transaction_id: None,
                created_at: now,
                updated_at: now,
            });
        }
        let start = copied.iter().map(|tx| tx.timestamp).min().unwrap_or(now);
        self.snapshot.portfolios.push(copy);
        self.snapshot.transactions.extend(copied);
        self.snapshot.selected_portfolio_id = Some(copy_id);
        self.invalidate(copy_id, start);
        Ok(copy_id)
    }

    pub fn reorder(&mut self, from: &[usize], destination: usize) {
        let moving: Vec<Portfolio> = from
            .iter()
            .map(|&index| self.snapshot.portfolios[index].clone())
            .collect();
        let mut descending: Vec<usize> = from.to_vec();
        descending.sort_unstable_by(|a, b| b.cmp(a));
        for index in descending {
            self.snapshot.portfolios.remove(index);
        }
        let removed_before = from.iter().filter(|&&index| index < destination).count();
        let insert_at = destination.saturating_sub(removed_before);
        self.snapshot
            .portfolios
            .splice(insert_at..insert_at, moving);
    }

    pub fn delete_portfolio(&mut self, id: u64) -> Result<(), PortfolioError> {
        if !self.snapshot.portfolios.iter().any(|p| p.id == id) {
            return Err(PortfolioError::PortfolioNotFound);
        }
        self.snapshot.portfolios.retain(|p| p.id != id);
        self.snapshot
            .transactions
            .retain(|tx| tx.portfolio_id != id);
        self.snapshot
            .historical_snapshots
            .retain(|snapshot| snapshot.portfolio_id != id);
        self.snapshot.invalidated_after.remove(&id);
        self.snapshot.unpriced_history.remove(&id);
        if self.snapshot.selected_portfolio_id == Some(id) {
            self.snapshot.selected_portfolio_id = self.snapshot.portfolios.first().map(|p| p.id);
        }
        Ok(())
    }

    fn portfolio_names(&self) -> Vec<String> {
        self.snapshot
            .portfolios
            .iter()
            .map(|portfolio| portfolio.name.clone())
            .collect()
    }

    fn require_portfolio(&self, id: u64) -> Result<(), PortfolioError> {
        if self.snapshot.portfolios.iter().any(|p| p.id == id) {
            Ok(())
        } else {
            Err(PortfolioError::PortfolioNotFound)
        }
    }

    pub fn add_transaction(
        &mut self,
        transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioError> {
        self.require_portfolio(transaction.portfolio_id)?;
        let portfolio_id = transaction.portfolio_id;
        let timestamp = transaction.timestamp;
        validate(&transaction, None, &self.snapshot.transactions)?;
        self.snapshot.transactions.push(transaction);
        self.touch(portfolio_id);
        self.invalidate(portfolio_id, timestamp);
        Ok(())
    }

    pub fn update_transaction(
        &mut self,
        transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioError> {
        let index = self
            .snapshot
            .transactions
            .iter()
            .position(|tx| tx.id == transaction.id)
            .ok_or(PortfolioError::TransactionNotFound)?;
        let old = self.snapshot.transactions[index].clone();
        let portfolio_id = transaction.portfolio_id;
        let timestamp = transaction.timestamp;
        self.require_portfolio(portfolio_id)?;
        validate(
            &transaction,
            Some(transaction.id),
            &self.snapshot.transactions,
        )?;
        if old.portfolio_id != portfolio_id {
            // Leaving a portfolio takes the transaction out of its ledger: sales there that
            // relied on it must still be covered.
            let remaining: Vec<PortfolioTransaction> = self
                .snapshot
                .transactions
                .iter()
                .filter(|tx| tx.id != old.id)
                .cloned()
                .collect();
            let ids: HashSet<u64> = [old.portfolio_id].into_iter().collect();
            holdings(&remaining, &ids, None, &HashMap::new(), 0)?;
        }
        self.snapshot.transactions[index] = transaction;
        self.touch(portfolio_id);
        self.invalidate(old.portfolio_id, old.timestamp.min(timestamp));
        if old.portfolio_id != portfolio_id {
            self.invalidate(portfolio_id, timestamp);
        }
        Ok(())
    }

    pub fn delete_transaction(&mut self, id: u64) -> Result<(), PortfolioError> {
        let transaction = self
            .snapshot
            .transactions
            .iter()
            .find(|tx| tx.id == id)
            .ok_or(PortfolioError::TransactionNotFound)?
            .clone();
        let remaining: Vec<PortfolioTransaction> = self
            .snapshot
            .transactions
            .iter()
            .filter(|tx| tx.id != id)
            .cloned()
            .collect();
        let ids: HashSet<u64> = [transaction.portfolio_id].into_iter().collect();
        holdings(&remaining, &ids, None, &HashMap::new(), 0)?;
        self.snapshot.transactions = remaining;
        self.touch(transaction.portfolio_id);
        self.invalidate(transaction.portfolio_id, transaction.timestamp);
        Ok(())
    }

    /// Rebind every event for an asset within the requested portfolios. This changes
    /// canonical identity, so the complete prospective ledger is validated before commit.
    pub fn remap_asset(
        &mut self,
        source_key: &str,
        destination: &PortfolioAsset,
        portfolio_ids: &HashSet<u64>,
    ) -> Result<(), PortfolioError> {
        if source_key == destination.key {
            return Ok(());
        }
        let mut candidate = self.snapshot.transactions.clone();
        let mut affected: HashMap<u64, i64> = HashMap::new();
        let mut did_change = false;
        let now = now_ms();
        for tx in &mut candidate {
            if portfolio_ids.contains(&tx.portfolio_id) && tx.asset.key == source_key {
                let start = affected.entry(tx.portfolio_id).or_insert(tx.timestamp);
                *start = (*start).min(tx.timestamp);
                tx.asset = destination.clone();
                tx.updated_at = now;
                did_change = true;
            }
        }
        if !did_change {
            return Ok(());
        }
        for &portfolio_id in affected.keys() {
            let ids: HashSet<u64> = [portfolio_id].into_iter().collect();
            holdings(&candidate, &ids, None, &HashMap::new(), 0)?;
        }
        self.snapshot.transactions = candidate;
        for (&portfolio_id, &start) in &affected {
            self.touch(portfolio_id);
            self.invalidate(portfolio_id, start);
        }
        Ok(())
    }

    /// Import is all-or-nothing: validate the complete candidate ledger before committing.
    pub fn import_transactions(
        &mut self,
        values: Vec<PortfolioTransaction>,
    ) -> Result<(), PortfolioError> {
        let mut candidate = self.snapshot.transactions.clone();
        let mut chronological = values;
        chronological.sort_by(|a, b| {
            a.timestamp
                .cmp(&b.timestamp)
                .then(a.created_at.cmp(&b.created_at))
        });
        for value in &mut chronological {
            if value.id == 0 {
                return Err(PortfolioError::TransactionIdZero);
            }
            if candidate.iter().any(|tx| tx.id == value.id) {
                return Err(PortfolioError::DuplicateTransactionId { id: value.id });
            }
            self.require_portfolio(value.portfolio_id)?;
            validate(value, None, &candidate)?;
            candidate.push(value.clone());
        }
        self.snapshot.transactions = candidate;
        for value in &chronological {
            self.touch(value.portfolio_id);
            self.invalidate(value.portfolio_id, value.timestamp);
        }
        Ok(())
    }

    /// Record one manual transaction: the ledger mints the id internally; the caller supplies
    /// `created_at` / `updated_at` and they are preserved (not re-stamped).
    pub fn record_manual_transaction(
        &mut self,
        mut transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioError> {
        transaction.id = self.mint();
        self.require_portfolio(transaction.portfolio_id)?;
        validate(&transaction, None, &self.snapshot.transactions)?;
        let portfolio_id = transaction.portfolio_id;
        let timestamp = transaction.timestamp;
        self.snapshot.transactions.push(transaction);
        self.touch(portfolio_id);
        self.invalidate(portfolio_id, timestamp);
        Ok(())
    }

    /// Puts a rebuilt stretch of history in place of the stored one, and settles the marks:
    /// the portfolio is no longer stale, and what the stretch left unpriced is remembered (or
    /// forgotten) so it is asked for again later. A rebuild that priced nothing keeps the points
    /// no edit invalidated and drops the rest: they would show values from before the edit.
    /// Returns the time the stored points were replaced from.
    pub fn store_history(
        &mut self,
        rebuilt: RebuiltHistory,
        now_ms: i64,
        zone: impl ZoneOffset + Copy,
    ) -> i64 {
        let portfolio_id = rebuilt.portfolio_id;
        let unpriced = UnpricedHistory::settle(
            self.snapshot.unpriced_history.get(&portfolio_id),
            &rebuilt,
            &held_assets(&self.snapshot, portfolio_id),
            transactions_fingerprint(
                self.snapshot
                    .transactions
                    .iter()
                    .filter(|transaction| transaction.portfolio_id == portfolio_id),
            ),
            first_transaction(&self.snapshot, portfolio_id).map(|first| start_of_day(first, zone)),
            now_ms,
        );
        match unpriced {
            Some(unpriced) => self
                .snapshot
                .unpriced_history
                .insert(portfolio_id, unpriced),
            None => self.snapshot.unpriced_history.remove(&portfolio_id),
        };
        let replaced_from = match &rebuilt.snapshots {
            Some(_) => rebuilt.from,
            None => self
                .snapshot
                .invalidated_after
                .get(&portfolio_id)
                .copied()
                .unwrap_or(i64::MAX),
        };
        self.snapshot.historical_snapshots.retain(|snapshot| {
            snapshot.portfolio_id != portfolio_id || snapshot.timestamp < replaced_from
        });
        self.snapshot
            .historical_snapshots
            .extend(rebuilt.snapshots.unwrap_or_default());
        self.snapshot.invalidated_after.remove(&portfolio_id);
        replaced_from
    }

    /// Whether a key some stretch waits for was saved, removed or replaced, as `state` finds the
    /// keys now.
    pub fn wakes_for_keys(
        &self,
        now_ms: i64,
        state: &dyn Fn(DataSource) -> Option<KeyState>,
    ) -> bool {
        self.snapshot
            .unpriced_history
            .values()
            .any(|mark| mark.wakes_for_keys(now_ms, state))
    }

    /// The sources whose keys some stretch waits for.
    pub fn keys_waited_for(&self) -> impl Iterator<Item = DataSource> + '_ {
        self.snapshot
            .unpriced_history
            .values()
            .flat_map(UnpricedHistory::keys_waited_for)
    }

    /// Makes every stretch that waits for a key that is not as it was due at `now_ms`. Whether any
    /// mark changed.
    pub fn retry_for_keys(
        &mut self,
        now_ms: i64,
        state: &dyn Fn(DataSource) -> Option<KeyState>,
    ) -> bool {
        let mut changed = false;
        for mark in self.snapshot.unpriced_history.values_mut() {
            changed |= mark.retry_for_keys(now_ms, state);
        }
        changed
    }

    /// Whether some stretch has gaps that back off that no rebuild of the run `run` has asked
    /// about (see [`UnpricedHistory::wakes_for_run`]).
    pub fn wakes_for_run(&self, now_ms: i64, run: u64) -> bool {
        self.snapshot
            .unpriced_history
            .values()
            .any(|mark| mark.wakes_for_run(now_ms, run))
    }

    /// Makes those stretches due now. Whether any mark changed.
    pub fn retry_for_run(&mut self, now_ms: i64, run: u64) -> bool {
        let mut changed = false;
        for mark in self.snapshot.unpriced_history.values_mut() {
            changed |= mark.retry_for_run(now_ms, run);
        }
        changed
    }

    fn mint(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn invalidate(&mut self, id: u64, date: i64) {
        self.snapshot
            .invalidated_after
            .entry(id)
            .and_modify(|current| *current = (*current).min(date))
            .or_insert(date);
        self.snapshot
            .historical_snapshots
            .retain(|snapshot| snapshot.portfolio_id != id || snapshot.timestamp < date);
    }

    fn touch(&mut self, id: u64) {
        if let Some(portfolio) = self.snapshot.portfolios.iter_mut().find(|p| p.id == id) {
            portfolio.updated_at = now_ms();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::portfolio::gaps::{Doubt, HistoryGap};
    use crate::model::portfolio::{
        PortfolioAsset, PortfolioCurrency, PortfolioError, PortfolioLedgerSnapshot,
        PortfolioSnapshot, PortfolioSource, PortfolioTransaction, PortfolioTransactionType,
    };
    use degenview_market_core::DataSource;
    use std::collections::{BTreeMap, HashMap};

    #[test]
    fn counter_ignores_ids_that_arrived_from_another_mac() {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        ledger
            .create_portfolio("Mine", PortfolioCurrency::Usd)
            .unwrap();
        let mut snapshot = ledger.into_snapshot();
        snapshot.portfolios[0].id = crate::model::ids::GLOBAL_BASE | (9 << 24) | 1;
        let mut ledger = PortfolioLedger::new(snapshot);
        let local = ledger
            .create_portfolio("Local", PortfolioCurrency::Usd)
            .unwrap();
        assert!(local < crate::model::ids::LEGACY_LIMIT, "minted {local}");
    }

    fn asset(key: &str) -> PortfolioAsset {
        PortfolioAsset {
            key: key.to_owned(),
            symbol: key.to_owned(),
            name: String::new(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        }
    }

    fn transaction(
        id: u64,
        portfolio: u64,
        key: &str,
        quantity: f64,
        price: f64,
    ) -> PortfolioTransaction {
        PortfolioTransaction {
            id,
            portfolio_id: portfolio,
            asset: asset(key),
            kind: PortfolioTransactionType::Buy,
            quantity,
            price: Some(price),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1_000,
            updated_at: 1_000,
        }
    }

    #[test]
    fn create_and_duplicate_portfolio() {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        let id = ledger
            .create_portfolio("  Main  ", PortfolioCurrency::Usd)
            .unwrap();
        assert_eq!(ledger.snapshot().portfolios[0].name, "Main");
        assert_eq!(ledger.snapshot().selected_portfolio_id, Some(id));

        ledger
            .add_transaction(transaction(100, id, "btc", 1.0, 50.0))
            .unwrap();
        let copy = ledger.duplicate_portfolio(id).unwrap();
        assert_ne!(copy, id);
        assert_eq!(ledger.snapshot().portfolios.len(), 2);
        assert_eq!(ledger.snapshot().portfolios[1].name, "Main Copy");
        let copied_tx = ledger
            .snapshot()
            .transactions
            .iter()
            .find(|tx| tx.portfolio_id == copy)
            .unwrap();
        assert_eq!(copied_tx.source, PortfolioSource::Manual);
        assert_eq!(copied_tx.quantity, 1.0);
    }

    #[test]
    fn delete_removes_transactions_and_reselects() {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        let first = ledger
            .create_portfolio("A", PortfolioCurrency::Usd)
            .unwrap();
        let second = ledger
            .create_portfolio("B", PortfolioCurrency::Usd)
            .unwrap();
        ledger
            .add_transaction(transaction(100, first, "btc", 1.0, 50.0))
            .unwrap();
        ledger.delete_portfolio(first).unwrap();
        assert_eq!(ledger.snapshot().portfolios.len(), 1);
        assert!(ledger.snapshot().transactions.is_empty());
        assert_eq!(ledger.snapshot().selected_portfolio_id, Some(second));
    }

    #[test]
    fn delete_transaction_revalidates_remaining_holdings() {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        let portfolio = ledger
            .create_portfolio("A", PortfolioCurrency::Usd)
            .unwrap();
        ledger
            .add_transaction(transaction(1, portfolio, "btc", 1.0, 50.0))
            .unwrap();
        let sell = PortfolioTransaction {
            kind: PortfolioTransactionType::Sell,
            ..transaction(2, portfolio, "btc", 1.0, 60.0)
        };
        ledger.add_transaction(sell).unwrap();
        assert!(matches!(
            ledger.delete_transaction(1),
            Err(PortfolioError::InsufficientHoldings { .. })
        ));
    }

    #[test]
    fn add_rejects_unknown_portfolio_and_bad_quantity() {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        let mut bad = transaction(1, 999, "btc", 1.0, 50.0);
        assert!(matches!(
            ledger.add_transaction(bad.clone()),
            Err(PortfolioError::PortfolioNotFound)
        ));
        let portfolio = ledger
            .create_portfolio("A", PortfolioCurrency::Usd)
            .unwrap();
        bad.portfolio_id = portfolio;
        bad.quantity = 0.0;
        assert!(matches!(
            ledger.add_transaction(bad),
            Err(PortfolioError::InvalidQuantity)
        ));
    }

    fn ledger_with_two_portfolios() -> (PortfolioLedger, u64, u64) {
        let mut ledger = PortfolioLedger::new(PortfolioLedgerSnapshot::default());
        let a = ledger
            .create_portfolio("A", PortfolioCurrency::Usd)
            .unwrap();
        let b = ledger
            .create_portfolio("B", PortfolioCurrency::Usd)
            .unwrap();
        (ledger, a, b)
    }

    #[test]
    fn moving_a_purchase_away_from_its_sales_is_refused() {
        let (mut ledger, a, b) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        ledger
            .add_transaction(PortfolioTransaction {
                kind: PortfolioTransactionType::Sell,
                ..transaction(2, a, "btc", 1.0, 60.0)
            })
            .unwrap();
        let mut moved = transaction(1, a, "btc", 1.0, 50.0);
        moved.portfolio_id = b;
        assert!(matches!(
            ledger.update_transaction(moved),
            Err(PortfolioError::InsufficientHoldings { .. })
        ));
        // Nothing moved.
        assert!(
            ledger
                .snapshot()
                .transactions
                .iter()
                .all(|tx| tx.portfolio_id == a)
        );
    }

    #[test]
    fn moving_a_purchase_nothing_depends_on_is_allowed_and_invalidates_both() {
        let (mut ledger, a, b) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        let mut moved = transaction(1, a, "btc", 1.0, 50.0);
        moved.portfolio_id = b;
        ledger.update_transaction(moved).unwrap();
        assert_eq!(ledger.snapshot().transactions[0].portfolio_id, b);
        assert!(ledger.snapshot().invalidated_after.contains_key(&a));
        assert!(ledger.snapshot().invalidated_after.contains_key(&b));
    }

    #[test]
    fn update_and_import_refuse_an_unknown_portfolio() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        let mut elsewhere = transaction(1, a, "btc", 1.0, 50.0);
        elsewhere.portfolio_id = 999;
        assert!(matches!(
            ledger.update_transaction(elsewhere),
            Err(PortfolioError::PortfolioNotFound)
        ));
        assert!(matches!(
            ledger.import_transactions(vec![transaction(5, 999, "btc", 1.0, 50.0)]),
            Err(PortfolioError::PortfolioNotFound)
        ));
        assert_eq!(ledger.snapshot().transactions.len(), 1);
    }

    #[test]
    fn non_custom_still_refuses_unholdable() {
        // Non-Custom entries remain subject to holdable(); only Custom series are exempted.
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let tx = PortfolioTransaction {
            id: 1,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "Binance:BTCUSDT.P".into(),
                symbol: "BTCUSDT.P".into(),
                name: "BTCUSDT Perpetual".into(),
                source: DataSource::Binance,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.5,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1_000,
            updated_at: 1_000,
        };
        assert_eq!(
            ledger.import_transactions(vec![tx]),
            Err(PortfolioError::NotHoldable)
        );
        assert_eq!(ledger.snapshot().transactions.len(), 0);
    }

    #[test]
    fn record_manual_transaction_mints_id_and_preserves_timestamps() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let tx = PortfolioTransaction {
            id: 0,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.5,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 5_000,
            updated_at: 5_000,
        };
        ledger.record_manual_transaction(tx.clone()).unwrap();
        let stored = &ledger.snapshot().transactions[0];
        assert_ne!(stored.id, 0, "id must be minted by the ledger");
        assert_eq!(stored.created_at, 5_000, "caller's created_at preserved");
        assert_eq!(stored.updated_at, 5_000, "caller's updated_at preserved");
        assert_eq!(stored.source, PortfolioSource::Manual);
        assert_eq!(stored.timestamp, 1_000);
        assert_eq!(stored.price, Some(10.0));
    }

    #[test]
    fn record_manual_transaction_invalidates_after_and_drops_later_snapshots() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        ledger
            .snapshot
            .historical_snapshots
            .push(PortfolioSnapshot {
                portfolio_id: a,
                timestamp: 2_000,
                value: 0.0,
                net_contributions: 0.0,
                realized_pnl: 0.0,
                unrealized_pnl: 0.0,
                is_complete: false,
            });
        let tx = PortfolioTransaction {
            id: 0,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.5,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 5_000,
            updated_at: 5_000,
        };
        ledger.record_manual_transaction(tx).unwrap();
        assert_eq!(
            ledger.snapshot().invalidated_after.get(&a),
            Some(&1_000),
            "invalidated_after updated to transaction timestamp"
        );
        assert!(
            !ledger
                .snapshot()
                .historical_snapshots
                .iter()
                .any(|s| s.portfolio_id == a && s.timestamp >= 1_000),
            "snapshots at or after the transaction timestamp are dropped"
        );
    }

    #[test]
    fn custom_series_enters_ledger_regardless_of_portfolio_source() {
        // Custom series bypass holdable() even when recorded via Csv/Exchange etc.
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let tx = PortfolioTransaction {
            id: 1,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.5,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Csv,
            external_transaction_id: None,
            created_at: 1_000,
            updated_at: 1_000,
        };
        ledger.import_transactions(vec![tx]).unwrap();
        assert_eq!(ledger.snapshot().transactions.len(), 1);
    }

    #[test]
    fn import_transactions_refuses_id_zero() {
        // The import path's contract is "caller brings complete records"; id == 0 is rejected.
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let tx = PortfolioTransaction {
            id: 0,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.5,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1_000,
            updated_at: 1_000,
        };
        assert_eq!(
            ledger.import_transactions(vec![tx]),
            Err(PortfolioError::TransactionIdZero)
        );
        assert_eq!(ledger.snapshot().transactions.len(), 0);
    }

    #[test]
    fn import_transactions_refuses_duplicate_id() {
        // Duplicate ids within the candidate ledger are rejected, not silently deduplicated.
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let first = PortfolioTransaction {
            id: 7,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity: 1.0,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1_000,
            updated_at: 1_000,
        };
        let second = PortfolioTransaction {
            id: 7,
            portfolio_id: a,
            asset: PortfolioAsset {
                key: "custom:MYCOIN".into(),
                symbol: "MYCOIN".into(),
                name: "My Coin".into(),
                source: DataSource::Custom,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            kind: PortfolioTransactionType::Sell,
            quantity: 1.0,
            price: Some(11.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 2_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 2_000,
            updated_at: 2_000,
        };
        assert_eq!(
            ledger.import_transactions(vec![first, second]),
            Err(PortfolioError::DuplicateTransactionId { id: 7 })
        );
        assert_eq!(ledger.snapshot().transactions.len(), 0);
    }

    #[test]
    fn a_transaction_needs_an_asset_and_a_sane_price_and_fee() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let mut no_asset = transaction(1, a, "btc", 1.0, 50.0);
        no_asset.asset.key = "  ".into();
        assert_eq!(
            ledger.add_transaction(no_asset),
            Err(PortfolioError::InvalidAsset)
        );
        let mut negative = transaction(2, a, "btc", 1.0, -1.0);
        negative.price = Some(-1.0);
        assert_eq!(
            ledger.add_transaction(negative),
            Err(PortfolioError::InvalidPrice)
        );
        let mut nan_fee = transaction(3, a, "btc", 1.0, 50.0);
        nan_fee.fee = f64::NAN;
        assert!(ledger.add_transaction(nan_fee).is_err());
        let mut nan_quantity = transaction(4, a, "btc", f64::NAN, 50.0);
        nan_quantity.quantity = f64::NAN;
        assert_eq!(
            ledger.add_transaction(nan_quantity),
            Err(PortfolioError::InvalidQuantity)
        );
        // A free asset (airdrop, reward) is still fine.
        ledger
            .add_transaction(transaction(5, a, "btc", 1.0, 0.0))
            .unwrap();
    }

    #[test]
    fn duplicating_twice_gives_distinct_names_within_the_limit() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let first = ledger.duplicate_portfolio(a).unwrap();
        let second = ledger.duplicate_portfolio(a).unwrap();
        let name = |id: u64| {
            ledger
                .snapshot()
                .portfolios
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .name
                .clone()
        };
        assert_eq!(name(first), "A Copy");
        assert_eq!(name(second), "A Copy 2");
    }

    fn unpriced_btc(from: i64) -> UnpricedHistory {
        UnpricedHistory {
            from,
            gaps: [("btc".to_owned(), HistoryGap::NotListed)].into(),
            ..Default::default()
        }
    }

    fn rebuilt(portfolio_id: u64, from: i64) -> RebuiltHistory {
        RebuiltHistory {
            portfolio_id,
            from,
            snapshots: Some(Vec::new()),
            ..Default::default()
        }
    }

    #[test]
    fn deleting_a_portfolio_forgets_what_its_history_could_not_price() {
        let (mut ledger, a, b) = ledger_with_two_portfolios();
        ledger.snapshot.unpriced_history.insert(a, unpriced_btc(5));
        ledger.snapshot.unpriced_history.insert(b, unpriced_btc(6));
        ledger.delete_portfolio(a).unwrap();
        assert_eq!(
            ledger
                .snapshot()
                .unpriced_history
                .keys()
                .collect::<Vec<_>>(),
            [&b]
        );
    }

    #[test]
    fn remapping_an_asset_clears_its_gap_once_the_history_is_rebuilt() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        ledger.snapshot.unpriced_history.insert(a, unpriced_btc(0));
        let destination = asset("coinbase:BTC-USD");
        ledger
            .remap_asset("btc", &destination, &HashSet::from([a]))
            .unwrap();
        // The remapped transactions invalidate the days from the first of them; the stretch
        // rebuilt from there has no gap for a market nobody holds any more.
        let from = ledger.snapshot().invalidated_after[&a];
        ledger.store_history(rebuilt(a, from), 10, 0);
        assert!(ledger.snapshot().unpriced_history.is_empty());
    }

    #[test]
    fn a_gap_of_an_asset_still_held_survives_a_later_stretch() {
        use crate::model::portfolio::history::DAY_MS;
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let mut bought = transaction(1, a, "btc", 1.0, 50.0);
        bought.timestamp = 5 * DAY_MS + 3_600_000;
        ledger.add_transaction(bought).unwrap();
        ledger.snapshot.unpriced_history.insert(a, unpriced_btc(0));
        ledger.store_history(rebuilt(a, 8 * DAY_MS), 10, 0);
        let kept = &ledger.snapshot().unpriced_history[&a];
        // The stretch it was built for began before the first transaction, whose day is where it
        // begins: a local midnight, as every stretch's start is.
        assert_eq!((kept.from, &kept.gaps), (5 * DAY_MS, &unpriced_btc(0).gaps));
    }

    fn point(portfolio_id: u64, timestamp: i64) -> PortfolioSnapshot {
        PortfolioSnapshot {
            portfolio_id,
            timestamp,
            value: 1.0,
            net_contributions: 1.0,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            is_complete: true,
        }
    }

    fn priced_nothing(portfolio_id: u64, from: i64) -> RebuiltHistory {
        RebuiltHistory {
            portfolio_id,
            from,
            snapshots: None,
            gaps: [("btc".to_owned(), HistoryGap::Unreachable)].into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_rebuild_that_priced_nothing_drops_the_points_an_edit_invalidated_and_keeps_the_rest() {
        let (mut ledger, a, b) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        ledger.snapshot.historical_snapshots =
            vec![point(a, 10), point(a, 20), point(a, 30), point(b, 30)];
        ledger.snapshot.invalidated_after.insert(a, 20);
        let from = ledger.store_history(priced_nothing(a, 20), 100, 0);
        assert_eq!(from, 20);
        let kept: Vec<(u64, i64)> = ledger
            .snapshot()
            .historical_snapshots
            .iter()
            .map(|p| (p.portfolio_id, p.timestamp))
            .collect();
        assert_eq!(
            kept,
            [(a, 10), (b, 30)],
            "the edit's days are gone, nothing else"
        );
        assert!(ledger.snapshot().invalidated_after.is_empty());
        assert!(ledger.snapshot().unpriced_history.contains_key(&a));
    }

    #[test]
    fn a_rebuild_that_priced_nothing_after_no_edit_keeps_every_point() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        ledger.snapshot.historical_snapshots = vec![point(a, 10), point(a, 20)];
        ledger.snapshot.invalidated_after.remove(&a);
        assert_eq!(
            ledger.store_history(priced_nothing(a, 10), 100, 0),
            i64::MAX
        );
        assert_eq!(ledger.snapshot().historical_snapshots.len(), 2);
    }

    #[test]
    fn a_stored_mark_remembers_the_transactions_and_the_moment_it_was_built_from() {
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        ledger
            .add_transaction(transaction(1, a, "btc", 1.0, 50.0))
            .unwrap();
        let mut rebuilt = priced_nothing(a, 5);
        rebuilt.through = 77;
        ledger.store_history(rebuilt, 100, 0);
        let mark = &ledger.snapshot().unpriced_history[&a];
        assert_eq!(mark.through, 77);
        assert_eq!(
            mark.basis,
            crate::model::portfolio::history::transactions_fingerprint(
                &ledger.snapshot().transactions
            )
        );
    }

    #[test]
    fn a_key_that_changed_makes_only_the_marks_waiting_for_it_due() {
        let (mut ledger, a, b) = ledger_with_two_portfolios();
        let before = KeyState {
            configured: false,
            run: 1,
            revision: 0,
        };
        ledger.snapshot.unpriced_history.insert(
            a,
            UnpricedHistory {
                gaps: [("aapl".to_owned(), HistoryGap::NoKey)].into(),
                keys: [(DataSource::Alpaca, before)].into(),
                ..Default::default()
            },
        );
        ledger.snapshot.unpriced_history.insert(b, unpriced_btc(0));
        let unchanged = |_: DataSource| Some(before);
        let saved = |_: DataSource| {
            Some(KeyState {
                configured: true,
                run: 1,
                revision: 1,
            })
        };
        assert_eq!(
            ledger.keys_waited_for().collect::<HashSet<_>>(),
            HashSet::from([DataSource::Alpaca])
        );
        assert!(!ledger.wakes_for_keys(50, &unchanged));
        assert!(!ledger.retry_for_keys(50, &unchanged));
        assert!(ledger.wakes_for_keys(50, &saved));
        assert!(ledger.retry_for_keys(50, &saved));
        assert_eq!(ledger.snapshot().unpriced_history[&a].retry_at, Some(50));
        assert_eq!(ledger.snapshot().unpriced_history[&b].retry_at, None);
        assert!(!ledger.wakes_for_keys(60, &saved), "already due");
        assert!(
            !ledger.retry_for_keys(60, &saved),
            "nothing left to bring forward"
        );
    }

    /// Portfolio `a` bought BTC on day 10 and ETH on day 15, and a mark of a stretch from day 10
    /// whose ETH could not be priced, due now.
    fn marked_from_the_first_purchase() -> (PortfolioLedger, u64, i64) {
        use crate::model::portfolio::history::DAY_MS;
        let (mut ledger, a, _) = ledger_with_two_portfolios();
        let mut btc = transaction(1, a, "btc", 1.0, 50.0);
        btc.timestamp = 10 * DAY_MS;
        let mut eth = transaction(2, a, "eth", 1.0, 5.0);
        eth.timestamp = 15 * DAY_MS;
        ledger.add_transaction(btc).unwrap();
        ledger.add_transaction(eth).unwrap();
        let now = 20 * DAY_MS;
        ledger.snapshot.unpriced_history.insert(
            a,
            UnpricedHistory {
                from: 10 * DAY_MS,
                gaps: [("eth".to_owned(), HistoryGap::Unreachable)].into(),
                retry_at: Some(now - 1),
                attempts: 2,
                through: now - DAY_MS,
                ..Default::default()
            },
        );
        (ledger, a, now)
    }

    /// A rebuild of `a` from `from` that priced everything.
    fn priced_everything(a: u64, from: i64, now: i64) -> RebuiltHistory {
        RebuiltHistory {
            portfolio_id: a,
            from,
            through: now,
            snapshots: Some(Vec::new()),
            priced: ["btc".to_owned(), "eth".to_owned()].into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_due_mark_from_before_the_first_transaction_is_cleared_by_the_rebuild_it_asks_for() {
        use crate::model::portfolio::history::{DAY_MS, rebuild_start_fresh};
        let (mut ledger, a, now) = marked_from_the_first_purchase();
        // The first purchase is deleted: the stretch the mark describes began before what is left.
        ledger.delete_transaction(1).unwrap();
        let from = rebuild_start_fresh(a, ledger.snapshot(), now, 0).expect("due");
        assert_eq!(from, 15 * DAY_MS, "from the first transaction left");
        ledger.store_history(priced_everything(a, from, now), now, 0);
        assert!(
            ledger.snapshot().unpriced_history.is_empty(),
            "a rebuild of everything there is replaces the mark"
        );
    }

    #[test]
    fn a_pending_doubt_before_the_first_transaction_is_spent_by_the_rebuild_it_asks_for() {
        use crate::model::portfolio::history::{DAY_MS, rebuild_start_fresh};
        let (mut ledger, a, now) = marked_from_the_first_purchase();
        let mark = ledger.snapshot.unpriced_history.get_mut(&a).unwrap();
        mark.gaps = [("eth".to_owned(), HistoryGap::NotListed)].into();
        mark.doubts = [("eth".to_owned(), Doubt::Pending)].into();
        mark.retry_at = Some(now - 1);
        ledger.delete_transaction(1).unwrap();
        let from = rebuild_start_fresh(a, ledger.snapshot(), now, 0).expect("due");
        assert_eq!(from, 15 * DAY_MS);
        let mut still_unlisted = priced_everything(a, from, now);
        still_unlisted
            .gaps
            .insert("eth".to_owned(), HistoryGap::NotListed);
        still_unlisted.priced.remove("eth");
        ledger.store_history(still_unlisted, now, 0);
        let mark = &ledger.snapshot().unpriced_history[&a];
        assert_eq!(
            mark.doubts,
            BTreeMap::from([("eth".to_owned(), Doubt::Spent)]),
            "asked, and the answer stands"
        );
        assert!(!mark.is_due(now), "nothing is due again at once");
        assert_eq!(rebuild_start_fresh(a, ledger.snapshot(), now, 0), None);
    }
}
