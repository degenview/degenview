//! Stateful bridge between an IBKR Flex statement and the IBKR page of the Broker tab
//! (`ui::brokers`).
//!
//! The host owns three things: the query id the user typed (a setting), the token (the operating
//! system's secret store, through `keychain::flex_token`) and the statement last read (a setting, so
//! the tab and the cost-basis lines on charts show what the account held after a restart without
//! asking IBKR again).
//!
//! A statement is built by IBKR when asked, so a fetch is a job that can run for half a minute: the
//! host starts it on the statements' worker, says `reading`, and publishes what came back on `tick`.
//! Nothing here trades: IBKR is read, never written to.

use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::portfolio::PortfolioCurrency;
use crate::service::ibkr::{self, FlexError};
use crate::service::keychain::flex_token::FlexTokenStore;
use crate::service::notify::Notify;
use crate::service::portfolio::quotes::PortfolioFxRates;
use crate::service::webhook::delivery::SecretStoreError;
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use degenview_broker_core::{Nav, ParsedPositions};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The setting holding the user's Flex query id.
const QUERY_ID: &str = "ibkr.flexQueryId";
/// The setting holding the statement last read, with when it was read.
const STATEMENT: &str = "ibkr.statement";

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

/// What one fetch brought back: the statement, and the dollars its figure converts to.
type Fetched = (Result<ParsedPositions, FlexError>, Option<NavInUsd>);

/// What the tab draws, in one value a frame takes without holding the host's work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IbkrSnapshot {
    /// The query id, as typed.
    pub query_id: String,
    /// Whether a token is saved. Known without reading it, so a frame raises no Keychain prompt.
    pub token_saved: bool,
    /// The statement last read: what the tab lists and charts draw their cost-basis line from.
    pub report: Option<Arc<ParsedPositions>>,
    /// What the account was worth in dollars, when the app's rate service could convert the
    /// statement's own figure: drawn beside it as an estimate.
    pub nav_usd: Option<NavInUsd>,
    /// When that statement was read (ms since the epoch), for the tab's line about its age.
    pub read_at: Option<i64>,
    /// Whether a statement is being fetched right now.
    pub reading: bool,
    /// What went wrong last, in the language in use: a refusal, a wait that ran out, a token that
    /// could not be saved.
    pub problem: Option<String>,
}

impl IbkrSnapshot {
    /// Whether a statement can be asked for: a query id is set and a token is saved.
    pub fn is_connected(&self) -> bool {
        !self.query_id.trim().is_empty() && self.token_saved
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
        let mut snapshot = IbkrSnapshot {
            query_id,
            token_saved: tokens.is_configured(),
            ..IbkrSnapshot::default()
        };
        if let Some(cached) = cached {
            snapshot.report = Some(Arc::new(cached.positions));
            snapshot.read_at = Some(cached.read_at);
            snapshot.nav_usd = cached.nav_usd;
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

    /// The positions of the last statement, for the cost-basis line a chart draws.
    pub fn positions(&self) -> Option<Arc<ParsedPositions>> {
        self.snapshot.report.clone()
    }

    /// Plants a statement, as a fetch that came back does, so a test needs no network. The
    /// statement is not written down: a test's host is never the one the app keeps.
    #[cfg(test)]
    pub fn plant_statement(&mut self, positions: ParsedPositions) {
        self.snapshot.read_at = Some(now_ms());
        self.snapshot.report = Some(Arc::new(positions));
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

    /// The Flex token, saved to the secret store. An empty one removes it.
    pub fn set_token(&mut self, text: &str) {
        let written = self.tokens.save(text);
        self.keep(written, false);
    }

    /// Removes the saved token, which is the tab's Remove button. The statement already read stays:
    /// it is still what the account held, and its date says how old it is.
    pub fn remove_token(&mut self) {
        let removed = self.tokens.remove();
        self.keep(removed, true);
    }

    /// Publishes the result of touching the secret store: whether a token is saved now, and what
    /// went wrong when the store refused. `removing` says which of the two was tried, for the
    /// sentence that reports a refusal.
    fn keep(&mut self, result: Result<(), SecretStoreError>, removing: bool) {
        match result {
            Ok(()) => {
                self.snapshot.token_saved = self.tokens.is_configured();
                self.snapshot.problem = None;
            }
            Err(error) => {
                let error = error.to_string();
                self.snapshot.problem = Some(if removing {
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
            let result = ibkr::fetch_positions(&token, &query_id);
            // The dollars are the app's own conversion of the statement's figure, made here on the
            // worker: the frame that publishes the statement then waits for nothing, and a rate that
            // cannot be read costs the dollar line, never the statement.
            let usd = result
                .as_ref()
                .ok()
                .and_then(|positions| nav_in_usd(fx.as_ref(), positions.nav.as_ref()));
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
            (Ok(positions), nav_usd) => {
                let read_at = now_ms();
                self.save_setting(
                    STATEMENT,
                    &CachedStatement {
                        read_at,
                        positions: positions.clone(),
                        nav_usd: nav_usd.clone(),
                    },
                );
                self.snapshot.report = Some(Arc::new(positions));
                self.snapshot.nav_usd = nav_usd;
                self.snapshot.read_at = Some(read_at);
                self.snapshot.problem = None;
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
    use std::collections::HashMap;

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
}
