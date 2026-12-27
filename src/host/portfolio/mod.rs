//! Stateful bridge between the portfolio ledger, SQLite, and the Portfolio tab in
//! `ui::portfolio::tab`.
//!
//! Mutations are copy-on-write: validate against a candidate ledger, persist its complete
//! snapshot, and publish it only after SQLite succeeds. A failed initial load permanently blocks
//! writes for this host instance so corrupt data can never be replaced by an empty snapshot.

pub mod card;
pub mod import_flow;

use crate::clock::now_ms;
use crate::model::portfolio::gaps::KeyState;
use crate::model::portfolio::history::{
    Bases, RebuiltHistory, rebuild_start, transactions_fingerprint,
};
use crate::model::portfolio::ledger::PortfolioLedger;
use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioError, PortfolioLedgerSnapshot,
    PortfolioSnapshot, PortfolioTransaction,
};
use crate::service::keychain::api_keys;
use crate::service::keychain::key_standing::{self, KeyStamp};
use crate::service::notify::Notify;
use crate::service::portfolio::history::{HistoryRebuilder, HistoryResult};
use crate::service::portfolio::quotes::PortfolioFxRates;
use crate::service::system::timezone::local_utc_offset_secs;
use crate::service::work_queue::{self, Pending};
use crate::store::{SharedStore, Store};
use degenview_market_core::DataSource;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum PortfolioHostError {
    #[error("Could not load portfolios: {0}")]
    Load(String),
    #[error("{}", .0.message())]
    Mutation(PortfolioError),
    #[error("Could not save portfolios: {0}")]
    Persistence(String),
    #[error("The portfolio database is unavailable.")]
    StoreUnavailable,
}

pub struct PortfolioHost {
    store: SharedStore,
    ledger: PortfolioLedger,
    load_error: Option<PortfolioHostError>,
    last_error: Option<PortfolioHostError>,
    history: HistoryRebuilder,
    /// What `rebuild_start` knows of the portfolios' transactions in `ledger`.
    bases: Bases,
    /// How many ledgers have been published, so what is worked out from the ledger is worked out
    /// again only when it is another one.
    revision: u64,
    /// Until when a wake-up for a saved key that could not be stored is not tried again.
    keys_paused_until: i64,
    /// A worker finding out whether the keys marks wait for are saved, which a frame cannot.
    sampling: Option<Pending<()>>,
}

/// Whether the history of `portfolio` is kept current: it is in view, and not archived.
fn is_driven(scope: &HashSet<u64>, portfolio: &Portfolio) -> bool {
    scope.contains(&portfolio.id) && !portfolio.is_archived
}

/// How long a mark that could not be saved is left alone before the next try.
const SAVE_RETRY_MS: i64 = 60_000;

/// How the host asks after the key a source needs.
#[derive(Clone, Copy)]
struct Keys {
    /// What is known without asking anyone, so a frame may call it: lock-free, no Keychain.
    known: fn(DataSource) -> Option<KeyStamp>,
    /// Finds out, which can block on the Keychain: for a worker only.
    sample: fn(DataSource) -> Option<KeyState>,
    /// Which run of the app this is.
    run: fn() -> u64,
}

impl Keys {
    /// The app's key stores.
    const APP: Self = Self {
        known: api_keys::key_stamp,
        sample: |source| state_of(api_keys::sample_key(source)?),
        run: key_standing::run,
    };
}

/// The state of a key, once it is known whether it is saved.
fn state_of(stamp: KeyStamp) -> Option<KeyState> {
    Some(KeyState {
        configured: stamp.configured?,
        run: stamp.run,
        revision: stamp.revision,
    })
}

impl PortfolioHost {
    /// The store the host reads and writes, for the sheets that keep their own settings.
    pub fn store(&self) -> &SharedStore {
        &self.store
    }

    pub fn load(store: SharedStore) -> Self {
        let loaded = store
            .lock()
            .map_err(|_| PortfolioHostError::StoreUnavailable)
            .and_then(|store| {
                store
                    .portfolio_ledger()
                    .map_err(|error| PortfolioHostError::Load(error.to_string()))
            });
        match loaded {
            Ok(snapshot) => Self {
                store,
                ledger: PortfolioLedger::new(snapshot),
                load_error: None,
                last_error: None,
                history: HistoryRebuilder::default(),
                bases: Bases::default(),
                revision: 0,
                keys_paused_until: 0,
                sampling: None,
            },
            Err(error) => Self {
                store,
                ledger: PortfolioLedger::new(PortfolioLedgerSnapshot::default()),
                load_error: Some(error.clone()),
                last_error: Some(error),
                history: HistoryRebuilder::default(),
                bases: Bases::default(),
                revision: 0,
                keys_paused_until: 0,
                sampling: None,
            },
        }
    }

    pub fn snapshot(&self) -> &PortfolioLedgerSnapshot {
        self.ledger.snapshot()
    }

    /// Which ledger [`Self::snapshot`] is: it changes whenever another one is published.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Re-reads the ledger after iCloud sync changed it underneath. A ledger that cannot be read
    /// leaves the one in memory alone; a selection that no longer exists falls back to the first
    /// portfolio.
    pub fn reload(&mut self) {
        let loaded = self
            .store
            .lock()
            .map_err(|_| PortfolioHostError::StoreUnavailable)
            .and_then(|store| {
                store
                    .portfolio_ledger()
                    .map_err(|error| PortfolioHostError::Load(error.to_string()))
            });
        match loaded {
            Ok(mut snapshot) => {
                let selected_exists = snapshot
                    .selected_portfolio_id
                    .is_some_and(|id| snapshot.portfolios.iter().any(|p| p.id == id));
                if !selected_exists {
                    snapshot.selected_portfolio_id = snapshot.portfolios.first().map(|p| p.id);
                }
                self.replace_ledger(PortfolioLedger::new(snapshot));
                self.load_error = None;
            }
            Err(error) => self.last_error = Some(error),
        }
    }

    /// Keeps the daily value history of `scope` current: stores what finished rebuilding and
    /// starts a rebuild for any portfolio whose history is missing days, or left out an asset
    /// and is due to try again. A result is dropped when the ledger changed under it (the next
    /// frame starts a fresh one).
    pub fn drive_history(
        &mut self,
        ctx: &egui::Context,
        scope: &HashSet<u64>,
        now_ms: i64,
        fx: &Arc<dyn PortfolioFxRates>,
    ) {
        self.drive_history_with(ctx, scope, now_ms, fx, Keys::APP);
    }

    /// [`Self::drive_history`] with `keys` asking after the key a source needs.
    fn drive_history_with(
        &mut self,
        ctx: &egui::Context,
        scope: &HashSet<u64>,
        now_ms: i64,
        fx: &Arc<dyn PortfolioFxRates>,
        keys: Keys,
    ) {
        if self.load_error.is_some() {
            return;
        }
        self.follow_marks(ctx, now_ms, keys);
        for result in self.history.poll(now_ms) {
            self.accept_rebuilt(result, now_ms);
        }
        let snapshot = self.ledger.snapshot();
        let mut starts = Vec::new();
        for portfolio in snapshot
            .portfolios
            .iter()
            .filter(|portfolio| is_driven(scope, portfolio))
        {
            if !self.history.can_start(portfolio.id, now_ms) {
                continue;
            }
            if let Some(from) = rebuild_start(
                portfolio.id,
                snapshot,
                now_ms,
                local_utc_offset_secs,
                &mut self.bases,
            ) {
                let transactions: Vec<PortfolioTransaction> = snapshot
                    .transactions
                    .iter()
                    .filter(|transaction| transaction.portfolio_id == portfolio.id)
                    .cloned()
                    .collect();
                let mark = snapshot.unpriced_history.get(&portfolio.id).cloned();
                starts.push((portfolio.clone(), transactions, mark, from));
            }
        }
        for (portfolio, transactions, mark, from) in starts {
            self.history.start(
                ctx,
                &portfolio,
                transactions,
                mark,
                from,
                now_ms,
                local_utc_offset_secs,
                keys.sample,
                Arc::clone(fx),
            );
        }
        // Nothing else draws an idle window: ask for the frame at which a stretch is due again.
        if let Some(at) = self.next_history_wake(scope, now_ms) {
            ctx.request_repaint_after(std::time::Duration::from_millis(
                u64::try_from(at - now_ms).unwrap_or_default(),
            ));
        }
    }

    /// The next moment after `now_ms` at which the history of `scope` needs a frame to go on, with
    /// nothing drawn before it: a stretch due again (a venue's wait, the day a refused key waits,
    /// the first moment of the next day), a rebuild that was held back being allowed again, or a
    /// mark that could not be saved being tried again.
    fn next_history_wake(&self, scope: &HashSet<u64>, now_ms: i64) -> Option<i64> {
        let snapshot = self.ledger.snapshot();
        let of_portfolios = snapshot
            .portfolios
            .iter()
            .filter(|portfolio| is_driven(scope, portfolio))
            .flat_map(|portfolio| {
                [
                    snapshot
                        .unpriced_history
                        .get(&portfolio.id)
                        .and_then(|mark| mark.next_wake(now_ms, local_utc_offset_secs)),
                    self.history.next_start(portfolio.id, now_ms),
                ]
            })
            .flatten();
        of_portfolios
            .chain(Some(self.keys_paused_until).filter(|until| *until > now_ms))
            .min()
    }

    /// Whether any of `scope`'s history is being rebuilt right now.
    pub fn is_rebuilding_history(&self, scope: &HashSet<u64>) -> bool {
        scope.iter().any(|id| self.history.is_rebuilding(*id))
    }

    pub fn load_failed(&self) -> bool {
        self.load_error.is_some()
    }

    pub fn last_error(&self) -> Option<&PortfolioHostError> {
        self.last_error.as_ref()
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    pub fn create_portfolio(
        &mut self,
        name: &str,
        currency: PortfolioCurrency,
    ) -> Result<u64, PortfolioHostError> {
        self.mutate(|ledger| ledger.create_portfolio(name, currency))
    }

    /// Changing the selection writes the one setting, not the whole ledger: it happens on a
    /// click, on the UI thread, with the store locked.
    pub fn select(&mut self, id: Option<u64>) -> Result<(), PortfolioHostError> {
        self.ensure_loaded()?;
        if let Some(id) = id
            && !self.ledger.snapshot().portfolios.iter().any(|p| p.id == id)
        {
            return self.fail(PortfolioHostError::Mutation(
                PortfolioError::PortfolioNotFound,
            ));
        }
        if let Err(error) = self.save_setting(|store| store.set_selected_portfolio(id)) {
            return self.fail(error);
        }
        // Checked above: this only moves the in-memory selection to match what was saved.
        let _ = self.ledger.select(id);
        self.last_error = None;
        Ok(())
    }

    pub fn update_portfolio(&mut self, portfolio: Portfolio) -> Result<(), PortfolioHostError> {
        self.mutate(move |ledger| ledger.update_portfolio(portfolio))
    }

    pub fn duplicate_portfolio(&mut self, id: u64) -> Result<u64, PortfolioHostError> {
        self.mutate(|ledger| ledger.duplicate_portfolio(id))
    }

    pub fn reorder(
        &mut self,
        from: &[usize],
        destination: usize,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(|ledger| {
            ledger.reorder(from, destination);
            Ok(())
        })
    }

    pub fn delete_portfolio(&mut self, id: u64) -> Result<(), PortfolioHostError> {
        self.mutate(|ledger| ledger.delete_portfolio(id))
    }

    pub fn add_transaction(
        &mut self,
        transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(move |ledger| ledger.add_transaction(transaction))
    }

    pub fn update_transaction(
        &mut self,
        transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(move |ledger| ledger.update_transaction(transaction))
    }

    // MARK: Preferences

    /// Whether amounts are hidden. Stored on its own, so it outlives any ledger change.
    pub fn privacy_mode(&self) -> bool {
        self.store
            .lock()
            .ok()
            .and_then(|store| store.setting::<bool>(PRIVACY_KEY))
            .unwrap_or(false)
    }

    /// A choice that cannot be saved would come back reverted after a restart: say so.
    pub fn set_privacy_mode(&mut self, on: bool) {
        let saved = self.save_setting(|store| store.set_setting(PRIVACY_KEY, &on));
        self.report(saved);
    }

    /// The currency amounts were last shown in for a selection (one portfolio, or all of them);
    /// before any choice, the portfolio's own currency, or dollars for all.
    pub fn reporting_currency_for(&self, selection: Option<u64>) -> PortfolioCurrency {
        let saved = self
            .store
            .lock()
            .ok()
            .and_then(|store| store.setting::<ReportingPreferences>(REPORTING_KEY))
            .and_then(|preferences| {
                preferences
                    .currencies
                    .get(&preference_key(selection))
                    .copied()
            });
        saved.unwrap_or_else(|| native_currency(self.ledger.snapshot(), selection))
    }

    pub fn set_reporting_currency(&mut self, selection: Option<u64>, currency: PortfolioCurrency) {
        let saved = self.save_setting(|store| {
            let mut preferences = store
                .setting::<ReportingPreferences>(REPORTING_KEY)
                .unwrap_or_default();
            preferences
                .currencies
                .insert(preference_key(selection), currency);
            store.set_setting(REPORTING_KEY, &preferences)
        });
        self.report(saved);
    }

    fn save_setting(
        &self,
        write: impl FnOnce(&Store) -> rusqlite::Result<()>,
    ) -> Result<(), PortfolioHostError> {
        let store = self
            .store
            .lock()
            .map_err(|_| PortfolioHostError::StoreUnavailable)?;
        write(&store).map_err(|error| PortfolioHostError::Persistence(error.to_string()))
    }

    /// Keeps a failure for the error sheet; a success leaves any earlier one alone.
    fn report(&mut self, result: Result<(), PortfolioHostError>) {
        if let Err(error) = result {
            self.last_error = Some(error);
        }
    }

    /// Moves every transaction of one asset (in `portfolio_ids`) to another market. All or
    /// nothing: the ledger re-checks each affected portfolio's holdings before it commits.
    pub fn remap_asset(
        &mut self,
        source_key: &str,
        destination: &PortfolioAsset,
        portfolio_ids: &HashSet<u64>,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(|ledger| ledger.remap_asset(source_key, destination, portfolio_ids))
    }

    pub fn delete_transaction(&mut self, id: u64) -> Result<(), PortfolioHostError> {
        self.mutate(|ledger| ledger.delete_transaction(id))
    }

    pub fn import_transactions(
        &mut self,
        transactions: Vec<PortfolioTransaction>,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(move |ledger| ledger.import_transactions(transactions))
    }

    /// Record one manual transaction: the ledger mints the id internally; the caller supplies
    /// `created_at` / `updated_at` and they are preserved (not re-stamped).
    pub fn record_manual_transaction(
        &mut self,
        transaction: PortfolioTransaction,
    ) -> Result<(), PortfolioHostError> {
        self.mutate(move |ledger| ledger.record_manual_transaction(transaction))
    }

    /// Stores a finished rebuild, if the portfolio still has the transactions it was computed
    /// from. The result is for those: if the portfolio has changed since, it is dropped and the
    /// next frame starts a fresh rebuild.
    fn accept_rebuilt(&mut self, result: HistoryResult, now_ms: i64) {
        let Some(rebuilt) = result.history else {
            return;
        };
        let basis = transactions_fingerprint(
            self.ledger
                .snapshot()
                .transactions
                .iter()
                .filter(|transaction| transaction.portfolio_id == result.portfolio_id),
        );
        if basis == result.basis && self.store_history(rebuilt, now_ms).is_err() {
            // `store_history` has told the error sheet. Without a pause the next frame
            // would rebuild the same days and fail the same way.
            self.history.defer(result.portfolio_id, now_ms);
        }
    }

    /// Stores a rebuilt stretch of one portfolio's history. Only that stretch and the stale and
    /// unpriced marks are written; a background save does not dismiss an error the user has not
    /// seen.
    pub fn store_history(
        &mut self,
        rebuilt: RebuiltHistory,
        now_ms: i64,
    ) -> Result<(), PortfolioHostError> {
        self.ensure_loaded()?;
        let portfolio_id = rebuilt.portfolio_id;
        let mut candidate = PortfolioLedger::new(self.ledger.snapshot().clone());
        let from = candidate.store_history(rebuilt, now_ms, local_utc_offset_secs);
        let stored = candidate.snapshot();
        let stretch: Vec<PortfolioSnapshot> = stored
            .historical_snapshots
            .iter()
            .filter(|point| point.portfolio_id == portfolio_id && point.timestamp >= from)
            .cloned()
            .collect();
        let saved = self.save_setting(|store| {
            store.replace_portfolio_history(
                portfolio_id,
                from,
                &stretch,
                &stored.invalidated_after,
                &stored.unpriced_history,
            )
        });
        if let Err(error) = saved {
            return self.fail(error);
        }
        self.replace_ledger(candidate);
        Ok(())
    }

    /// Makes due what is worth asking again outside its wait: a stretch that waits for an API key
    /// once the key is saved, removed or replaced (`keys` says how the keys stand), and a stretch
    /// that waits for a venue to recover, once in each run of the app, since the venue may have
    /// recovered while the app was closed. The marks remember what they wait for and which run
    /// asked last, so the app starting changes nothing for a key, and a key of another provider
    /// nothing at all; a mark that could not be saved is found again, after a pause.
    ///
    /// Runs every frame, so it reads only what the key stores keep in atomics. A key whose state
    /// is not known yet (the first sight after launch) is looked up by a worker, and ignored until
    /// that has answered.
    fn follow_marks(&mut self, notify: impl Into<Notify>, now_ms: i64, keys: Keys) {
        self.sample_unknown_keys(notify, keys);
        let known = |source| (keys.known)(source).and_then(state_of);
        let run = (keys.run)();
        if now_ms < self.keys_paused_until
            || !(self.ledger.wakes_for_keys(now_ms, &known)
                || self.ledger.wakes_for_run(now_ms, run))
        {
            return;
        }
        let mut candidate = PortfolioLedger::new(self.ledger.snapshot().clone());
        candidate.retry_for_keys(now_ms, &known);
        candidate.retry_for_run(now_ms, run);
        let saved = self.save_setting(|store| {
            store.set_unpriced_history(&candidate.snapshot().unpriced_history)
        });
        match saved {
            Ok(()) => self.replace_ledger(candidate),
            Err(error) => {
                self.keys_paused_until = now_ms + SAVE_RETRY_MS;
                self.report(Err(error));
            }
        }
    }

    /// Has a worker find out whether the keys some mark waits for are saved, for those a frame does
    /// not know yet, one lookup at a time.
    fn sample_unknown_keys(&mut self, notify: impl Into<Notify>, keys: Keys) {
        if let Some(sampling) = &mut self.sampling {
            if sampling.poll_or(|| ()).is_none() {
                return;
            }
            self.sampling = None;
        }
        let mut unknown: Vec<DataSource> = Vec::new();
        for source in self.ledger.keys_waited_for() {
            let not_known = (keys.known)(source).is_some_and(|stamp| stamp.configured.is_none());
            if not_known && !unknown.contains(&source) {
                unknown.push(source);
            }
        }
        if unknown.is_empty() {
            return;
        }
        self.sampling = Some(work_queue::start(Some(notify.into()), move || {
            for source in unknown {
                (keys.sample)(source);
            }
        }));
    }

    /// Publishes `ledger` in place of the one in memory, which the fingerprints were read from.
    fn replace_ledger(&mut self, ledger: PortfolioLedger) {
        self.ledger = ledger;
        self.bases.clear();
        self.revision += 1;
    }

    fn ensure_loaded(&mut self) -> Result<(), PortfolioHostError> {
        if let Some(error) = self.load_error.clone() {
            self.last_error = Some(error.clone());
            return Err(error);
        }
        Ok(())
    }

    fn mutate<T>(
        &mut self,
        mutation: impl FnOnce(&mut PortfolioLedger) -> Result<T, PortfolioError>,
    ) -> Result<T, PortfolioHostError> {
        self.ensure_loaded()?;

        let mut candidate = PortfolioLedger::new(self.ledger.snapshot().clone());
        let value = match mutation(&mut candidate) {
            Ok(value) => value,
            Err(error) => return self.fail(PortfolioHostError::Mutation(error)),
        };
        let saved = self
            .store
            .lock()
            .map_err(|_| PortfolioHostError::StoreUnavailable)
            .and_then(|store| {
                store
                    .save_portfolio_ledger(candidate.snapshot())
                    .map_err(|error| PortfolioHostError::Persistence(error.to_string()))
            });
        if let Err(error) = saved {
            return self.fail(error);
        }

        self.replace_ledger(candidate);
        self.last_error = None;
        Ok(value)
    }

    fn fail<T>(&mut self, error: PortfolioHostError) -> Result<T, PortfolioHostError> {
        self.last_error = Some(error.clone());
        Err(error)
    }
}

const PRIVACY_KEY: &str = "portfolio.privacyMode";
const REPORTING_KEY: &str = "portfolio.reportingCurrencies";

/// The currency chosen per selection, keyed by `preference_key`.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
struct ReportingPreferences {
    #[serde(default)]
    currencies: HashMap<String, PortfolioCurrency>,
}

fn preference_key(selection: Option<u64>) -> String {
    selection.map_or_else(|| "all".to_owned(), |id| id.to_string())
}

/// The portfolio's own currency; dollars when looking at all of them.
fn native_currency(
    snapshot: &PortfolioLedgerSnapshot,
    selection: Option<u64>,
) -> PortfolioCurrency {
    selection
        .and_then(|id| {
            snapshot
                .portfolios
                .iter()
                .find(|portfolio| portfolio.id == id)
        })
        .map_or(PortfolioCurrency::Usd, |portfolio| portfolio.base_currency)
}

/// The viewer's UTC offset now, for showing and typing dates in local time.
pub(crate) fn local_offset() -> i64 {
    crate::service::system::timezone::local_utc_offset_secs(now_ms())
}

#[cfg(test)]
mod tests;
