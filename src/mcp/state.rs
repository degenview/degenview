//! State shared between the MCP server threads and the app: the client list, the global
//! permission cap, the server status and a generation counter.
//!
//! Every request reads this fresh, so revoking a credential or changing a permission takes
//! effect on the very next request. Nothing here knows about HTTP or egui.

use crate::clock::now_ms;
use crate::host::fundamentals::FundamentalsHost;
use crate::i18n::tr;
use crate::mcp::audit::AuditQueue;
use crate::mcp::backtests::BacktestRegistry;
use crate::mcp::data::{AppData, DataWorld};
use crate::mcp::transport::cancel::CallRegistry;
use crate::mcp::transport::limits::{RateLimiter, RateLimits};
use crate::model::mcp::{
    InAppMode, McpClient, Missing, Peer, Permission, PermissionSet, is_in_app_client,
};
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use crate::store::scripts::ScriptStore;
use degenview_market::error::ProviderError;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::{lock, read, write};
use std::collections::HashMap;
#[cfg(test)]
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// Opens the script library; replaceable so tests never read the user's scripts.
pub type ScriptLocator = Box<dyn Fn() -> Option<ScriptStore> + Send + Sync>;

/// Searches a provider for symbols; replaceable so tests never reach the network.
pub type MarketSearch =
    Arc<dyn Fn(DataSource, &str) -> Result<Vec<SearchResult>, ProviderError> + Send + Sync>;

/// Fetches candles from a provider: `(source, symbol, timeframe, limit)`. Replaceable so
/// tests never reach the network.
pub type CandleFetch = Arc<
    dyn Fn(
            DataSource,
            &str,
            degenview_market_core::Timeframe,
            u32,
        ) -> Result<Vec<degenview_market_core::Kline>, ProviderError>
        + Send
        + Sync,
>;

/// Reads the Fear & Greed Index: `(with_history)`. Replaceable so tests never reach the network.
pub type FearGreedFetch = Arc<
    dyn Fn(bool) -> Result<degenview_market_core::market::cmc::LatestReading, ProviderError>
        + Send
        + Sync,
>;

/// Reads the economic calendar: `(first_day, last_day, high_only, abandoned)`, days counted from
/// 1970; no further page is asked for once `abandoned` says so. Replaceable so tests never reach
/// the network.
pub type CalendarFetch = Arc<
    dyn Fn(
            i64,
            i64,
            bool,
            &dyn Fn() -> bool,
        ) -> Result<Vec<degenview_calendar::EconomicEvent>, degenview_calendar::Error>
        + Send
        + Sync,
>;

/// Script reads and compiles running at once.
const PINE_JOBS: usize = 2;
/// Provider searches running at once. Each is a blocking network call.
const SEARCH_JOBS: usize = 4;
/// Provider candle fetches running at once for the market candles tool.
const CANDLE_JOBS: usize = 3;
/// Quote requests running at once. Each holds a demand on the quote coordinator while it waits.
const QUOTE_JOBS: usize = 4;
/// Fundamentals requests waiting at once; the service itself has two workers.
const FUNDAMENTALS_JOBS: usize = 4;
/// Where the demand ids of MCP quote requests start: clear of every window, alert and card owner.
const QUOTE_OWNER_BASE: u64 = 1 << 59;

pub use crate::service::watchlist_quotes::QuoteAccess;

/// Who a request was authenticated as. Carried in the HTTP request extensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    pub id: String,
    pub name: String,
    /// The address the request came from (the socket's, never a header's). Always known here:
    /// an unknown peer is refused before an identity exists.
    pub peer: Peer,
    /// Asked about as a remote credential: the request came from another machine, or the
    /// credential may be used from one, as of the moment it was authenticated. Fixed then, so a
    /// request already queued keeps its origin when remote access is switched off before it runs.
    pub remote: bool,
}

impl ClientIdentity {
    /// Where the request came from, for the bridge to carry to the moment it runs.
    pub fn origin(&self) -> Origin {
        Origin {
            peer: self.peer,
            remote: self.remote,
        }
    }
}

/// What a queued request remembers of how it arrived (see [`ClientIdentity::remote`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub peer: Peer,
    pub remote: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpStatus {
    Disabled,
    Starting,
    Running { port: u16 },
    Stopping,
    Failed(String),
}

impl McpStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Disabled => tr!("Disabled"),
            Self::Starting => tr!("Starting"),
            Self::Running { .. } => tr!("Running"),
            Self::Stopping => tr!("Stopping"),
            Self::Failed(_) => tr!("Failed"),
        }
    }
}

#[derive(Default)]
struct Config {
    clients: Vec<McpClient>,
    global: PermissionSet,
    /// The most a client with remote access may do (`McpSettings::remote_ceiling`).
    remote_ceiling: PermissionSet,
    /// What the assistant built into the app may do (`McpSettings::in_app`). Nothing until the
    /// saved settings have been read and checked.
    in_app: PermissionSet,
    /// The sessions of that assistant that are open, and the mode each was opened in.
    in_app_sessions: HashMap<String, InAppMode>,
}

/// A request's demand on the quote feed; released when dropped, even if the request is cancelled.
pub struct QuoteLease {
    access: QuoteAccess,
    owner: u64,
}

impl QuoteLease {
    pub fn book(&self) -> &WatchlistQuoteBook {
        &self.access.book
    }
}

impl Drop for QuoteLease {
    fn drop(&mut self) {
        self.access.coordinator.release(self.owner);
    }
}

pub struct McpShared {
    config: RwLock<Config>,
    status: Mutex<McpStatus>,
    generation: AtomicU64,
    usage_dirty: AtomicBool,
    require_confirmation: AtomicBool,
    /// The assistant built into the app acts without asking (`McpSettings::in_app_always_allow`).
    /// Starts off, so settings that have not loaded yet ask rather than act.
    in_app_always_allow: AtomicBool,
    limiter: Mutex<RateLimiter>,
    calls: Arc<CallRegistry>,
    audit: AuditQueue,
    pine_jobs: Arc<tokio::sync::Semaphore>,
    script_locator: RwLock<ScriptLocator>,
    search_jobs: Arc<tokio::sync::Semaphore>,
    quote_jobs: Arc<tokio::sync::Semaphore>,
    fundamentals_jobs: Arc<tokio::sync::Semaphore>,
    candle_jobs: Arc<tokio::sync::Semaphore>,
    candle_fetch: RwLock<CandleFetch>,
    fear_greed_fetch: RwLock<FearGreedFetch>,
    calendar_fetch: RwLock<CalendarFetch>,
    market_search: RwLock<MarketSearch>,
    data: RwLock<Arc<dyn DataWorld>>,
    quotes: RwLock<Option<QuoteAccess>>,
    fundamentals: RwLock<Option<FundamentalsHost>>,
    next_quote_owner: AtomicU64,
    next_in_app_session: AtomicU64,
    backtests: BacktestRegistry,
}

impl McpShared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            config: RwLock::new(Config {
                remote_ceiling: crate::model::mcp::default_remote_ceiling(),
                ..Config::default()
            }),
            status: Mutex::new(McpStatus::Disabled),
            generation: AtomicU64::new(1),
            usage_dirty: AtomicBool::new(false),
            require_confirmation: AtomicBool::new(true),
            in_app_always_allow: AtomicBool::new(false),
            limiter: Mutex::new(RateLimiter::new(RateLimits::default())),
            calls: Arc::new(CallRegistry::default()),
            audit: AuditQueue::default(),
            pine_jobs: Arc::new(tokio::sync::Semaphore::new(PINE_JOBS)),
            script_locator: RwLock::new(Box::new(ScriptStore::default_location)),
            search_jobs: Arc::new(tokio::sync::Semaphore::new(SEARCH_JOBS)),
            quote_jobs: Arc::new(tokio::sync::Semaphore::new(QUOTE_JOBS)),
            fundamentals_jobs: Arc::new(tokio::sync::Semaphore::new(FUNDAMENTALS_JOBS)),
            candle_jobs: Arc::new(tokio::sync::Semaphore::new(CANDLE_JOBS)),
            candle_fetch: RwLock::new(Arc::new(crate::service::fetch_klines)),
            fear_greed_fetch: RwLock::new(Arc::new(crate::service::cmc_fear_greed)),
            calendar_fetch: RwLock::new(Arc::new(crate::service::calendar::fetch_range)),
            market_search: RwLock::new(Arc::new(|source, query| {
                crate::service::search(source, query)
            })),
            data: RwLock::new(Arc::new(AppData)),
            quotes: RwLock::new(None),
            fundamentals: RwLock::new(None),
            next_quote_owner: AtomicU64::new(QUOTE_OWNER_BASE),
            next_in_app_session: AtomicU64::new(1),
            backtests: BacktestRegistry::default(),
        })
    }

    fn read(&self) -> RwLockReadGuard<'_, Config> {
        read(&self.config)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Config> {
        write(&self.config)
    }

    pub fn set_remote_ceiling(&self, ceiling: PermissionSet) {
        self.write().remote_ceiling = ceiling;
    }

    /// Replaces what the assistant built into the app may do. Every open session sees it on its
    /// next call, like any other permission.
    pub fn set_in_app(&self, permissions: PermissionSet) {
        self.write().in_app = permissions;
    }

    /// Opens a session of the built-in assistant. Its identity is made here, never read from a
    /// request: an id that was not issued by this call is not a session and has no permissions.
    pub fn open_in_app_session(&self, mode: InAppMode) -> ClientIdentity {
        let number = self.next_in_app_session.fetch_add(1, Ordering::AcqRel);
        let id = format!("{}{number}", crate::model::mcp::IN_APP_ID_PREFIX);
        self.write().in_app_sessions.insert(id.clone(), mode);
        ClientIdentity {
            id,
            name: tr!("Doji").to_owned(),
            peer: Peer::from_ip(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
            remote: false,
        }
    }

    /// Changes what an open session may do. A session that is closed stays closed.
    pub fn set_in_app_mode(&self, client_id: &str, mode: InAppMode) {
        if let Some(open) = self.write().in_app_sessions.get_mut(client_id) {
            *open = mode;
        }
    }

    pub fn close_in_app_session(&self, client_id: &str) {
        self.write().in_app_sessions.remove(client_id);
    }

    /// The ids of the sessions that are open.
    pub fn in_app_sessions(&self) -> Vec<String> {
        self.read().in_app_sessions.keys().cloned().collect()
    }

    pub fn replace(&self, clients: Vec<McpClient>, global: PermissionSet) {
        lock(&self.limiter).retain_clients(clients.iter().map(|client| client.id.as_str()));
        let mut config = self.write();
        config.clients = clients;
        config.global = global;
    }

    /// Whether high-impact calls wait for the user's approval. Starts on, so a server that has
    /// not loaded its settings yet asks rather than acts.
    pub fn require_confirmation(&self) -> bool {
        self.require_confirmation.load(Ordering::Acquire)
    }

    pub fn set_require_confirmation(&self, required: bool) {
        self.require_confirmation.store(required, Ordering::Release);
    }

    /// Whether the assistant built into the app is let do what it was granted without asking.
    pub fn in_app_always_allow(&self) -> bool {
        self.in_app_always_allow.load(Ordering::Acquire)
    }

    pub fn set_in_app_always_allow(&self, always: bool) {
        self.in_app_always_allow.store(always, Ordering::Release);
    }

    /// Rows for the activity log, waiting for the app thread to write them.
    pub fn audit(&self) -> &AuditQueue {
        &self.audit
    }

    /// The tool calls in flight, so a `notifications/cancelled` can find the one it names.
    pub fn calls(&self) -> &Arc<CallRegistry> {
        &self.calls
    }

    /// Counts one failed authentication against the shared bucket (and, from another machine,
    /// against that address's own first). `Err` is how long the caller should wait. Only bad credentials ever pass through here, so valid ones are never slowed
    /// by a flood of bad ones.
    pub fn note_failed_auth(&self, peer: Option<Peer>) -> Result<(), Duration> {
        lock(&self.limiter).failed_auth(peer, Instant::now())
    }

    /// Counts one call from `client_id` against its own bucket.
    pub fn note_client_call(&self, client_id: &str) -> Result<(), Duration> {
        lock(&self.limiter).client_call(client_id, Instant::now())
    }

    /// Replaces the rate limits and refills every bucket. Tests use it to make limits easy to
    /// reach (or impossible to reach).
    #[cfg(test)]
    pub fn set_rate_limits(&self, limits: RateLimits) {
        lock(&self.limiter).set_limits(limits);
    }

    pub fn clients(&self) -> Vec<McpClient> {
        self.read().clients.clone()
    }

    /// The name a question is asked in: a credential's, or the built-in assistant's own for one of
    /// its sessions (which is no credential, so no row holds a name for it). Empty when unknown.
    pub fn client_name(&self, client_id: &str) -> String {
        let config = self.read();
        if config.in_app_sessions.contains_key(client_id) {
            return tr!("Doji").to_owned();
        }
        config
            .clients
            .iter()
            .find(|client| client.id == client_id)
            .map(|client| client.name.clone())
            .unwrap_or_default()
    }

    pub fn global(&self) -> PermissionSet {
        self.read().global.clone()
    }

    /// Resolves a bearer token to its client. Compares against every stored verifier in
    /// constant time, so the response time does not reveal how much of a token matched.
    /// Records the use for the "last used" column.
    ///
    /// `peer` is the address the request came from. A valid token from an address its client may
    /// not be used from is refused exactly like an unknown token, so the answer never says that
    /// the token was right. `None` (unknown) counts as remote.
    pub fn authenticate_from(&self, token: &str, peer: Option<Peer>) -> Option<ClientIdentity> {
        self.authenticate_with(token, peer, || {})
    }

    /// [`Self::authenticate_from`] a client on this machine. Tests only: the server always knows
    /// the peer.
    #[cfg(test)]
    pub fn authenticate(&self, token: &str) -> Option<ClientIdentity> {
        self.authenticate_from(
            token,
            Some(Peer::from_ip(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))),
        )
    }

    /// [`Self::authenticate`] with a hook that runs after the match, while no lock is held.
    /// Tests use it to replace the client list at the one moment that used to matter.
    ///
    /// The match is carried across the unlocked gap as the client's id, never as a position in
    /// the list (a revocation shifts positions), and the verifier is checked again against
    /// whichever client now has that id. So a token only ever yields the client whose verifier
    /// matched it, or nothing once that client is gone or its credential was replaced.
    fn authenticate_with(
        &self,
        token: &str,
        peer: Option<Peer>,
        between: impl FnOnce(),
    ) -> Option<ClientIdentity> {
        let presented = crate::mcp::transport::auth::verifier_hex(token);
        let mut matched: Option<String> = None;
        {
            let config = self.read();
            // Every verifier is compared, with no early exit, so timing does not reveal
            // which one matched.
            for client in &config.clients {
                if crate::mcp::transport::auth::verifiers_match(&client.verifier, &presented) {
                    matched = Some(client.id.clone());
                }
            }
        }
        let id = matched?;
        between();
        let mut config = self.write();
        let client = config.clients.iter_mut().find(|client| {
            client.id == id
                && crate::mcp::transport::auth::verifiers_match(&client.verifier, &presented)
        })?;
        // After the verifier, so the order of checks is not an oracle for which tokens exist;
        // before any use is recorded, so a refused address leaves no trace on the client.
        let peer = peer?;
        if !client.accepts_peer(Some(peer)) {
            return None;
        }
        client.last_used_ms = Some(now_ms());
        self.usage_dirty.store(true, Ordering::Release);
        Some(ClientIdentity {
            id: client.id.clone(),
            name: client.name.clone(),
            peer,
            remote: !peer.local || client.remote_allowed,
        })
    }

    /// What `client_id` may do right now: its grants capped by the global permissions. A
    /// revoked (unknown) client has nothing.
    pub fn effective(&self, client_id: &str) -> PermissionSet {
        let config = self.read();
        if is_in_app_client(client_id) {
            return config.in_app_effective(client_id);
        }
        config
            .clients
            .iter()
            .find(|client| client.id == client_id)
            .map(|client| client.effective(&config.global, &config.remote_ceiling))
            .unwrap_or_default()
    }

    /// Where `permission` is not allowed for `client_id` right now (all false for a revoked client:
    /// there is nothing to turn on).
    pub fn missing_in(&self, client_id: &str, permission: Permission) -> Missing {
        let config = self.read();
        if is_in_app_client(client_id) {
            // Only the assistant's own list (and its mode) is ever missing it: the cap and the
            // ceiling are for credentials handed to other programs.
            return Missing {
                client: config.in_app_sessions.contains_key(client_id)
                    && !config.in_app_effective(client_id).contains(permission),
                ..Missing::default()
            };
        }
        config
            .clients
            .iter()
            .find(|client| client.id == client_id)
            .map(|client| client.missing_in(permission, &config.global, &config.remote_ceiling))
            .unwrap_or_default()
    }

    /// Whether `client_id` may be used from other machines. A revoked (unknown) client counts as
    /// remote: a question about it is never skipped on the strength of a client that is gone.
    pub fn is_remote_client(&self, client_id: &str) -> bool {
        if is_in_app_client(client_id) {
            return false;
        }
        self.read()
            .clients
            .iter()
            .find(|client| client.id == client_id)
            .is_none_or(|client| client.remote_allowed)
    }

    /// Whether the credential, as it is now, still admits a request that arrived as `origin`. A
    /// request that waited in the queue is judged again just before it runs, as its permission is:
    /// remote access switched off, or its address taken out of the allowed ranges, in between
    /// stops it.
    pub fn accepts_origin(&self, client_id: &str, origin: &Origin) -> bool {
        if is_in_app_client(client_id) {
            return !origin.remote && self.read().in_app_sessions.contains_key(client_id);
        }
        self.read()
            .clients
            .iter()
            .find(|client| client.id == client_id)
            .is_some_and(|client| client.accepts_peer(Some(origin.peer)))
    }

    pub fn allows(&self, client_id: &str, permission: Permission) -> bool {
        self.effective(client_id).contains(permission)
    }

    /// The clients, when a use was recorded since the last call; the host persists them.
    pub fn take_usage_update(&self) -> Option<Vec<McpClient>> {
        self.usage_dirty
            .swap(false, Ordering::AcqRel)
            .then(|| self.clients())
    }

    /// Marks the "last used" times as not yet saved again, after a failed save.
    pub fn mark_usage_dirty(&self) {
        self.usage_dirty.store(true, Ordering::Release);
    }

    /// A permit for one script read/compile, or `None` when too many are already running.
    pub fn try_pine_job(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.pine_jobs.clone().try_acquire_owned().ok()
    }

    /// A permit for one provider search, or `None` when too many are already running.
    pub fn try_search_job(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.search_jobs.clone().try_acquire_owned().ok()
    }

    /// A permit for one quote request, or `None` when too many are already waiting.
    pub fn try_quote_job(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.quote_jobs.clone().try_acquire_owned().ok()
    }

    /// A permit for one fundamentals request, or `None` when too many are already waiting.
    pub fn try_fundamentals_job(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.fundamentals_jobs.clone().try_acquire_owned().ok()
    }

    /// A permit for one candle fetch, or `None` when too many are already running.
    pub fn try_candle_job(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.candle_jobs.clone().try_acquire_owned().ok()
    }

    pub fn candle_fetch(&self) -> CandleFetch {
        read(&self.candle_fetch).clone()
    }

    /// Points candle fetches somewhere else (tests serve canned bars).
    #[cfg(test)]
    pub fn set_candle_fetch(&self, fetch: CandleFetch) {
        *write(&self.candle_fetch) = fetch;
    }

    pub fn fear_greed_fetch(&self) -> FearGreedFetch {
        read(&self.fear_greed_fetch).clone()
    }

    /// Points Fear & Greed reads somewhere else (tests serve canned readings).
    #[cfg(test)]
    pub fn set_fear_greed_fetch(&self, fetch: FearGreedFetch) {
        *write(&self.fear_greed_fetch) = fetch;
    }

    pub fn calendar_fetch(&self) -> CalendarFetch {
        read(&self.calendar_fetch).clone()
    }

    /// Points economic calendar reads somewhere else (tests serve canned releases).
    #[cfg(test)]
    pub fn set_calendar_fetch(&self, fetch: CalendarFetch) {
        *write(&self.calendar_fetch) = fetch;
    }

    /// The batch backtest jobs of this server.
    pub fn backtests(&self) -> &BacktestRegistry {
        &self.backtests
    }

    /// Points backtest history loading somewhere else (tests serve canned bars).
    #[cfg(test)]
    pub fn set_range_fetch(&self, fetch: crate::host::pine::backtest::RangeFetch) {
        self.backtests.set_range_fetch(fetch);
    }

    /// Points backtest history's disk cache somewhere else, or nowhere (tests have none unless
    /// they set one).
    #[cfg(test)]
    pub fn set_history_cache(&self, cache: Option<crate::host::pine::backtest::HistoryCache>) {
        self.backtests.set_history_cache(cache);
    }

    /// Points backtest funding loading somewhere else (tests serve canned rates).
    #[cfg(test)]
    pub fn set_funding_fetch(&self, fetch: crate::host::pine::backtest::FundingFetch) {
        self.backtests.set_funding_fetch(fetch);
    }

    /// Points a backtest's `request.security` somewhere else (tests serve none).
    #[cfg(test)]
    pub fn set_security_factory(&self, factory: crate::host::pine::backtest::SecurityFactory) {
        self.backtests.set_security_factory(factory);
    }

    pub fn market_search(&self) -> MarketSearch {
        read(&self.market_search).clone()
    }

    /// Points symbol search somewhere else (tests serve canned results).
    #[cfg(test)]
    pub fn set_market_search(&self, search: MarketSearch) {
        *write(&self.market_search) = search;
    }

    /// The user's own data as the data tools see it.
    pub fn data(&self) -> Arc<dyn DataWorld> {
        read(&self.data).clone()
    }

    /// Points the data tools somewhere else (tests keep their series in memory).
    #[cfg(test)]
    pub fn set_data(&self, data: Arc<dyn DataWorld>) {
        *write(&self.data) = data;
    }

    /// Hands the server the app's quote feed. Until then (and in tests that never do) quotes
    /// are unavailable.
    pub fn attach_quotes(&self, access: QuoteAccess) {
        *write(&self.quotes) = Some(access);
    }

    pub fn quotes(&self) -> Option<QuoteAccess> {
        read(&self.quotes).clone()
    }

    /// Hands the server the app's company data. Until then (and when the app has no cache folder,
    /// or in tests that never do) fundamentals are unavailable.
    pub fn attach_fundamentals(&self, host: FundamentalsHost) {
        *write(&self.fundamentals) = Some(host);
    }

    pub fn fundamentals(&self) -> Option<FundamentalsHost> {
        read(&self.fundamentals).clone()
    }

    /// Asks for `instruments` to be quoted until the returned lease is dropped. A lease has its
    /// own owner id, so concurrent requests never replace each other's demand.
    pub fn lease_quotes(&self, access: QuoteAccess, instruments: Vec<InstrumentId>) -> QuoteLease {
        let owner = self.next_quote_owner.fetch_add(1, Ordering::AcqRel);
        access.coordinator.set_demand(owner, instruments, true);
        QuoteLease { access, owner }
    }

    pub fn script_store(&self) -> Option<ScriptStore> {
        (read(&self.script_locator))()
    }

    /// Points script reads somewhere else (tests serve a throwaway library).
    #[cfg(test)]
    pub fn set_script_locator(&self, locator: ScriptLocator) {
        *write(&self.script_locator) = locator;
    }

    pub fn status(&self) -> McpStatus {
        lock(&self.status).clone()
    }

    pub fn set_status(&self, status: McpStatus) {
        *lock(&self.status) = status;
    }

    /// Bumped whenever the server stops: requests queued under an older generation never run.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn bump_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// The generation a request from `client_id` is held to. Stopping or restarting the server
    /// for other programs ends what they had queued; the assistant built into the app does not
    /// use that server, so its requests are not ended with it.
    pub fn generation_of(&self, client_id: &str) -> u64 {
        if is_in_app_client(client_id) {
            IN_APP_GENERATION
        } else {
            self.generation()
        }
    }
}

/// The one generation of the built-in assistant's requests. It never moves.
const IN_APP_GENERATION: u64 = 0;

impl Config {
    /// What an open session of the built-in assistant may do: its own list, and in `Ask` only
    /// what looks without changing. A session that is not open has nothing.
    fn in_app_effective(&self, client_id: &str) -> PermissionSet {
        match self.in_app_sessions.get(client_id) {
            Some(InAppMode::Act) => self.in_app.clone(),
            Some(InAppMode::Ask) => self.in_app.intersect(&PermissionSet::read_only()),
            None => PermissionSet::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::transport::auth::verifier_hex;

    fn client(id: &str, token: &str, permissions: &[Permission]) -> McpClient {
        McpClient {
            id: id.into(),
            name: format!("client {id}"),
            verifier: verifier_hex(token),
            permissions: PermissionSet::of(permissions.iter().copied()),
            created_at_ms: 0,
            last_used_ms: None,
            remote_allowed: false,
            allowed_cidrs: Vec::new(),
        }
    }

    fn peer(text: &str) -> Option<Peer> {
        Some(Peer::from_ip(text.parse().unwrap()))
    }

    fn remote_client(id: &str, token: &str, cidrs: &[&str]) -> McpClient {
        McpClient {
            remote_allowed: true,
            allowed_cidrs: cidrs
                .iter()
                .map(|c| crate::model::mcp::Cidr::parse(c).unwrap())
                .collect(),
            ..client(
                id,
                token,
                &[Permission::ChartsRead, Permission::ChartsCreate],
            )
        }
    }

    #[test]
    fn a_valid_token_from_an_address_it_may_not_use_is_refused_like_an_unknown_one() {
        let shared = McpShared::new();
        shared.replace(
            vec![
                client("local", "token-local", &[Permission::ChartsRead]),
                remote_client("lan", "token-lan", &["192.168.1.0/24"]),
                remote_client("open", "token-open", &[]),
            ],
            PermissionSet::everything(),
        );
        let from = |token, at| shared.authenticate_from(token, at).map(|i| i.id);
        // A credential without remote access works from this machine only.
        assert_eq!(
            from("token-local", peer("127.0.0.1")).as_deref(),
            Some("local")
        );
        assert_eq!(from("token-local", peer("::1")).as_deref(), Some("local"));
        assert_eq!(from("token-local", peer("192.168.1.9")), None);
        // With remote access: inside its ranges, from anywhere when it has none.
        assert_eq!(
            from("token-lan", peer("192.168.1.9")).as_deref(),
            Some("lan")
        );
        assert_eq!(from("token-lan", peer("203.0.113.9")), None);
        assert_eq!(from("token-lan", peer("127.0.0.1")).as_deref(), Some("lan"));
        assert_eq!(
            from("token-open", peer("203.0.113.9")).as_deref(),
            Some("open")
        );
        // An unknown peer is a remote one.
        assert_eq!(from("token-open", None), None);
        assert_eq!(from("token-local", None), None);
        // A wrong token from an allowed address is no better off.
        assert_eq!(from("nope", peer("192.168.1.9")), None);
    }

    #[test]
    fn a_client_is_remote_when_it_may_be_used_remotely_or_is_gone() {
        let shared = McpShared::new();
        shared.replace(
            vec![
                client("local", "t1", &[]),
                remote_client("remote", "t2", &[]),
            ],
            PermissionSet::none(),
        );
        assert!(!shared.is_remote_client("local"));
        assert!(shared.is_remote_client("remote"));
        assert!(shared.is_remote_client("revoked"));
    }

    #[test]
    fn a_credential_that_may_not_leave_this_machine_works_from_this_machines_own_address() {
        // The server listens on the Mac's LAN address and a client on that Mac connects to it, so
        // the peer is the LAN address itself (`local`, see `Peer::of_connection`). Another host on
        // the same network is not.
        let own: IpAddr = "192.168.1.20".parse().unwrap();
        let shared = McpShared::new();
        shared.replace(
            vec![
                client("local", "token-local", &[Permission::ChartsRead]),
                remote_client("lan", "token-lan", &["10.9.9.0/24"]),
            ],
            PermissionSet::everything(),
        );
        let here = Some(Peer::of_connection(own, own));
        let there = Some(Peer::of_connection("192.168.1.21".parse().unwrap(), own));
        let id = |token, peer| shared.authenticate_from(token, peer).map(|i| i.id);
        assert_eq!(id("token-local", here).as_deref(), Some("local"));
        assert_eq!(id("token-local", there), None);
        // A range limits where a remote credential may come from, not this machine.
        assert_eq!(id("token-lan", here).as_deref(), Some("lan"));
        assert_eq!(id("token-lan", there), None);
    }

    #[test]
    fn a_refused_address_leaves_no_trace_on_the_client() {
        let shared = McpShared::new();
        shared.replace(
            vec![client("a", "token-a", &[Permission::ChartsRead])],
            PermissionSet::everything(),
        );
        assert!(
            shared
                .authenticate_from("token-a", peer("192.168.1.9"))
                .is_none()
        );
        assert!(
            shared.take_usage_update().is_none(),
            "no use may be recorded"
        );
        assert!(shared.clients()[0].last_used_ms.is_none());
    }

    #[test]
    fn the_ceiling_caps_a_remote_client_and_follows_the_setting() {
        let shared = McpShared::new();
        shared.replace(
            vec![
                remote_client("remote", "token-r", &[]),
                client(
                    "local",
                    "token-l",
                    &[Permission::ChartsRead, Permission::ChartsCreate],
                ),
            ],
            PermissionSet::everything(),
        );
        // The default ceiling is reads only.
        assert!(shared.allows("remote", Permission::ChartsRead));
        assert!(!shared.allows("remote", Permission::ChartsCreate));
        assert!(shared.allows("local", Permission::ChartsCreate));

        shared.set_remote_ceiling(PermissionSet::everything());
        assert!(shared.allows("remote", Permission::ChartsCreate));
        shared.set_remote_ceiling(PermissionSet::none());
        assert!(shared.effective("remote").is_empty());
        assert!(shared.allows("local", Permission::ChartsCreate));
    }

    #[test]
    fn authenticates_only_known_tokens_and_records_use() {
        let shared = McpShared::new();
        shared.replace(
            vec![client("a", "token-a", &[]), client("b", "token-b", &[])],
            PermissionSet::none(),
        );
        assert_eq!(shared.authenticate("token-b").unwrap().id, "b");
        assert!(shared.authenticate("token-c").is_none());
        assert!(shared.authenticate("").is_none());
        let update = shared.take_usage_update().expect("use recorded");
        assert!(
            update
                .iter()
                .find(|c| c.id == "b")
                .unwrap()
                .last_used_ms
                .is_some()
        );
        assert!(
            update
                .iter()
                .find(|c| c.id == "a")
                .unwrap()
                .last_used_ms
                .is_none()
        );
        assert!(shared.take_usage_update().is_none());
    }

    #[test]
    fn a_token_never_resolves_to_another_client_when_the_list_shifts_mid_check() {
        let shared = McpShared::new();
        shared.replace(
            vec![
                client("a", "token-a", &[]),
                client("b", "token-b", &[]),
                client("c", "token-c", &[]),
            ],
            PermissionSet::none(),
        );
        // Token B matches client B at position 1; then client A is revoked, so position 1
        // is now client C. The old code returned C here.
        let identity = shared.authenticate_with(
            "token-b",
            Some(Peer::from_ip(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))),
            || {
                shared.replace(
                    vec![client("b", "token-b", &[]), client("c", "token-c", &[])],
                    PermissionSet::none(),
                );
            },
        );
        assert_eq!(identity.unwrap().id, "b");
        let clients = shared.clients();
        assert!(
            clients
                .iter()
                .find(|c| c.id == "b")
                .unwrap()
                .last_used_ms
                .is_some()
        );
        assert!(
            clients
                .iter()
                .find(|c| c.id == "c")
                .unwrap()
                .last_used_ms
                .is_none()
        );
    }

    #[test]
    fn a_token_whose_client_is_revoked_mid_check_gets_no_identity() {
        let shared = McpShared::new();
        shared.replace(
            vec![client("a", "token-a", &[]), client("b", "token-b", &[])],
            PermissionSet::none(),
        );
        let identity = shared.authenticate_with(
            "token-b",
            Some(Peer::from_ip(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))),
            || shared.replace(Vec::new(), PermissionSet::none()),
        );
        assert!(identity.is_none());
        assert!(shared.take_usage_update().is_none());

        // A credential replaced under the same id no longer matches the old token.
        shared.replace(vec![client("b", "token-b", &[])], PermissionSet::none());
        let identity = shared.authenticate_with(
            "token-b",
            Some(Peer::from_ip(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))),
            || {
                shared.replace(vec![client("b", "token-b2", &[])], PermissionSet::none());
            },
        );
        assert!(identity.is_none());
    }

    #[test]
    fn revocation_and_permission_changes_apply_immediately() {
        let shared = McpShared::new();
        let both = [Permission::ChartsRead, Permission::ChartsCreate];
        shared.replace(vec![client("a", "token-a", &both)], PermissionSet::of(both));
        assert!(shared.allows("a", Permission::ChartsCreate));

        // Global cap lowered: the client's own grant no longer counts.
        shared.replace(
            vec![client("a", "token-a", &both)],
            PermissionSet::of([Permission::ChartsRead]),
        );
        assert!(shared.allows("a", Permission::ChartsRead));
        assert!(!shared.allows("a", Permission::ChartsCreate));

        // Revoked: no token, no permissions.
        shared.replace(Vec::new(), PermissionSet::of(both));
        assert!(shared.authenticate("token-a").is_none());
        assert!(shared.effective("a").is_empty());
    }

    #[test]
    fn generation_only_moves_forward() {
        let shared = McpShared::new();
        let before = shared.generation();
        assert_eq!(shared.bump_generation(), before + 1);
        assert_eq!(shared.generation(), before + 1);
    }
}
