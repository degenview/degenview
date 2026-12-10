//! The cTrader Open API conversation. One connection serves the saved login: the app
//! authenticates on it, asks (symbols, trendbars) and is pushed to (spots, live trendbars). A
//! thread of its own talks (`link`); the venue reaches it through [`Client`] and [`Watch`].
//!
//! The trading account is the session's: it resolves it while authenticating and puts it into
//! every request, so nothing above it passes one.

mod handshake;
mod link;
mod subscriptions;
#[cfg(test)]
mod tests;

use crate::error::ProviderError;
use crate::ports::context::MarketContext;
use crate::ports::credentials::Credentials;
use crate::ports::http;
use crate::ports::socket::Sockets;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

pub(super) use subscriptions::Subscription;

/// Longer than a connection, its handshake and one answer take.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// What is known of a symbol's price: what `ProtoOASpotEvent` says, which carries only the sides
/// that changed, over what earlier ones said.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spot {
    pub symbol_id: i64,
    /// In 1/100,000 of a price. cTrader charts bids, so the ask is not kept.
    pub bid: Option<u64>,
    pub timestamp_ms: Option<i64>,
    /// The live trendbars of this event, `ProtoOATrendbar` objects.
    pub trendbars: Vec<Value>,
}

/// A request that cTrader, or the way to it, did not answer.
#[derive(Clone, Debug)]
pub(super) struct Rejection {
    /// cTrader's `errorCode`; empty when the failure was not its answer.
    pub code: String,
    pub error: ProviderError,
}

impl From<ProviderError> for Rejection {
    fn from(error: ProviderError) -> Self {
        Self {
            code: String::new(),
            error,
        }
    }
}

fn network(detail: impl Into<String>) -> ProviderError {
    ProviderError::http(DataSource::CTrader, http::Error::Network(detail.into()))
}

/// What the thread that talks is asked to do.
enum Command {
    /// A request, answered with the payload of its response. `None` asks only that the
    /// connection be up.
    Call {
        request: Option<(u32, Value)>,
        reply: mpsc::Sender<Result<Value, Rejection>>,
    },
    /// What watcher `id` follows from now on.
    Follow {
        id: u64,
        wanted: Vec<Subscription>,
        events: mpsc::Sender<Spot>,
    },
    Unfollow {
        id: u64,
    },
}

/// What the thread that talks shares with those who ask.
#[derive(Default)]
struct Shared {
    /// Set when another login took over: the thread ends and watchers are told.
    closed: AtomicBool,
    account: Mutex<Option<u64>>,
    /// Every access and refresh token pair this session has held.
    tokens: Mutex<Vec<(String, String)>>,
    latest: Mutex<Latest>,
}

/// The newest of what is subscribed, held only while the connection that subscribed it lasts, so
/// nothing in it can be stale.
#[derive(Default)]
struct Latest {
    spots: HashMap<i64, Spot>,
    /// The forming trendbar of a symbol and period, with the bid it came with.
    bars: HashMap<(i64, &'static str), (Value, Option<u64>)>,
}

struct Session {
    login: CTraderCredentials,
    commands: mpsc::Sender<Command>,
    shared: Arc<Shared>,
}

impl Session {
    fn start(
        login: CTraderCredentials,
        sockets: Arc<dyn Sockets>,
        credentials: Arc<dyn Credentials>,
    ) -> Arc<Self> {
        let (commands, inbox) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        lock(&shared.tokens).push((login.access_token.clone(), login.refresh_token.clone()));
        let link = link::Link::new(
            login.clone(),
            sockets,
            credentials,
            Arc::clone(&shared),
            inbox,
        );
        std::thread::spawn(move || link.run());
        Arc::new(Self {
            login,
            commands,
            shared,
        })
    }

    /// Whether this session is `login`'s: the same application, account and environment, with
    /// tokens it has held (a caller may still hold the ones it renewed).
    fn serves(&self, login: &CTraderCredentials) -> bool {
        let own = &self.login;
        own.environment == login.environment
            && own.client_id == login.client_id
            && own.client_secret == login.client_secret
            && own.account_id == login.account_id
            && lock(&self.shared.tokens).iter().any(|(access, refresh)| {
                *access == login.access_token && *refresh == login.refresh_token
            })
    }

    fn call(&self, request: Option<(u32, Value)>) -> Result<Value, Rejection> {
        let (reply, answer) = mpsc::channel();
        self.commands
            .send(Command::Call { request, reply })
            .map_err(|_| network("the cTrader session ended"))?;
        answer
            .recv_timeout(ANSWER_TIMEOUT)
            .map_err(|_| network("cTrader did not answer"))?
    }

    fn close(&self) {
        self.shared.closed.store(true, Ordering::Release);
        // Wakes a thread that is waiting for work.
        let _ = self.commands.send(Command::Unfollow { id: 0 });
    }
}

pub(super) struct Client {
    sockets: Arc<dyn Sockets>,
    credentials: Arc<dyn Credentials>,
    current: Mutex<Option<Arc<Session>>>,
}

impl Client {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            sockets: context.sockets.clone(),
            credentials: context.credentials.clone(),
            current: Mutex::new(None),
        }
    }

    /// `login`'s session, which replaces another login's.
    fn session(&self, login: &CTraderCredentials) -> Arc<Session> {
        let mut current = lock(&self.current);
        if let Some(session) = current.as_ref().filter(|session| session.serves(login)) {
            return Arc::clone(session);
        }
        let session = Session::start(
            login.clone(),
            self.sockets.clone(),
            self.credentials.clone(),
        );
        if let Some(replaced) = current.replace(Arc::clone(&session)) {
            replaced.close();
        }
        session
    }

    fn existing(&self, login: &CTraderCredentials) -> Option<Arc<Session>> {
        lock(&self.current)
            .as_ref()
            .filter(|session| session.serves(login))
            .cloned()
    }

    /// Sends an account request and waits for the payload of its answer.
    pub fn call(
        &self,
        login: &CTraderCredentials,
        payload_type: u32,
        payload: Value,
    ) -> Result<Value, Rejection> {
        self.session(login).call(Some((payload_type, payload)))
    }

    /// The `ctidTraderAccountId` `login` trades as, connecting to learn it if need be.
    pub fn account(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        let session = self.session(login);
        if let Some(account) = *lock(&session.shared.account) {
            return Ok(account);
        }
        session.call(None).map_err(|rejection| rejection.error)?;
        let account = *lock(&session.shared.account);
        account.ok_or_else(|| network("the cTrader connection was lost"))
    }

    /// The price of a symbol something is following now.
    pub fn spot(&self, login: &CTraderCredentials, symbol_id: i64) -> Option<Spot> {
        let session = self.existing(login)?;
        let latest = lock(&session.shared.latest);
        latest.spots.get(&symbol_id).cloned()
    }

    /// The forming trendbar of a symbol and period something is following now, and its bid.
    pub fn live_bar(
        &self,
        login: &CTraderCredentials,
        symbol_id: i64,
        period: &'static str,
    ) -> Option<(Value, Option<u64>)> {
        let session = self.existing(login)?;
        let latest = lock(&session.shared.latest);
        latest.bars.get(&(symbol_id, period)).cloned()
    }

    /// A follower of `login`'s prices; it follows nothing until told.
    pub fn watch(&self, login: &CTraderCredentials) -> Watch {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (events, received) = mpsc::channel();
        Watch {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            session: self.session(login),
            events,
            received,
        }
    }

    /// Authenticates `login` on a connection of its own and returns the account it resolves to.
    pub fn test(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        let mut login = login.clone();
        handshake::open(self.sockets.as_ref(), &mut login, &mut |used, renewed| {
            self.credentials.renew_ctrader(used, renewed)
        })
        .map(|(_, account)| account)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(session) = lock(&self.current).take() {
            session.close();
        }
    }
}

/// One follower of live prices. Dropping it stops the following.
pub(super) struct Watch {
    id: u64,
    session: Arc<Session>,
    events: mpsc::Sender<Spot>,
    received: mpsc::Receiver<Spot>,
}

/// The session a [`Watch`] followed was replaced by another login's.
#[derive(Debug)]
pub(super) struct Closed;

impl Watch {
    pub fn follow(&self, wanted: Vec<Subscription>) {
        let _ = self.session.commands.send(Command::Follow {
            id: self.id,
            wanted,
            events: self.events.clone(),
        });
    }

    /// The next price within `wait`.
    pub fn next(&self, wait: Duration) -> Result<Option<Spot>, Closed> {
        if self.session.shared.closed.load(Ordering::Acquire) {
            return Err(Closed);
        }
        Ok(self.received.recv_timeout(wait).ok())
    }

    pub fn serves(&self, login: &CTraderCredentials) -> bool {
        !self.session.shared.closed.load(Ordering::Acquire) && self.session.serves(login)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self
            .session
            .commands
            .send(Command::Unfollow { id: self.id });
    }
}
