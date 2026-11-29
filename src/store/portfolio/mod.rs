//! Portfolio ledger storage. `PortfolioLedger` persists whole snapshots, so each save replaces
//! the ledger tables in one transaction. Ported from `AppDatabase+Portfolio.swift`.

use crate::model::portfolio::gaps::UnpricedHistory;
use crate::model::portfolio::{
    Portfolio, PortfolioLedgerSnapshot, PortfolioSnapshot, PortfolioTransaction,
};
use crate::store::{Document, SettingEntries, Store};
use rusqlite::params;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const KEY_SELECTED: &str = "portfolio.selectedPortfolioID";
const KEY_INVALIDATED_AFTER: &str = "portfolio.invalidatedAfter";
const KEY_UNPRICED_HISTORY: &str = "portfolio.unpricedHistory";

impl Document for Portfolio {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

impl Store {
    /// Unlike the document list, a transaction or snapshot that no longer decodes fails the
    /// read: dropping one would silently change every balance after it. The unpriced marks are
    /// not the person's data but what the app worked out about it: see [`Self::unpriced_history`].
    pub fn portfolio_ledger(&self) -> rusqlite::Result<PortfolioLedgerSnapshot> {
        let transactions: Vec<PortfolioTransaction> =
            self.payloads_strict("SELECT payload FROM portfolio_transaction ORDER BY position")?;
        let historical_snapshots: Vec<PortfolioSnapshot> =
            self.payloads_strict("SELECT payload FROM portfolio_snapshot ORDER BY rowid")?;
        let unpriced_history = self.unpriced_history(&transactions, &historical_snapshots)?;
        Ok(PortfolioLedgerSnapshot {
            portfolios: self.documents_strict("portfolio")?,
            transactions,
            historical_snapshots,
            selected_portfolio_id: self.setting_strict(KEY_SELECTED)?,
            invalidated_after: self
                .setting_strict(KEY_INVALIDATED_AFTER)?
                .unwrap_or_default(),
            unpriced_history,
        })
    }

    /// The marks of what each portfolio's history leaves out, read one portfolio at a time: a mark
    /// this version cannot decode (one a newer build wrote, with a reason this one does not know)
    /// is not the person's data and must not stop the ledger from loading. It says only where its
    /// stretch began and that it is to be rebuilt, which writes a mark this version reads.
    ///
    /// A mark that cannot be read that far, or a setting that holds none at all, would leave stored
    /// points understated with nothing to say so or to mend them. It stands in as a mark that is
    /// due from the portfolio's first transaction: the mark of the portfolio it is for, or, with
    /// the whole setting unreadable, every portfolio with stored points.
    fn unpriced_history(
        &self,
        transactions: &[PortfolioTransaction],
        historical_snapshots: &[PortfolioSnapshot],
    ) -> rusqlite::Result<HashMap<u64, UnpricedHistory>> {
        let mut first: HashMap<u64, i64> = HashMap::new();
        for transaction in transactions {
            first
                .entry(transaction.portfolio_id)
                .and_modify(|first| *first = (*first).min(transaction.timestamp))
                .or_insert(transaction.timestamp);
        }
        let from_the_start =
            |id: u64| Some((id, UnpricedHistory::to_rebuild_from(*first.get(&id)?)));
        Ok(match self.setting_entries(KEY_UNPRICED_HISTORY)? {
            SettingEntries::Missing => HashMap::new(),
            SettingEntries::Unreadable => historical_snapshots
                .iter()
                .filter_map(|point| from_the_start(point.portfolio_id))
                .collect(),
            SettingEntries::Entries(entries) => entries
                .into_iter()
                .filter_map(|(id, entry)| {
                    let readable = serde_json::from_value(entry.clone()).ok().or_else(|| {
                        let from = entry.get("from")?.as_i64()?;
                        Some(UnpricedHistory::to_rebuild_from(from))
                    });
                    match readable {
                        Some(mark) => Some((id, mark)),
                        None => from_the_start(id),
                    }
                })
                .collect(),
        })
    }

    /// Remembers which portfolio is selected, without rewriting the ledger.
    pub fn set_selected_portfolio(&self, id: Option<u64>) -> rusqlite::Result<()> {
        match id {
            Some(id) => self.set_setting(KEY_SELECTED, &id),
            None => self.remove_setting(KEY_SELECTED),
        }
    }

    /// Replaces one portfolio's value history from `from` on with `snapshots`, and stores the
    /// updated stale and unpriced marks, touching nothing else: a rebuild must not rewrite every
    /// transaction.
    pub fn replace_portfolio_history(
        &self,
        portfolio_id: u64,
        from: i64,
        snapshots: &[PortfolioSnapshot],
        invalidated_after: &HashMap<u64, i64>,
        unpriced_history: &HashMap<u64, UnpricedHistory>,
    ) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            self.connection.execute(
                "DELETE FROM portfolio_snapshot WHERE portfolio_id = ?1 AND timestamp >= ?2",
                params![portfolio_id.to_string(), from],
            )?;
            let mut insert = self.connection.prepare(
                "INSERT INTO portfolio_snapshot (portfolio_id, timestamp, payload) VALUES (?1, ?2, ?3)",
            )?;
            // A portfolio a sync deleted meanwhile is not given points again.
            let held = self.portfolio_ids()?.contains(&portfolio_id);
            for value in snapshots.iter().filter(|_| held) {
                insert.execute(params![
                    value.portfolio_id.to_string(),
                    value.timestamp,
                    json(value)?,
                ])?;
            }
            drop(insert);
            self.set_marks(KEY_INVALIDATED_AFTER, invalidated_after)?;
            self.set_marks(KEY_UNPRICED_HISTORY, unpriced_history)
        })
    }

    /// Stores what the history leaves unpriced and nothing else: a rebuild that priced nothing
    /// changes no point.
    pub fn set_unpriced_history(
        &self,
        unpriced_history: &HashMap<u64, UnpricedHistory>,
    ) -> rusqlite::Result<()> {
        self.set_marks(KEY_UNPRICED_HISTORY, unpriced_history)
    }

    pub fn save_portfolio_ledger(
        &self,
        snapshot: &PortfolioLedgerSnapshot,
    ) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            self.replace_documents("portfolio", &snapshot.portfolios)?;

            let rows = snapshot
                .transactions
                .iter()
                .map(|value| {
                    Ok(TransactionRow {
                        id: value.id.to_string(),
                        portfolio_id: value.portfolio_id.to_string(),
                        timestamp: value.timestamp,
                        payload: json(value)?,
                    })
                })
                .collect::<rusqlite::Result<Vec<_>>>()?;
            self.replace_transaction_rows(&rows)?;

            self.connection
                .execute("DELETE FROM portfolio_snapshot", [])?;
            let mut history = self.connection.prepare(
                "INSERT INTO portfolio_snapshot (portfolio_id, timestamp, payload) VALUES (?1, ?2, ?3)",
            )?;
            for value in &snapshot.historical_snapshots {
                history.execute(params![
                    value.portfolio_id.to_string(),
                    value.timestamp,
                    json(value)?,
                ])?;
            }

            match snapshot.selected_portfolio_id {
                Some(id) => self.set_setting(KEY_SELECTED, &id)?,
                None => self.remove_setting(KEY_SELECTED)?,
            }
            self.set_marks(KEY_INVALIDATED_AFTER, &snapshot.invalidated_after)?;
            self.set_marks(KEY_UNPRICED_HISTORY, &snapshot.unpriced_history)
        })
    }
}

/// One row of `portfolio_transaction`, ready to store.
struct TransactionRow {
    id: String,
    portfolio_id: String,
    timestamp: i64,
    payload: String,
}

impl Store {
    /// Replaces every transaction, queueing the differences for sync in the same transaction.
    fn replace_transaction_rows(&self, rows: &[TransactionRow]) -> rusqlite::Result<()> {
        let old = self.tracked_old_transactions()?;
        self.connection
            .execute("DELETE FROM portfolio_transaction", [])?;
        let mut insert = self.connection.prepare(
            "INSERT INTO portfolio_transaction (id, portfolio_id, timestamp, position, payload)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (position, row) in rows.iter().enumerate() {
            insert.execute(params![
                row.id,
                row.portfolio_id,
                row.timestamp,
                position as i64,
                row.payload,
            ])?;
        }
        drop(insert);
        if let Some(old) = old {
            let new: Vec<(String, String)> = rows
                .iter()
                .map(|row| (row.id.clone(), row.payload.clone()))
                .collect();
            self.track_transactions(&old, &new)?;
        }
        Ok(())
    }

    /// Replaces the transactions with rows that were already checked against the model, exactly
    /// as stored (a typed round trip could add fields an older Mac does not know).
    pub(crate) fn replace_raw_transactions(
        &self,
        rows: &[serde_json::Value],
    ) -> rusqlite::Result<()> {
        let rows = rows
            .iter()
            .map(|row| {
                let number = |key: &str| row.get(key).and_then(serde_json::Value::as_u64);
                Ok(TransactionRow {
                    id: number("id").map(|n| n.to_string()).ok_or_else(missing)?,
                    portfolio_id: number("portfolio_id")
                        .map(|n| n.to_string())
                        .ok_or_else(missing)?,
                    timestamp: row
                        .get("timestamp")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_default(),
                    payload: row.to_string(),
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.in_savepoint("replace_transactions", || {
            self.replace_transaction_rows(&rows)
        })
    }

    /// Valuation history is derived from the ledger, so a change to the ledger invalidates it
    /// from the earliest affected moment: later snapshots go, and the portfolio is marked stale.
    pub(crate) fn invalidate_portfolio_history(
        &self,
        from: &std::collections::BTreeMap<u64, i64>,
    ) -> rusqlite::Result<()> {
        let mut stale: std::collections::HashMap<u64, i64> = self
            .setting_strict(KEY_INVALIDATED_AFTER)?
            .unwrap_or_default();
        for (portfolio, moment) in from {
            stale
                .entry(*portfolio)
                .and_modify(|current| *current = (*current).min(*moment))
                .or_insert(*moment);
            self.connection.execute(
                "DELETE FROM portfolio_snapshot WHERE portfolio_id = ?1 AND timestamp >= ?2",
                params![portfolio.to_string(), moment],
            )?;
        }
        self.set_setting(KEY_INVALIDATED_AFTER, &stale)
    }

    /// A deleted portfolio's valuation history, and the selection if it pointed there.
    pub(crate) fn forget_portfolio_history(
        &self,
        portfolios: &std::collections::BTreeSet<u64>,
    ) -> rusqlite::Result<()> {
        let mut stale: std::collections::HashMap<u64, i64> = self
            .setting_strict(KEY_INVALIDATED_AFTER)?
            .unwrap_or_default();
        let selected: Option<u64> = self.setting_strict(KEY_SELECTED)?;
        for portfolio in portfolios {
            stale.remove(portfolio);
            self.connection.execute(
                "DELETE FROM portfolio_snapshot WHERE portfolio_id = ?1",
                [portfolio.to_string()],
            )?;
            if selected == Some(*portfolio) {
                self.remove_setting(KEY_SELECTED)?;
            }
        }
        self.set_marks(KEY_INVALIDATED_AFTER, &stale)?;
        // The marks are left as they are stored: deleting a portfolio needs none of them read, and
        // an unreadable setting keeps saying so for the portfolios that remain.
        if let SettingEntries::Entries(mut unpriced) = self.setting_entries(KEY_UNPRICED_HISTORY)? {
            unpriced.retain(|id, _| !portfolios.contains(id));
            self.set_marks(KEY_UNPRICED_HISTORY, &unpriced)?;
        }
        Ok(())
    }

    /// The ids of the portfolios the store holds.
    fn portfolio_ids(&self) -> rusqlite::Result<HashSet<u64>> {
        let mut statement = self.connection.prepare("SELECT id FROM portfolio")?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
    }

    /// Stores a map of per-portfolio marks, or removes the key when there are none. A mark is of
    /// a portfolio the store holds: the ledger that is written from may be older than a sync that
    /// deleted one, and must not bring it back in what it leaves behind.
    fn set_marks<V: Serialize>(&self, key: &str, marks: &HashMap<u64, V>) -> rusqlite::Result<()> {
        let held = self.portfolio_ids()?;
        let marks: HashMap<&u64, &V> = marks.iter().filter(|(id, _)| held.contains(id)).collect();
        if marks.is_empty() {
            self.remove_setting(key)
        } else {
            self.set_setting(key, &marks)
        }
    }
}

fn missing() -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
        "a transaction has no numeric id",
    )))
}

fn json<T: Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

#[cfg(test)]
mod tests;
