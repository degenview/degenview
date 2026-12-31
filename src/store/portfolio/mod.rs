//! Portfolio ledger storage. `PortfolioLedger` persists whole snapshots, so each save replaces
//! the ledger tables in one transaction. Ported from `AppDatabase+Portfolio.swift`.

use crate::model::portfolio::gaps::UnpricedHistory;
use crate::model::portfolio::history::within_the_calendar;
use crate::model::portfolio::{Portfolio, PortfolioLedgerSnapshot, PortfolioSnapshot};
use crate::store::{Document, SettingEntries, Store};
use rusqlite::params;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const KEY_SELECTED: &str = "portfolio.selectedPortfolioID";
const KEY_INVALIDATED_AFTER: &str = "portfolio.invalidatedAfter";
const KEY_UNPRICED_HISTORY: &str = "portfolio.unpricedHistory";
/// Whether every stored point counts its contributions in its portfolio's currency, or is marked to
/// be rebuilt: see [`Store::mark_unconverted_history`].
const KEY_CONVERTED_HISTORY: &str = "portfolio.convertedHistory";

impl Document for Portfolio {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

impl Store {
    /// Unlike the document list, a transaction or snapshot that no longer decodes fails the
    /// read: dropping one would silently change every balance after it. The stale days and the
    /// unpriced marks are not the person's data but what the app worked out about it: see
    /// [`Self::derived_entries`].
    pub fn portfolio_ledger(&self) -> rusqlite::Result<PortfolioLedgerSnapshot> {
        Ok(PortfolioLedgerSnapshot {
            portfolios: self.documents_strict("portfolio")?,
            transactions: self
                .payloads_strict("SELECT payload FROM portfolio_transaction ORDER BY position")?,
            historical_snapshots: self
                .payloads_strict("SELECT payload FROM portfolio_snapshot ORDER BY rowid")?,
            selected_portfolio_id: self.setting_strict(KEY_SELECTED)?,
            invalidated_after: self.invalidated_after()?,
            unpriced_history: self.unpriced_history()?,
        })
    }

    /// The day each portfolio's stored history is stale from, after an edit to its transactions.
    /// An entry that cannot be read stands in as "stale from the first transaction", which asks
    /// for the whole history again.
    fn invalidated_after(&self) -> rusqlite::Result<HashMap<u64, i64>> {
        self.derived_entries(
            KEY_INVALIDATED_AFTER,
            |entry| entry.as_i64().map(within_the_calendar),
            |first| first,
        )
    }

    /// The marks of what each portfolio's history leaves out: a mark this version cannot decode
    /// (one a newer build wrote, with a reason this one does not know) says only where its stretch
    /// began and that it is to be rebuilt, which writes a mark this version reads.
    fn unpriced_history(&self) -> rusqlite::Result<HashMap<u64, UnpricedHistory>> {
        self.derived_entries(
            KEY_UNPRICED_HISTORY,
            |entry| {
                serde_json::from_value(entry.clone()).ok().or_else(|| {
                    Some(UnpricedHistory::to_rebuild_from(
                        entry.get("from")?.as_i64()?,
                    ))
                })
            },
            UnpricedHistory::to_rebuild_from,
        )
    }

    /// A per-portfolio setting the app works out about the person's data, read one portfolio at a
    /// time: what it cannot read is not the person's data and must not stop the ledger from
    /// loading, nor, left out, leave stored points understated with nothing to say so or to mend
    /// them. An entry `read` cannot make anything of is `from_the_start` of the portfolio's first
    /// transaction; with the whole setting unreadable, so is every portfolio with stored points.
    fn derived_entries<V>(
        &self,
        key: &str,
        read: impl Fn(&serde_json::Value) -> Option<V>,
        from_the_start: impl Fn(i64) -> V,
    ) -> rusqlite::Result<HashMap<u64, V>> {
        let entries = match self.setting_entries(key)? {
            SettingEntries::Missing => return Ok(HashMap::new()),
            SettingEntries::Unreadable => None,
            SettingEntries::Entries(entries) => Some(entries),
        };
        let first = self.first_transactions()?;
        let from_the_start = |id: u64| Some((id, from_the_start(*first.get(&id)?)));
        Ok(match entries {
            None => self
                .portfolios_with_points()?
                .into_iter()
                .filter_map(from_the_start)
                .collect(),
            Some(entries) => entries
                .into_iter()
                .filter_map(|(id, entry)| match read(&entry) {
                    Some(value) => Some((id, value)),
                    None => from_the_start(id),
                })
                .collect(),
        })
    }

    /// Marks, once, the history an older version stored for a portfolio with transactions in
    /// another currency: it added their amounts to the portfolio's own unconverted. The mark asks
    /// for a rebuild from the first of them and drops no point, so what is stored stays until the
    /// rates and prices are there, however long that takes.
    pub(super) fn mark_unconverted_history(&self) -> rusqlite::Result<()> {
        if self.setting::<bool>(KEY_CONVERTED_HISTORY).is_some()
            || self.portfolios_with_points()?.is_empty()
        {
            return Ok(());
        }
        self.in_transaction(|| {
            let mut ledger = self.portfolio_ledger()?;
            let with_points = self.portfolios_with_points()?;
            for portfolio in &ledger.portfolios {
                let first = ledger
                    .transactions
                    .iter()
                    .filter(|tx| {
                        tx.portfolio_id == portfolio.id && tx.needs_rate_to(portfolio.base_currency)
                    })
                    .map(|tx| tx.timestamp)
                    .min();
                let Some(first) = first.filter(|_| with_points.contains(&portfolio.id)) else {
                    continue;
                };
                let due = UnpricedHistory::to_rebuild_from(first);
                ledger
                    .unpriced_history
                    .entry(portfolio.id)
                    .and_modify(|mark| {
                        mark.from = mark.from.min(due.from);
                        mark.retry_at = due.retry_at;
                    })
                    .or_insert(due);
            }
            self.set_marks(KEY_UNPRICED_HISTORY, &ledger.unpriced_history)?;
            self.set_setting(KEY_CONVERTED_HISTORY, &true)
        })
    }

    /// The moment of each portfolio's first transaction.
    fn first_transactions(&self) -> rusqlite::Result<HashMap<u64, i64>> {
        let mut statement = self.connection.prepare(
            "SELECT portfolio_id, MIN(timestamp) FROM portfolio_transaction GROUP BY portfolio_id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, first)| Some((id.parse().ok()?, first)))
            .collect())
    }

    /// The portfolios that have stored history points.
    fn portfolios_with_points(&self) -> rusqlite::Result<HashSet<u64>> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT portfolio_id FROM portfolio_snapshot")?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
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
            // The first points there are: none of an older version's to look for later.
            if self.portfolios_with_points()?.is_empty() {
                self.set_setting(KEY_CONVERTED_HISTORY, &true)?;
            }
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
        self.in_transaction(|| self.replace_transaction_rows(&rows))
    }

    /// Valuation history is derived from the ledger, so a change to the ledger invalidates it
    /// from the earliest affected moment: later snapshots go, and the portfolio is marked stale.
    pub(crate) fn invalidate_portfolio_history(
        &self,
        from: &std::collections::BTreeMap<u64, i64>,
    ) -> rusqlite::Result<()> {
        let mut stale = self.invalidated_after()?;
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
        let mut stale = self.invalidated_after()?;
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
