//! Whether anything may move at all: the engine, the account, the network, and a question only the
//! user can answer.

use crate::sync::engine::core::PauseReason;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    Unknown,
    Unavailable,
    /// The hash of the one signed in.
    Available(String),
}

#[derive(Debug)]
pub struct Session {
    started: bool,
    /// Engines asked for and not yet ready. While any is, what arrives is from a replaced one;
    /// each answers once, so two replacements in a row take two answers.
    engines_starting: u32,
    account: Account,
    network_up: bool,
    pause: Option<PauseReason>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            started: false,
            engines_starting: 0,
            account: Account::Unknown,
            network_up: true,
            pause: None,
        }
    }
}

impl Session {
    /// Sync starts. A pause is one session's, so `pause` replaces the last one's; whether there is
    /// a network is not, and stays as last heard.
    pub fn start(&mut self, pause: Option<PauseReason>) {
        self.started = true;
        self.pause = pause;
    }

    pub fn stop(&mut self) {
        self.started = false;
        self.account = Account::Unknown;
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Running, online and with no question open. The account is another matter.
    pub fn is_open(&self) -> bool {
        self.started && self.pause.is_none() && self.network_up
    }

    pub fn engine_asked_for(&mut self) {
        self.engines_starting += 1;
    }

    pub fn engine_ready(&mut self) {
        self.engines_starting = self.engines_starting.saturating_sub(1);
    }

    /// Whether what arrives now is from an engine being replaced.
    pub fn hears_replaced_engine(&self) -> bool {
        self.engines_starting > 0
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The account signed in, by its hash.
    pub fn account_hash(&self) -> Option<&str> {
        match &self.account {
            Account::Available(hash) => Some(hash),
            Account::Unknown | Account::Unavailable => None,
        }
    }

    pub fn signed_in(&mut self, account_hash: String) {
        self.account = Account::Available(account_hash);
    }

    pub fn no_account(&mut self) {
        self.account = Account::Unavailable;
    }

    pub fn network_up(&self) -> bool {
        self.network_up
    }

    pub fn set_network(&mut self, up: bool) {
        self.network_up = up;
    }

    pub fn pause(&self) -> Option<PauseReason> {
        self.pause
    }

    pub fn pause_for(&mut self, reason: PauseReason) {
        self.pause = Some(reason);
    }

    /// The user answered.
    pub fn resume(&mut self) {
        self.pause = None;
    }
}
