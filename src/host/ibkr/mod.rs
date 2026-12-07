//! Stateful bridge between an IBKR Flex statement and the IBKR page of the Broker tab
//! (`ui::brokers`) and its settings card (Settings ▸ Brokers, `ui::settings::ibkr`).
//!
//! The host owns three things: the query id the user typed (a setting, entered in Settings ▸
//! Brokers), the token (the operating system's secret store, through `keychain::flex_token`) and
//! the statement last read (a setting, so the tab and the cost-basis lines on charts show what the
//! account held after a restart without asking IBKR again).
//!
//! A statement is read twice from one delivery: into the typed positions and fills the page draws
//! today, and into the report that keeps every section and column the query carried. The two are
//! written beside each other under their own settings, so a restart shows what the account held and
//! what the query carried without asking IBKR again.
//!
//! A statement is built by IBKR when asked, so a fetch is a job that can run for half a minute: the
//! host starts it on the statements' worker, says `reading`, and publishes what came back on `tick`.
//! Nothing here trades: IBKR is read, never written to.

use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::broker_views::BrokerViews;
use crate::model::portfolio::PortfolioCurrency;
use crate::model::statement::columns::{DataColumns, SectionColumns};
use crate::service::ibkr::{self, FlexError};
use crate::service::keychain::flex_token::FlexTokenStore;
use crate::service::notify::Notify;
use crate::service::portfolio::quotes::PortfolioFxRates;
use crate::service::webhook::delivery::SecretStoreError;
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use degenview_broker_core::{Nav, ParsedPositions, Report};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The setting holding the user's Flex query id.
const QUERY_ID: &str = "ibkr.flexQueryId";
/// The setting holding the statement last read, with when it was read.
const STATEMENT: &str = "ibkr.statement";
/// The setting holding the statement as its delivery wrote it: every section and column, including
/// the ones the typed statement does not carry. Written beside [`STATEMENT`], never instead of it.
const REPORT: &str = "ibkr.report";
/// The setting holding the columns the user chose for each section's raw table.
const DATA_COLUMNS: &str = "ibkr.dataColumns";
/// The setting holding the page's views: which tables it shows, in what order and under what names.
const VIEWS: &str = "ibkr.views";

/// The statement last read, as it is written down: the positions, the moment they were read so
/// the tab can say how old they are, and what the account was worth in dollars when the app's rate
/// service could say so — worked out once, on the worker that read the statement.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct CachedStatement {
    read_at: i64,
    positions: ParsedPositions,
    /// Absent from a statement written down before the account's value was converted.
    #[serde(default)]
    nav_usd: Option<NavInUsd>,
}

/// The report last read, as it is written down: every section and column the delivery carried.
/// Kept apart from [`CachedStatement`] so a store written before the report existed still reads,
/// and a report that cannot be read costs only the data panel.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct CachedReport {
    report: Report,
}

/// The statement's own figure in dollars, as the app's rate service converts it: an estimate drawn
/// beside the statement's figure, never instead of it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct NavInUsd {
    /// What the account was worth.
    pub total: f64,
    /// Units of dollars per unit of the statement's currency.
    pub rate: f64,
    /// The day the rate was observed on: the caption's date, which is the rate's and not the
    /// statement's when the market was shut on the report date.
    pub rate_ms: i64,
}

/// What one fetch brought back: both readings of the statement, and the dollars its figure
/// converts to.
type Fetched = (Result<ibkr::FetchedStatement, FlexError>, Option<NavInUsd>);

/// What the tab draws, in one value a frame takes without holding the host's work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IbkrSnapshot {
    /// The query id, as typed.
    pub query_id: String,
    /// Whether a token is saved. Known without reading it, so a frame raises no Keychain prompt.
    pub token_saved: bool,
    /// The typed statement last read: what the tab lists and charts draw their cost-basis line
    /// from.
    pub positions: Option<Arc<ParsedPositions>>,
    /// The statement as its delivery wrote it: every section and column the query carried, which
    /// is what the page's data panel reads. Written beside the typed statement under `ibkr.report`.
    pub report: Option<Arc<Report>>,
    /// The columns the user chose for each section's raw table: which to show, their order and
    /// their names. Local-only, and kept when the statement is forgotten.
    pub data_columns: Arc<DataColumns>,
    /// The page's tables: which are shown, in what order and under what names. Local-only.
    pub views: Arc<BrokerViews>,
    /// Bumped whenever the statement, the raw-table columns or the views change. A page keeps the
    /// measured widths of a statement and measures them again only when this number moves.
    pub revision: u64,
    /// What the account was worth in dollars, when the app's rate service could convert the
    /// statement's own figure: drawn beside it as an estimate.
    pub nav_usd: Option<NavInUsd>,
    /// When that statement was read (ms since the epoch), for the tab's line about its age.
    pub read_at: Option<i64>,
    /// Whether a statement is being fetched right now.
    pub reading: bool,
    /// What went wrong last reading the statement, in the language in use: a refusal, a wait that
    /// ran out.
    pub problem: Option<String>,
    /// What went wrong saving or removing the token, in the language in use. The Settings card
    /// shows it; a statement's failure is `problem`.
    pub token_problem: Option<String>,
}

impl IbkrSnapshot {
    /// Whether a statement can be asked for: a query id is set and a token is saved.
    pub fn is_connected(&self) -> bool {
        !self.query_id.trim().is_empty() && self.token_saved
    }

    /// Whether the first read should start now: both halves of the setup are there and no
    /// statement has been read yet. That is what entering the second of them asks for; a statement
    /// already on screen waits for the Refresh button.
    pub fn wants_initial_refresh(&self) -> bool {
        self.is_connected() && self.positions.is_none() && !self.reading
    }
}

pub struct IbkrHost {
    store: SharedStore,
    tokens: &'static FlexTokenStore,
    /// The app's own rates, for the dollars the statement's figure converts to.
    fx: Arc<dyn PortfolioFxRates>,
    snapshot: IbkrSnapshot,
    pending: Option<Pending<Fetched>>,
}

impl IbkrHost {
    /// The host for `store`, whose token lives in `tokens`: the app's secret store, or a memory one
    /// in a test. `fx` is the app's rate service, which converts the statement's figure to dollars on
    /// the worker that reads it.
    pub fn new(
        store: SharedStore,
        tokens: &'static FlexTokenStore,
        fx: Arc<dyn PortfolioFxRates>,
    ) -> Self {
        let query_id = store
            .lock()
            .ok()
            .and_then(|store| store.setting::<String>(QUERY_ID))
            .unwrap_or_default();
        let cached = store
            .lock()
            .ok()
            .and_then(|store| store.setting::<CachedStatement>(STATEMENT));
        let cached_report = store
            .lock()
            .ok()
            .and_then(|store| store.setting::<CachedReport>(REPORT));
        let data_columns = store
            .lock()
            .ok()
            .and_then(|store| store.setting::<DataColumns>(DATA_COLUMNS))
            .unwrap_or_default();
        let views = store
            .lock()
            .ok()
            .and_then(|store| store.setting::<BrokerViews>(VIEWS))
            .unwrap_or_default()
            .merged();
        let token_saved = tokens.is_configured();
        let mut snapshot = IbkrSnapshot {
            query_id,
            token_saved,
            data_columns: Arc::new(data_columns),
            views: Arc::new(views),
            revision: 1,
            ..IbkrSnapshot::default()
        };
        // A statement is only shown while the token that read it is still saved: removing the token
        // disconnects the account, and a setting that could not be removed must not bring the data
        // back at the next start.
        if let Some(cached) = cached.filter(|_| token_saved) {
            snapshot.positions = Some(Arc::new(cached.positions));
            snapshot.read_at = Some(cached.read_at);
            snapshot.nav_usd = cached.nav_usd;
        }
        // The report is its own setting, so a store written before it existed still reads: the
        // typed statement is shown, and the data panel waits for the next refresh.
        if let Some(cached) = cached_report.filter(|_| token_saved) {
            snapshot.report = Some(Arc::new(cached.report));
        }
        Self {
            store,
            tokens,
            fx,
            snapshot,
            pending: None,
        }
    }

    /// What the tab draws.
    pub fn snapshot(&self) -> IbkrSnapshot {
        self.snapshot.clone()
    }

    /// Moves the page's measurement cache past what it last saw.
    fn bump(&mut self) {
        self.snapshot.revision = self.snapshot.revision.wrapping_add(1);
    }

    /// The positions of the last statement, for the cost-basis line a chart draws.
    pub fn positions(&self) -> Option<Arc<ParsedPositions>> {
        self.snapshot.positions.clone()
    }

    /// Plants a statement, as a fetch that came back does, so a test needs no network. The
    /// statement is not written down: a test's host is never the one the app keeps.
    #[cfg(test)]
    pub fn plant_statement(&mut self, positions: ParsedPositions) {
        self.snapshot.read_at = Some(now_ms());
        self.snapshot.positions = Some(Arc::new(positions));
        self.bump();
    }

    /// Plants the report a fetch would have kept, so a test can draw the data panel without a
    /// network. Like [`Self::plant_statement`], it is not written down.
    #[cfg(test)]
    pub fn plant_report(&mut self, report: Report) {
        self.snapshot.report = Some(Arc::new(report));
        self.bump();
    }

    /// Plants the dollars the app's rate service made of the statement's figure, so a test draws the
    /// second figure without a network.
    #[cfg(test)]
    pub fn plant_nav_usd(&mut self, usd: NavInUsd) {
        self.snapshot.nav_usd = Some(usd);
    }

    /// The query id, saved as typed. An empty one is a statement that cannot be asked for, which
    /// [`Self::refresh`] says.
    pub fn set_query_id(&mut self, text: &str) {
        let query_id = text.trim().to_owned();
        if query_id == self.snapshot.query_id {
            return;
        }
        self.save_setting(QUERY_ID, &query_id);
        self.snapshot.query_id = query_id;
        self.snapshot.problem = None;
    }

    /// Saves the columns the user chose for `section`'s raw table. Kept under their own setting,
    /// so forgetting the statement does not lose them.
    pub fn set_column_choices(&mut self, section: &str, choices: SectionColumns) {
        let mut data = (*self.snapshot.data_columns).clone();
        data.set_section(section, choices);
        self.save_setting(DATA_COLUMNS, &data);
        self.snapshot.data_columns = Arc::new(data);
        self.bump();
    }

    /// Saves the page's views. The built-ins this version knows are merged in first, so a new table
    /// appears even in a store written before it existed.
    pub fn set_views(&mut self, views: BrokerViews) {
        let views = views.merged();
        self.save_setting(VIEWS, &views);
        self.snapshot.views = Arc::new(views);
        self.bump();
    }

    /// The Flex token, saved to the secret store. An empty one removes it.
    pub fn set_token(&mut self, text: &str) {
        let written = self.tokens.save(text);
        self.keep(written, false);
    }

    /// Removes the saved token, which is the Settings card's Remove button. The statement read
    /// with it is forgotten too: without the token it cannot be read again, and charts should not
    /// keep showing an account the user has disconnected. A store that refuses the removal keeps
    /// both, since the token is still stored.
    pub fn remove_token(&mut self) {
        let removed = self.tokens.remove();
        if removed.is_ok() {
            self.forget_statement();
        }
        self.keep(removed, true);
    }

    /// Forgets the statement last read, in memory and on disk, so the tab shows its empty state and
    /// no chart draws the account's marks.
    fn forget_statement(&mut self) {
        self.pending = None;
        self.snapshot.positions = None;
        self.snapshot.report = None;
        self.snapshot.nav_usd = None;
        self.bump();
        self.snapshot.read_at = None;
        self.snapshot.reading = false;
        if let Ok(store) = self.store.lock() {
            // A setting that cannot be removed is left for the next start; the memory copy is gone.
            let _ = store.remove_setting(STATEMENT);
            let _ = store.remove_setting(REPORT);
        }
    }

    /// Publishes the result of touching the secret store: whether a token is saved now, and what
    /// went wrong when the store refused. `removing` says which of the two was tried, for the
    /// sentence that reports a refusal.
    fn keep(&mut self, result: Result<(), SecretStoreError>, removing: bool) {
        match result {
            Ok(()) => {
                self.snapshot.token_saved = self.tokens.is_configured();
                self.snapshot.token_problem = None;
                self.snapshot.problem = None;
            }
            Err(error) => {
                let error = error.to_string();
                self.snapshot.token_problem = Some(if removing {
                    tr!("The token could not be removed: {error}", error = error)
                } else {
                    tr!("The token could not be saved: {error}", error = error)
                });
            }
        }
    }

    /// Asks IBKR for a statement of the saved query. Nothing happens while one is being built: IBKR
    /// builds one per request, and a second request would only be refused.
    pub fn refresh(&mut self, notify: Notify) {
        if self.pending.is_some() {
            return;
        }
        if self.snapshot.query_id.trim().is_empty() {
            self.snapshot.problem = Some(
                tr!(
                    "Set the Flex query id first: it is the number beside the query on IBKR's site."
                )
                .to_owned(),
            );
            return;
        }
        let Some(token) = self.tokens.token() else {
            self.snapshot.token_saved = false;
            self.snapshot.problem = Some(
                tr!(
                    "Set the Flex Web Service token first: IBKR's site shows it under Flex Web \
                     Service configuration."
                )
                .to_owned(),
            );
            return;
        };
        let query_id = self.snapshot.query_id.clone();
        let fx = self.fx.clone();
        self.snapshot.reading = true;
        self.snapshot.problem = None;
        self.pending = Some(work_queue::STATEMENTS.start(Some(notify), move || {
            let result = ibkr::fetch_statement(&token, &query_id);
            // The dollars are the app's own conversion of the statement's figure, made here on the
            // worker: the frame that publishes the statement then waits for nothing, and a rate that
            // cannot be read costs the dollar line, never the statement.
            let usd = result
                .as_ref()
                .ok()
                .and_then(|fetched| nav_in_usd(fx.as_ref(), fetched.positions.nav.as_ref()));
            (result, usd)
        }));
    }

    /// Publishes a statement that arrived, and says what went wrong with one that did not. The
    /// statement already read stays on screen after a failure: it is still what the account held,
    /// and its date says how old it is.
    pub fn tick(&mut self) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let Some(result) = pending.poll() else {
            return;
        };
        self.pending = None;
        self.snapshot.reading = false;
        match result {
            (Ok(fetched), nav_usd) => {
                let read_at = now_ms();
                self.save_setting(
                    STATEMENT,
                    &CachedStatement {
                        read_at,
                        positions: fetched.positions.clone(),
                        nav_usd: nav_usd.clone(),
                    },
                );
                // The report is written beside the typed statement, never instead of it: the two
                // are read independently at the next start, so one that cannot be read costs only
                // its own piece of the page.
                self.save_setting(
                    REPORT,
                    &CachedReport {
                        report: fetched.report.clone(),
                    },
                );
                self.snapshot.positions = Some(Arc::new(fetched.positions));
                self.snapshot.report = Some(Arc::new(fetched.report));
                self.snapshot.nav_usd = nav_usd;
                self.snapshot.read_at = Some(read_at);
                self.snapshot.problem = None;
                self.bump();
            }
            (Err(error), _) => self.snapshot.problem = Some(problem_sentence(&error)),
        }
    }

    fn save_setting<T: Serialize>(&self, key: &str, value: &T) {
        if let Ok(store) = self.store.lock() {
            // A setting that cannot be written costs the user the typing, not the session: the
            // value stays in memory, and the next save tries again.
            let _ = store.set_setting(key, value);
        }
    }
}

/// An app with no rate to read, which is what a test's host is given: the page draws the statement's
/// own figure, and no dollars, exactly as it does when a provider cannot be reached.
#[cfg(test)]
pub fn no_rates() -> Arc<dyn PortfolioFxRates> {
    use crate::service::fx::Conversion;
    use std::collections::HashMap;

    struct NoRates;

    impl PortfolioFxRates for NoRates {
        fn conversion(
            &self,
            _: PortfolioCurrency,
            _: PortfolioCurrency,
            _: Option<i64>,
        ) -> Result<Conversion, String> {
            Err("no rates".to_owned())
        }

        fn conversions(
            &self,
            _: PortfolioCurrency,
            _: PortfolioCurrency,
            _: &[i64],
        ) -> HashMap<i64, Result<Conversion, String>> {
            HashMap::new()
        }
    }
    Arc::new(NoRates)
}

/// The statement's figure in dollars, as the app's rate service converts it: `None` for an account
/// already kept in dollars, which has nothing to convert, for a currency the app does not know, and
/// for a rate that could not be read. The statement's own figure is the fact the page states; the
/// dollars are the estimate that is left out rather than shown wrong.
fn nav_in_usd(fx: &dyn PortfolioFxRates, nav: Option<&Nav>) -> Option<NavInUsd> {
    let nav = nav?;
    let from = PortfolioCurrency::from_code(&nav.currency)?;
    if from == PortfolioCurrency::Usd {
        return None;
    }
    let conversion = fx
        .conversion(from, PortfolioCurrency::Usd, nav.report_date)
        .ok()?;
    Some(NavInUsd {
        total: nav.total * conversion.rate,
        rate: conversion.rate,
        rate_ms: conversion.observation_ms,
    })
}

/// What went wrong, in the language in use. IBKR's own words are quoted, not translated.
fn problem_sentence(error: &FlexError) -> String {
    match error {
        FlexError::Refused { code, message } => tr!(
            "IBKR refused the request: {message} (code {code}). Check the Flex token and the query \
             id, and that the query reads CSV.",
            message = message.trim(),
            code = code.as_deref().unwrap_or("-")
        ),
        FlexError::StillBuilding => {
            tr!("IBKR is still building the statement. Try again shortly.").to_owned()
        }
        FlexError::XmlStatement => tr!(
            "IBKR sent the statement in the XML format. This app reads the CSV format: set the \
             query's format to CSV on IBKR's site."
        )
        .to_owned(),
        FlexError::Unreadable => tr!("IBKR's answer could not be read. Try again.").to_owned(),
        FlexError::Network(_) => tr!("IBKR could not be reached. Check the connection.").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::fx::Conversion;
    use crate::service::keychain::api_keys::{KeyBackend, MemoryBackend};
    use crate::service::keychain::webhook_secrets::Scope;
    use crate::store::Store;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// The rates a statement's figure is converted with, and nothing for a currency it has no rate
    /// for: what the app's own service answers, without the network.
    struct FixedFx {
        rate: f64,
        observed_ms: i64,
    }

    impl PortfolioFxRates for FixedFx {
        fn conversion(
            &self,
            from: PortfolioCurrency,
            to: PortfolioCurrency,
            on: Option<i64>,
        ) -> Result<Conversion, String> {
            if from == to {
                return Ok(Conversion {
                    rate: 1.0,
                    observation_ms: on.unwrap_or(self.observed_ms),
                    is_cached: false,
                });
            }
            if from == PortfolioCurrency::Eur && to == PortfolioCurrency::Usd {
                return Ok(Conversion {
                    rate: self.rate,
                    observation_ms: self.observed_ms,
                    is_cached: false,
                });
            }
            Err("no rate".to_owned())
        }

        fn conversions(
            &self,
            _: PortfolioCurrency,
            _: PortfolioCurrency,
            _: &[i64],
        ) -> HashMap<i64, Result<Conversion, String>> {
            HashMap::new()
        }
    }

    /// The account the sample statement describes: euros, at the day the market last fixed a rate.
    fn euros() -> Nav {
        Nav {
            account: "U17754834".to_owned(),
            currency: "EUR".to_owned(),
            total: 86_127.71,
            cash: Some(24_915.03),
            stocks: Some(48_205.19),
            options: Some(-5_095.92),
            // The sample statement's Bonds row, which is a figure of none for an account with no
            // bonds in it.
            bonds: Some(0.0),
            report_date: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z"),
        }
    }

    /// The dollars are the app's conversion of the statement's own figure, and the caption's day is
    /// the rate's: the euro figure stays the fact the page states.
    #[test]
    fn the_statement_figure_is_converted_at_the_rate_of_its_own_day() {
        let fx = FixedFx {
            rate: 1.0836,
            observed_ms: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z")
                .expect("a day"),
        };
        let usd = nav_in_usd(&fx, Some(&euros())).expect("the rate is there");
        assert!((usd.total - 93_327.99).abs() < 0.01, "{usd:#?}");
        assert_eq!(usd.rate, 1.0836);
        assert_eq!(
            usd.rate_ms,
            degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z").expect("a day")
        );
    }

    /// A rate the app cannot read costs the dollar figure, never the statement's own: the page draws
    /// the euros it was given.
    #[test]
    fn a_rate_that_cannot_be_read_leaves_the_statement_figure_alone() {
        assert_eq!(nav_in_usd(no_rates().as_ref(), Some(&euros())), None);
    }

    /// An account kept in dollars has nothing to convert, and a currency the app cannot convert is
    /// not read as dollars: either way there is no second figure to draw.
    #[test]
    fn only_a_currency_the_app_can_convert_gets_a_second_figure() {
        let fx = FixedFx {
            rate: 1.0836,
            observed_ms: 0,
        };
        let mut dollars = euros();
        dollars.currency = "USD".to_owned();
        assert_eq!(nav_in_usd(&fx, Some(&dollars)), None);
        let mut kronor = euros();
        kronor.currency = "SEK".to_owned();
        assert_eq!(nav_in_usd(&fx, Some(&kronor)), None);
        assert_eq!(nav_in_usd(&fx, None), None);
    }

    /// What is written down keeps the dollars it was converted to, so a restart draws both figures
    /// without asking the market again — and a statement written down before they existed still reads.
    #[test]
    fn a_stored_statement_keeps_the_dollars_it_was_written_with() {
        let cached = CachedStatement {
            read_at: 1,
            positions: ParsedPositions::default(),
            nav_usd: Some(NavInUsd {
                total: 93_327.99,
                rate: 1.0836,
                rate_ms: 1_796_169_600_000,
            }),
        };
        let stored = serde_json::to_string(&cached).expect("a stored statement");
        let back: CachedStatement = serde_json::from_str(&stored).expect("a stored statement");
        assert_eq!(back.nav_usd, cached.nav_usd);
        let older = r#"{"read_at": 1, "positions": {"positions": [], "skipped": [],
            "unreadable": 0, "sections": []}}"#;
        let back: CachedStatement = serde_json::from_str(older).expect("a statement stored before");
        assert_eq!(back.nav_usd, None);
    }

    /// A store that refuses every write and removal, as the Keychain can.
    struct Refusing;

    impl KeyBackend for Refusing {
        fn read(&self, _: Scope, _: &str) -> Option<String> {
            None
        }
        fn exists(&self, _: Scope, _: &str) -> bool {
            false
        }
        fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
            Err(SecretStoreError("the keychain refused".to_owned()))
        }
        fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
            Err(SecretStoreError("the keychain refused".to_owned()))
        }
    }

    fn host_with_tokens(tokens: &'static FlexTokenStore) -> IbkrHost {
        let store = Arc::new(Mutex::new(
            Store::open_in_memory().expect("in-memory store"),
        ));
        IbkrHost::new(store, tokens, crate::host::ibkr::no_rates())
    }

    /// A secret store that already holds a token, so a host reads what is written down for it.
    fn saved_tokens() -> &'static FlexTokenStore {
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        tokens.save("TOKEN123").expect("a saved token");
        tokens
    }

    fn store() -> SharedStore {
        Arc::new(Mutex::new(
            Store::open_in_memory().expect("in-memory store"),
        ))
    }

    /// The page's views survive a restart: order, name and visibility.
    #[test]
    fn saved_views_survive_a_restart() {
        use crate::model::broker_views::ViewId;

        let store = store();
        let mut host = IbkrHost::new(store.clone(), saved_tokens(), crate::host::ibkr::no_rates());
        let mut views = BrokerViews::default();
        views.move_up(2);
        if let Some(trades) = views
            .views
            .iter_mut()
            .find(|view| view.id == ViewId::Trades)
        {
            trades.title = Some("My fills".to_owned());
        }
        if let Some(bonds) = views
            .views
            .iter_mut()
            .find(|view| view.id == ViewId::BondFills)
        {
            bonds.shown = false;
        }
        host.set_views(views);

        let reloaded = IbkrHost::new(store, saved_tokens(), crate::host::ibkr::no_rates());
        let views = &reloaded.snapshot().views;
        assert_eq!(views.views[1].id, ViewId::Trades);
        assert_eq!(views.views[1].title.as_deref(), Some("My fills"));
        assert!(!views.shown(ViewId::BondFills));
    }

    /// A store that has never had a view edited starts with the page's five tables, all shown.
    #[test]
    fn a_store_without_views_starts_with_the_built_ins() {
        let host = host_with_tokens(saved_tokens());
        assert_eq!(host.snapshot().views.views.len(), 5);
        assert!(host.snapshot().views.views.iter().all(|view| view.shown));
    }

    /// The columns chosen for one section survive a restart, and another section's choices are
    /// kept beside them.
    #[test]
    fn saved_column_choices_survive_a_restart_and_keep_each_section_apart() {
        use crate::model::statement::columns::ColumnChoice;

        let store = store();
        let mut host = IbkrHost::new(store.clone(), saved_tokens(), crate::host::ibkr::no_rates());
        host.set_column_choices(
            "Transaction Fees",
            SectionColumns {
                columns: vec![ColumnChoice {
                    key: "taxamount".to_owned(),
                    name: "TaxAmount".to_owned(),
                    title: Some("Fee".to_owned()),
                    shown: true,
                }],
            },
        );
        host.set_column_choices(
            "Trades",
            SectionColumns {
                columns: vec![ColumnChoice {
                    key: "tradeprice".to_owned(),
                    name: "TradePrice".to_owned(),
                    title: None,
                    shown: false,
                }],
            },
        );

        let reloaded = IbkrHost::new(store, saved_tokens(), crate::host::ibkr::no_rates());
        let data = &reloaded.snapshot().data_columns;
        let fees = data.section("Transaction Fees").expect("the fees section");
        assert_eq!(fees.columns[0].title.as_deref(), Some("Fee"));
        let trades = data.section("Trades").expect("the trades section");
        assert!(!trades.columns[0].shown);
    }

    /// A store that has never had a column chosen starts with none, so the table shows every
    /// column the first time it is opened.
    #[test]
    fn a_store_without_column_choices_starts_empty() {
        let host = host_with_tokens(saved_tokens());
        assert!(host.snapshot().data_columns.sections.is_empty());
    }

    /// A report written down beside its typed statement is shown at the next start, with every
    /// section the query carried.
    #[test]
    fn a_stored_report_is_shown_at_the_next_start() {
        let store = store();
        store
            .lock()
            .expect("the store")
            .set_setting(
                REPORT,
                &CachedReport {
                    report: Report {
                        sections: vec![degenview_broker_core::Section {
                            name: "Cash Transactions".to_owned(),
                            columns: vec!["Amount".to_owned()],
                            rows: Vec::new(),
                        }],
                    },
                },
            )
            .expect("a written report");

        let host = IbkrHost::new(store, saved_tokens(), crate::host::ibkr::no_rates());
        let snapshot = host.snapshot();
        let report = snapshot.report.expect("the report is shown");
        assert_eq!(report.sections[0].name, "Cash Transactions");
    }

    /// A store written before the report existed, or whose report cannot be read, still shows the
    /// typed statement: the two settings are read independently.
    #[test]
    fn a_stored_statement_without_a_report_still_reads() {
        let store = store();
        store
            .lock()
            .expect("the store")
            .set_setting(
                STATEMENT,
                &CachedStatement {
                    read_at: 1,
                    positions: ParsedPositions::default(),
                    nav_usd: None,
                },
            )
            .expect("a written statement");

        let host = IbkrHost::new(store, saved_tokens(), crate::host::ibkr::no_rates());
        let snapshot = host.snapshot();
        assert!(snapshot.positions.is_some(), "{snapshot:#?}");
        assert!(snapshot.report.is_none(), "{snapshot:#?}");
    }

    /// A report written down for an account whose token is gone is not shown: nothing is left that
    /// can be read with it.
    #[test]
    fn a_stored_report_without_its_token_is_not_shown() {
        let store = store();
        store
            .lock()
            .expect("the store")
            .set_setting(
                REPORT,
                &CachedReport {
                    report: Report::default(),
                },
            )
            .expect("a written report");

        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let host = IbkrHost::new(store, tokens, crate::host::ibkr::no_rates());
        assert!(host.snapshot().report.is_none());
    }

    /// The token's store is the Settings page's to report: a token it refused is not a statement
    /// that could not be read.
    #[test]
    fn a_token_the_store_refused_is_a_token_problem_not_a_statement_one() {
        let tokens: &'static FlexTokenStore =
            Box::leak(Box::new(FlexTokenStore::with_backend(Box::new(Refusing))));
        let mut host = host_with_tokens(tokens);
        host.set_token("TOKEN123");
        let snapshot = host.snapshot();
        assert!(!snapshot.token_saved);
        assert!(snapshot.problem.is_none(), "{snapshot:#?}");
        assert!(
            snapshot
                .token_problem
                .as_deref()
                .is_some_and(|problem| problem.contains("could not be saved")),
            "{snapshot:#?}"
        );
    }

    /// A store that saves the token clears the error it may have shown before.
    #[test]
    fn saving_the_token_clears_a_token_problem() {
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let mut host = host_with_tokens(tokens);
        host.set_token("TOKEN123");
        let snapshot = host.snapshot();
        assert!(snapshot.token_saved);
        assert_eq!(snapshot.token_problem, None);
    }

    /// Removing the token disconnects the account for good: the statement it read, its dollars and
    /// its date are forgotten in memory and on disk, so the tab says there is no statement and no
    /// chart keeps the account's marks.
    #[test]
    fn removing_the_token_forgets_the_statement() {
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let mut host = host_with_tokens(tokens);
        host.set_token("TOKEN123");
        host.save_setting(
            STATEMENT,
            &CachedStatement {
                read_at: 1,
                positions: ParsedPositions::default(),
                nav_usd: Some(NavInUsd {
                    total: 93_327.99,
                    rate: 1.0836,
                    rate_ms: 1_796_169_600_000,
                }),
            },
        );
        host.plant_statement(ParsedPositions::default());
        host.plant_report(Report::default());
        host.plant_nav_usd(NavInUsd {
            total: 93_327.99,
            rate: 1.0836,
            rate_ms: 1_796_169_600_000,
        });
        let store = host.store.clone();

        host.remove_token();

        let snapshot = host.snapshot();
        assert!(!snapshot.token_saved);
        assert!(snapshot.positions.is_none(), "{snapshot:#?}");
        assert!(snapshot.report.is_none(), "{snapshot:#?}");
        assert_eq!(snapshot.nav_usd, None);
        assert_eq!(snapshot.read_at, None);
        assert!(
            store
                .lock()
                .expect("the store")
                .setting::<CachedStatement>(STATEMENT)
                .is_none(),
            "the statement was still written down"
        );
        assert!(
            store
                .lock()
                .expect("the store")
                .setting::<CachedReport>(REPORT)
                .is_none(),
            "the report was still written down"
        );
        let reloaded = IbkrHost::new(store, tokens, crate::host::ibkr::no_rates());
        assert!(
            reloaded.snapshot().positions.is_none(),
            "the statement came back at the next start"
        );
    }

    /// A statement written down before its token was removed is not shown: nothing can be read with
    /// an account that is no longer connected.
    #[test]
    fn a_statement_without_its_token_is_not_shown() {
        let tokens: &'static FlexTokenStore = Box::leak(Box::new(FlexTokenStore::with_backend(
            Box::new(MemoryBackend::default()),
        )));
        let store = Arc::new(Mutex::new(
            Store::open_in_memory().expect("in-memory store"),
        ));
        store
            .lock()
            .expect("the store")
            .set_setting(
                STATEMENT,
                &CachedStatement {
                    read_at: 1,
                    positions: ParsedPositions::default(),
                    nav_usd: None,
                },
            )
            .expect("a written statement");
        let host = IbkrHost::new(store, tokens, crate::host::ibkr::no_rates());
        assert!(host.snapshot().positions.is_none());
    }

    #[test]
    fn the_first_read_is_wanted_once_both_halves_are_set_and_nothing_was_read() {
        let mut snapshot = IbkrSnapshot::default();
        assert!(!snapshot.wants_initial_refresh(), "nothing is set up");
        snapshot.query_id = "123456".to_owned();
        assert!(
            !snapshot.wants_initial_refresh(),
            "there is no token to read with"
        );
        snapshot.token_saved = true;
        assert!(snapshot.wants_initial_refresh());
        snapshot.reading = true;
        assert!(!snapshot.wants_initial_refresh(), "one is already running");
        snapshot.reading = false;
        snapshot.positions = Some(Arc::new(ParsedPositions::default()));
        assert!(
            !snapshot.wants_initial_refresh(),
            "a statement is already on screen"
        );
    }

    /// A store that will not let go of the token still has it, so the statement stays: the account
    /// is not disconnected.
    #[test]
    fn a_token_the_store_would_not_remove_keeps_the_statement() {
        let tokens: &'static FlexTokenStore =
            Box::leak(Box::new(FlexTokenStore::with_backend(Box::new(Refusing))));
        let mut host = host_with_tokens(tokens);
        host.plant_statement(ParsedPositions::default());
        host.remove_token();
        assert!(host.snapshot().positions.is_some());
        assert!(host.snapshot().token_problem.is_some());
    }
}
