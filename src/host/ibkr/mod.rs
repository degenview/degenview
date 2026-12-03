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
use crate::service::ibkr::{self, FlexError};
use crate::service::keychain::flex_token::FlexTokenStore;
use crate::service::notify::Notify;
use crate::service::webhook::delivery::SecretStoreError;
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use degenview_broker_core::ParsedPositions;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The setting holding the user's Flex query id.
const QUERY_ID: &str = "ibkr.flexQueryId";
/// The setting holding the statement last read, with when it was read.
const STATEMENT: &str = "ibkr.statement";

/// The statement last read, as it is written down: the positions, and the moment they were read so
/// the tab can say how old they are.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct CachedStatement {
    read_at: i64,
    positions: ParsedPositions,
}

/// What the tab draws, in one value a frame takes without holding the host's work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IbkrSnapshot {
    /// The query id, as typed.
    pub query_id: String,
    /// Whether a token is saved. Known without reading it, so a frame raises no Keychain prompt.
    pub token_saved: bool,
    /// The statement last read: what the tab lists and charts draw their cost-basis line from.
    pub report: Option<Arc<ParsedPositions>>,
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
    snapshot: IbkrSnapshot,
    pending: Option<Pending<Result<ParsedPositions, FlexError>>>,
}

impl IbkrHost {
    /// The host for `store`, whose token lives in `tokens`: the app's secret store, or a memory one
    /// in a test.
    pub fn new(store: SharedStore, tokens: &'static FlexTokenStore) -> Self {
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
        }
        Self {
            store,
            tokens,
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
        self.snapshot.reading = true;
        self.snapshot.problem = None;
        self.pending = Some(work_queue::STATEMENTS.start(Some(notify), move || {
            ibkr::fetch_positions(&token, &query_id)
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
            Ok(positions) => {
                let read_at = now_ms();
                self.save_setting(
                    STATEMENT,
                    &CachedStatement {
                        read_at,
                        positions: positions.clone(),
                    },
                );
                self.snapshot.report = Some(Arc::new(positions));
                self.snapshot.read_at = Some(read_at);
                self.snapshot.problem = None;
            }
            Err(error) => self.snapshot.problem = Some(problem_sentence(&error)),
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
