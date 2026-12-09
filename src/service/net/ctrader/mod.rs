//! Persistent multiplexed JSON-over-WebSocket transport for Spotware cTrader Open API v2.
//!
//! Each configured account/environment maintains a single proxy-aware WebSocket session running
//! the required sequential handshake (`ApplicationAuth` -> optional `GetAccountList` ->
//! `AccountAuth`) before dispatching historical RPCs and refcounted live spot / trendbar
//! subscriptions. Expired access tokens refresh automatically via `ProtoOARefreshTokenReq` (2173).

#[cfg(test)]
mod tests;

use super::{rate_limit, ws};
use degenview_market::ctrader::wire::{
    classify_error_payload, endpoint, is_error_payload, json_u64, parse_spot_event, payload_type,
    resolve_account_id,
};
use degenview_market::error::{Asked, ErrorKind, ProviderError};
use degenview_market::ports::ctrader::{
    CTraderRetarget, CTraderSpotEvent, CTraderStreamRun, CTraderSubscription,
};
use degenview_market::ports::http;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const WORKER_POLL_TIMEOUT: Duration = Duration::from_millis(25);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const RPC_TIMEOUT: Duration = Duration::from_secs(20);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
const SILENCE_TIMEOUT: Duration = Duration::from_secs(45);
const STREAM_RECV_POLL: Duration = Duration::from_millis(100);

static NEXT_SUB_ID: AtomicU64 = AtomicU64::new(1);

type CTraderSocket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Factory creating an authenticated-transport TCP/TLS WebSocket + proxy route generation.
pub(crate) type Connector = Arc<
    dyn Fn(CTraderEnvironment) -> Result<(CTraderSocket, ws::Route), ProviderError> + Send + Sync,
>;

/// Callback invoked whenever `ProtoOARefreshTokenRes` rotates tokens so stores can persist them.
pub(crate) type TokenPersist = Arc<dyn Fn(&CTraderCredentials) + Send + Sync>;

#[derive(Clone, Eq, Hash, PartialEq)]
struct SessionKey {
    environment: CTraderEnvironment,
    client_id: String,
    client_secret: String,
    account_id: String,
}

impl SessionKey {
    fn from_login(login: &CTraderCredentials) -> Self {
        Self {
            environment: login.environment,
            client_id: login.client_id.clone(),
            client_secret: login.client_secret.clone(),
            account_id: login.account_id.clone(),
        }
    }
}

/// Shared proxy-aware cTrader Open API transport.
pub struct CTraderTransport {
    connector: Connector,
    on_refresh: Mutex<Option<TokenPersist>>,
    sessions: Mutex<HashMap<SessionKey, Arc<SessionHandle>>>,
}

static SHARED: OnceLock<CTraderTransport> = OnceLock::new();

impl CTraderTransport {
    /// Returns the process-wide shared cTrader transport.
    pub fn shared() -> &'static Self {
        SHARED.get_or_init(Self::live)
    }

    pub fn live() -> Self {
        Self::with_connector(Arc::new(connect_live))
    }

    pub fn with_connector(connector: Connector) -> Self {
        Self {
            connector,
            on_refresh: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Registers the handler called after `REFRESH_TOKEN_RES` emits fresh tokens.
    pub fn set_token_persist(&self, persist: TokenPersist) {
        *lock(&self.on_refresh) = Some(persist);
    }

    fn token_persist(&self) -> Option<TokenPersist> {
        lock(&self.on_refresh).clone()
    }

    /// Sends one authenticated JSON RPC request on the shared session for `login`.
    pub fn request(
        &self,
        login: &CTraderCredentials,
        req_type: u32,
        payload: Value,
    ) -> Result<(u32, Value), ProviderError> {
        if !login.is_configured() {
            return Err(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ));
        }
        if req_type == payload_type::GET_TRENDBARS_REQ {
            rate_limit::ctrader().wait_for_slot();
        }
        let session = self.session_for(login);
        let (reply_tx, reply_rx) = mpsc::channel();
        session.send(WorkerCmd::Rpc {
            payload_type: req_type,
            payload,
            reply: reply_tx,
        })?;
        reply_rx
            .recv_timeout(RPC_TIMEOUT)
            .map_err(|_| net_err("cTrader API response timed out waiting on session"))?
    }

    /// Runs a standalone handshake (`ApplicationAuth` -> `GetAccountList` -> `AccountAuth`)
    /// against `login` and returns the resolved `ctidTraderAccountId`.
    pub fn test_connection(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        let mut working = login.trimmed();
        if !working.is_configured() {
            return Err(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ));
        }
        let (mut socket, _route) = (self.connector)(working.environment)?;
        let persist = self.token_persist();
        let mut seq = 1u64;
        let result = handshake(
            &mut socket,
            &mut working,
            &mut seq,
            persist
                .as_ref()
                .map(|cb| cb.as_ref() as &dyn Fn(&CTraderCredentials)),
        );
        let _ = socket.close(None);
        result
    }

    /// Attaches a refcounted stream subscriber to the persistent session for `login`.
    pub fn open_stream(
        &self,
        login: &CTraderCredentials,
        specs: Vec<CTraderSubscription>,
    ) -> (CTraderStreamRun, CTraderRetarget) {
        let login = login.trimmed();
        let sub_id = NEXT_SUB_ID.fetch_add(1, Ordering::Relaxed);
        let (event_tx, event_rx) = mpsc::channel();
        let session = self.session_for(&login);
        let alive = Arc::new(AtomicBool::new(true));

        if session
            .send(WorkerCmd::Subscribe {
                id: sub_id,
                specs,
                event_tx,
            })
            .is_err()
        {
            alive.store(false, Ordering::Release);
        }

        let retarget_session = Arc::clone(&session);
        let retarget_alive = Arc::clone(&alive);
        let retarget: CTraderRetarget = Arc::new(move |next_specs| {
            if !retarget_alive.load(Ordering::Acquire) {
                return false;
            }
            retarget_session
                .send(WorkerCmd::Retarget {
                    id: sub_id,
                    specs: next_specs,
                })
                .is_ok()
        });

        let run: CTraderStreamRun = Box::new(move |shutdown, mut on_event| {
            struct Guard {
                id: u64,
                alive: Arc<AtomicBool>,
                session: Arc<SessionHandle>,
            }
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.alive.store(false, Ordering::Release);
                    let _ = self.session.send(WorkerCmd::Unsubscribe { id: self.id });
                }
            }
            let _guard = Guard {
                id: sub_id,
                alive,
                session,
            };

            while !shutdown.load(Ordering::Acquire) {
                match event_rx.recv_timeout(STREAM_RECV_POLL) {
                    Ok(event) => {
                        if !on_event(event) {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        (run, retarget)
    }

    fn session_for(&self, login: &CTraderCredentials) -> Arc<SessionHandle> {
        let key = SessionKey::from_login(login);
        let mut sessions = lock(&self.sessions);
        if let Some(existing) = sessions.get(&key)
            && !existing.should_replace(login)
        {
            return Arc::clone(existing);
        }
        let old = sessions.remove(&key);
        let persist = self.token_persist();
        let handle = SessionHandle::spawn(login.clone(), self.connector.clone(), persist);
        sessions.insert(key, Arc::clone(&handle));
        drop(sessions);
        drop(old);
        handle
    }
}

fn connect_live(env: CTraderEnvironment) -> Result<(CTraderSocket, ws::Route), ProviderError> {
    let (url, host, port) = endpoint(env);
    let (mut socket, route) = ws::connect(url, host, port).map_err(net_err)?;
    ws::configure_timeout(&mut socket, WORKER_POLL_TIMEOUT)
        .map_err(|err| net_err(err.to_string()))?;
    Ok((socket, route))
}

fn net_err(detail: impl Into<String>) -> ProviderError {
    ProviderError::http(DataSource::CTrader, http::Error::Network(detail.into()))
}

enum WorkerCmd {
    Rpc {
        payload_type: u32,
        payload: Value,
        reply: mpsc::Sender<Result<(u32, Value), ProviderError>>,
    },
    Subscribe {
        id: u64,
        specs: Vec<CTraderSubscription>,
        event_tx: mpsc::Sender<CTraderSpotEvent>,
    },
    Retarget {
        id: u64,
        specs: Vec<CTraderSubscription>,
    },
    Unsubscribe {
        id: u64,
    },
    Shutdown,
}

struct SessionHandle {
    cmd_tx: mpsc::Sender<WorkerCmd>,
    shutdown: Arc<AtomicBool>,
    tokens: Arc<Mutex<(String, String)>>,
    input_tokens: Mutex<(String, String)>,
}

impl SessionHandle {
    fn spawn(
        login: CTraderCredentials,
        connector: Connector,
        persist: Option<TokenPersist>,
    ) -> Arc<Self> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let input_pair = (login.access_token.clone(), login.refresh_token.clone());
        let tokens = Arc::new(Mutex::new(input_pair.clone()));

        let worker_shutdown = Arc::clone(&shutdown);
        let worker_tokens = Arc::clone(&tokens);
        let _ = std::thread::Builder::new()
            .name("ctrader-session".into())
            .spawn(move || {
                run_worker(
                    login,
                    connector,
                    persist,
                    cmd_rx,
                    worker_shutdown,
                    worker_tokens,
                );
            });

        Arc::new(Self {
            cmd_tx,
            shutdown,
            tokens,
            input_tokens: Mutex::new(input_pair),
        })
    }

    fn send(&self, cmd: WorkerCmd) -> Result<(), ProviderError> {
        if self.shutdown.load(Ordering::Acquire) {
            return Err(net_err("cTrader session shut down"));
        }
        self.cmd_tx
            .send(cmd)
            .map_err(|_| net_err("cTrader session worker closed"))
    }

    fn should_replace(&self, login: &CTraderCredentials) -> bool {
        if self.shutdown.load(Ordering::Acquire) {
            return true;
        }
        let caller_pair = (&login.access_token, &login.refresh_token);
        let initial = lock(&self.input_tokens);
        let current = lock(&self.tokens);
        (caller_pair.0 != &initial.0 && caller_pair.0 != &current.0)
            || (caller_pair.1 != &initial.1 && caller_pair.1 != &current.1)
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::Shutdown);
    }
}

struct StreamSubscriber {
    specs: Vec<CTraderSubscription>,
    event_tx: mpsc::Sender<CTraderSpotEvent>,
}

impl StreamSubscriber {
    fn wants_symbol(&self, symbol_id: i64) -> bool {
        self.specs.iter().any(|spec| match spec {
            CTraderSubscription::Spots { symbol_id: id }
            | CTraderSubscription::Trendbars { symbol_id: id, .. } => *id == symbol_id,
        })
    }
}

struct InFlightRpc {
    payload_type: u32,
    payload: Value,
    reply: mpsc::Sender<Result<(u32, Value), ProviderError>>,
    retried: bool,
}

fn run_worker(
    mut login: CTraderCredentials,
    connector: Connector,
    persist: Option<TokenPersist>,
    cmd_rx: mpsc::Receiver<WorkerCmd>,
    shutdown: Arc<AtomicBool>,
    shared_tokens: Arc<Mutex<(String, String)>>,
) {
    let mut subscribers: HashMap<u64, StreamSubscriber> = HashMap::new();
    let mut queued_rpcs: Vec<InFlightRpc> = Vec::new();
    let mut backoff = ws::Backoff::new();
    let mut seq = 1u64;

    while !shutdown.load(Ordering::Acquire) {
        // When idle without active subscribers or pending RPCs, block waiting for work.
        if subscribers.is_empty() && queued_rpcs.is_empty() {
            match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(cmd) => {
                    if !apply_idle_cmd(cmd, &mut subscribers, &mut queued_rpcs) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        while let Ok(cmd) = cmd_rx.try_recv() {
            if !apply_idle_cmd(cmd, &mut subscribers, &mut queued_rpcs) {
                return;
            }
        }
        prune_closed_subscribers(&mut subscribers);
        if subscribers.is_empty() && queued_rpcs.is_empty() {
            continue;
        }

        let token_hook = |updated: &CTraderCredentials| {
            *lock(&shared_tokens) = (updated.access_token.clone(), updated.refresh_token.clone());
            if let Some(p) = &persist {
                p(updated);
            }
        };

        let connected = match (connector)(login.environment) {
            Ok((mut socket, route)) => {
                match handshake(&mut socket, &mut login, &mut seq, Some(&token_hook)) {
                    Ok(account_id) => Ok((socket, route, account_id)),
                    Err(err) => {
                        let _ = socket.close(None);
                        Err(err)
                    }
                }
            }
            Err(err) => Err(err),
        };

        let (mut socket, route, account_id) = match connected {
            Ok(parts) => parts,
            Err(err) => {
                fail_rpcs(&mut queued_rpcs, &err);
                if subscribers.is_empty() {
                    continue;
                }
                backoff.wait(&shutdown);
                continue;
            }
        };

        backoff.reset();
        let mut sent_spots: HashSet<i64> = HashSet::new();
        let mut sent_trendbars: HashSet<(i64, &'static str)> = HashSet::new();
        let mut pending: HashMap<String, InFlightRpc> = HashMap::new();
        let mut last_sent = Instant::now();
        let mut last_received = Instant::now();

        if let Err(err) = sync_subscriptions(
            &mut socket,
            account_id,
            &subscribers,
            &mut sent_spots,
            &mut sent_trendbars,
            &mut seq,
            &mut last_sent,
        ) {
            fail_rpcs(&mut queued_rpcs, &err);
            let _ = socket.close(None);
            continue;
        }

        for rpc in queued_rpcs.drain(..) {
            if let Err(err) = send_rpc(
                &mut socket,
                account_id,
                &login,
                rpc,
                &mut pending,
                &mut seq,
                &mut last_sent,
            ) {
                fail_pending_with(&mut pending, &err);
                break;
            }
        }

        loop {
            if shutdown.load(Ordering::Acquire) {
                let _ = socket.close(None);
                return;
            }
            if !route.is_current() {
                let err = net_err("proxy route changed");
                fail_pending_with(&mut pending, &err);
                break;
            }

            let mut exit_worker = false;
            let mut sub_dirty = false;
            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    WorkerCmd::Rpc {
                        payload_type,
                        payload,
                        reply,
                    } => {
                        let rpc = InFlightRpc {
                            payload_type,
                            payload,
                            reply,
                            retried: false,
                        };
                        if let Err(err) = send_rpc(
                            &mut socket,
                            account_id,
                            &login,
                            rpc,
                            &mut pending,
                            &mut seq,
                            &mut last_sent,
                        ) {
                            fail_pending_with(&mut pending, &err);
                            sub_dirty = false;
                            break;
                        }
                    }
                    WorkerCmd::Subscribe {
                        id,
                        specs,
                        event_tx,
                    } => {
                        subscribers.insert(id, StreamSubscriber { specs, event_tx });
                        sub_dirty = true;
                    }
                    WorkerCmd::Retarget { id, specs } => {
                        if let Some(sub) = subscribers.get_mut(&id) {
                            sub.specs = specs;
                            sub_dirty = true;
                        }
                    }
                    WorkerCmd::Unsubscribe { id } => {
                        if subscribers.remove(&id).is_some() {
                            sub_dirty = true;
                        }
                    }
                    WorkerCmd::Shutdown => {
                        exit_worker = true;
                        break;
                    }
                }
            }
            if exit_worker {
                let _ = socket.close(None);
                return;
            }
            if sub_dirty {
                prune_closed_subscribers(&mut subscribers);
                if let Err(err) = sync_subscriptions(
                    &mut socket,
                    account_id,
                    &subscribers,
                    &mut sent_spots,
                    &mut sent_trendbars,
                    &mut seq,
                    &mut last_sent,
                ) {
                    fail_pending_with(&mut pending, &err);
                    break;
                }
            }

            if last_sent.elapsed() >= HEARTBEAT_INTERVAL {
                let id = next_msg_id(&mut seq);
                if send_envelope(&mut socket, &id, payload_type::HEARTBEAT_EVENT, json!({}))
                    .is_err()
                {
                    let err = net_err("heartbeat write failed");
                    fail_pending_with(&mut pending, &err);
                    break;
                }
                last_sent = Instant::now();
            }

            match socket.read() {
                Ok(Message::Text(text)) => {
                    last_received = Instant::now();
                    let Some((msg_id, res_type, payload)) = decode_envelope(text.as_str()) else {
                        continue;
                    };
                    if let Some(id) = msg_id
                        && let Some(mut inflight) = pending.remove(&id)
                    {
                        if is_error_payload(res_type)
                            && classify_error_payload(Asked::Markets, &payload).kind
                                == ErrorKind::Unauthorized
                            && !inflight.retried
                            && !login.refresh_token.trim().is_empty()
                            && refresh_and_reauth_account(
                                &mut socket,
                                &mut login,
                                account_id,
                                &mut seq,
                                Some(&token_hook),
                            )
                            .is_ok()
                        {
                            inflight.retried = true;
                            if send_rpc(
                                &mut socket,
                                account_id,
                                &login,
                                inflight,
                                &mut pending,
                                &mut seq,
                                &mut last_sent,
                            )
                            .is_err()
                            {
                                break;
                            }
                            continue;
                        }
                        let _ = inflight.reply.send(Ok((res_type, payload)));
                        continue;
                    }

                    if res_type == payload_type::SPOT_EVENT {
                        if let Some(event) = parse_spot_event(&payload)
                            && dispatch_spot_event(&mut subscribers, &event)
                        {
                            let _ = sync_subscriptions(
                                &mut socket,
                                account_id,
                                &subscribers,
                                &mut sent_spots,
                                &mut sent_trendbars,
                                &mut seq,
                                &mut last_sent,
                            );
                        }
                    } else if res_type == payload_type::ACCOUNT_DISCONNECT_EVENT {
                        let err = net_err("cTrader account disconnected");
                        fail_pending_with(&mut pending, &err);
                        break;
                    }
                }
                Ok(Message::Ping(data)) => {
                    last_received = Instant::now();
                    let _ = socket.send(Message::Pong(data));
                }
                Ok(Message::Pong(_)) => {
                    last_received = Instant::now();
                }
                Ok(Message::Binary(_) | Message::Frame(_)) => {
                    last_received = Instant::now();
                }
                Ok(Message::Close(_)) => {
                    let err = net_err("cTrader socket closed");
                    fail_pending_with(&mut pending, &err);
                    break;
                }
                Err(tungstenite::Error::Io(err))
                    if matches!(
                        err.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    if last_received.elapsed() >= SILENCE_TIMEOUT {
                        let err = net_err("cTrader socket silence timeout");
                        fail_pending_with(&mut pending, &err);
                        break;
                    }
                }
                Err(err) => {
                    let err = net_err(err.to_string());
                    fail_pending_with(&mut pending, &err);
                    break;
                }
            }
        }

        let _ = socket.close(None);
        if !subscribers.is_empty() {
            backoff.wait(&shutdown);
        }
    }
}

fn apply_idle_cmd(
    cmd: WorkerCmd,
    subscribers: &mut HashMap<u64, StreamSubscriber>,
    queued_rpcs: &mut Vec<InFlightRpc>,
) -> bool {
    match cmd {
        WorkerCmd::Rpc {
            payload_type,
            payload,
            reply,
        } => queued_rpcs.push(InFlightRpc {
            payload_type,
            payload,
            reply,
            retried: false,
        }),
        WorkerCmd::Subscribe {
            id,
            specs,
            event_tx,
        } => {
            subscribers.insert(id, StreamSubscriber { specs, event_tx });
        }
        WorkerCmd::Retarget { id, specs } => {
            if let Some(sub) = subscribers.get_mut(&id) {
                sub.specs = specs;
            }
        }
        WorkerCmd::Unsubscribe { id } => {
            subscribers.remove(&id);
        }
        WorkerCmd::Shutdown => return false,
    }
    true
}

fn prune_closed_subscribers(subscribers: &mut HashMap<u64, StreamSubscriber>) {
    // Dropped `Receiver`s surface cleanly during send; no separate probe needed here.
    let _ = subscribers;
}

fn dispatch_spot_event(
    subscribers: &mut HashMap<u64, StreamSubscriber>,
    event: &CTraderSpotEvent,
) -> bool {
    let mut dropped = Vec::new();
    for (&id, sub) in subscribers.iter() {
        if sub.wants_symbol(event.symbol_id) && sub.event_tx.send(event.clone()).is_err() {
            dropped.push(id);
        }
    }
    let any_dropped = !dropped.is_empty();
    for id in dropped {
        subscribers.remove(&id);
    }
    any_dropped
}

fn fail_rpcs(rpcs: &mut Vec<InFlightRpc>, err: &ProviderError) {
    for rpc in rpcs.drain(..) {
        let _ = rpc.reply.send(Err(err.clone()));
    }
}

fn fail_pending_with(pending: &mut HashMap<String, InFlightRpc>, err: &ProviderError) {
    for (_, rpc) in pending.drain() {
        let _ = rpc.reply.send(Err(err.clone()));
    }
}

fn send_rpc(
    socket: &mut CTraderSocket,
    account_id: u64,
    login: &CTraderCredentials,
    rpc: InFlightRpc,
    pending: &mut HashMap<String, InFlightRpc>,
    seq: &mut u64,
    last_sent: &mut Instant,
) -> Result<(), ProviderError> {
    let mut payload = rpc.payload.clone();
    if let Some(obj) = payload.as_object_mut() {
        if rpc.payload_type == payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ {
            obj.insert("accessToken".into(), json!(login.access_token));
        } else if obj.contains_key("ctidTraderAccountId") {
            obj.insert("ctidTraderAccountId".into(), json!(account_id));
        }
    }
    let msg_id = next_msg_id(seq);
    send_envelope(socket, &msg_id, rpc.payload_type, payload)?;
    *last_sent = Instant::now();
    pending.insert(msg_id, rpc);
    Ok(())
}

fn sync_subscriptions(
    socket: &mut CTraderSocket,
    account_id: u64,
    subscribers: &HashMap<u64, StreamSubscriber>,
    sent_spots: &mut HashSet<i64>,
    sent_trendbars: &mut HashSet<(i64, &'static str)>,
    seq: &mut u64,
    last_sent: &mut Instant,
) -> Result<(), ProviderError> {
    let mut want_spots = HashSet::new();
    let mut want_trendbars = HashSet::new();
    for sub in subscribers.values() {
        for spec in &sub.specs {
            match spec {
                CTraderSubscription::Spots { symbol_id } => {
                    want_spots.insert(*symbol_id);
                }
                CTraderSubscription::Trendbars { symbol_id, period } => {
                    want_spots.insert(*symbol_id);
                    want_trendbars.insert((*symbol_id, *period));
                }
            }
        }
    }

    // Spotware requires spots to be subscribed before live trendbars, and trendbars to be
    // unsubscribed before unsubscribing their underlying spot stream.
    let drop_tb: Vec<_> = sent_trendbars
        .difference(&want_trendbars)
        .copied()
        .collect();
    for (symbol_id, period) in drop_tb {
        let msg_id = next_msg_id(seq);
        send_envelope(
            socket,
            &msg_id,
            payload_type::UNSUBSCRIBE_LIVE_TRENDBAR_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "symbolId": symbol_id,
                "period": period,
            }),
        )?;
        *last_sent = Instant::now();
        sent_trendbars.remove(&(symbol_id, period));
    }

    let drop_spots: Vec<_> = sent_spots.difference(&want_spots).copied().collect();
    if !drop_spots.is_empty() {
        let msg_id = next_msg_id(seq);
        send_envelope(
            socket,
            &msg_id,
            payload_type::UNSUBSCRIBE_SPOTS_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "symbolId": drop_spots,
            }),
        )?;
        *last_sent = Instant::now();
        for id in drop_spots {
            sent_spots.remove(&id);
        }
    }

    let add_spots: Vec<_> = want_spots.difference(sent_spots).copied().collect();
    if !add_spots.is_empty() {
        let msg_id = next_msg_id(seq);
        send_envelope(
            socket,
            &msg_id,
            payload_type::SUBSCRIBE_SPOTS_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "symbolId": add_spots,
                "subscribeToSpotTimestamp": true,
            }),
        )?;
        *last_sent = Instant::now();
        for id in add_spots {
            sent_spots.insert(id);
        }
    }

    let add_tb: Vec<_> = want_trendbars.difference(sent_trendbars).copied().collect();
    for (symbol_id, period) in add_tb {
        let msg_id = next_msg_id(seq);
        send_envelope(
            socket,
            &msg_id,
            payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "symbolId": symbol_id,
                "period": period,
            }),
        )?;
        *last_sent = Instant::now();
        sent_trendbars.insert((symbol_id, period));
    }

    Ok(())
}

fn handshake(
    socket: &mut CTraderSocket,
    login: &mut CTraderCredentials,
    seq: &mut u64,
    on_refresh: Option<&dyn Fn(&CTraderCredentials)>,
) -> Result<u64, ProviderError> {
    let (res_type, payload) = roundtrip_on_socket(
        socket,
        seq,
        payload_type::APPLICATION_AUTH_REQ,
        json!({
            "clientId": login.client_id,
            "clientSecret": login.client_secret,
        }),
    )?;
    if is_error_payload(res_type) {
        return Err(classify_error_payload(Asked::List, &payload));
    }

    let mut refreshed = false;
    if login.access_token.trim().is_empty() && !login.refresh_token.trim().is_empty() {
        refresh_tokens_on_socket(socket, login, seq, on_refresh)?;
        refreshed = true;
    }

    let (res_type, payload) = roundtrip_on_socket(
        socket,
        seq,
        payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
        json!({ "accessToken": login.access_token }),
    )?;
    let accounts_payload = if is_error_payload(res_type)
        && classify_error_payload(Asked::List, &payload).kind == ErrorKind::Unauthorized
        && !refreshed
        && !login.refresh_token.trim().is_empty()
    {
        refresh_tokens_on_socket(socket, login, seq, on_refresh)?;
        refreshed = true;
        let (retry_type, retry_payload) = roundtrip_on_socket(
            socket,
            seq,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            json!({ "accessToken": login.access_token }),
        )?;
        if is_error_payload(retry_type) {
            return Err(classify_error_payload(Asked::List, &retry_payload));
        }
        retry_payload
    } else if is_error_payload(res_type) {
        return Err(classify_error_payload(Asked::List, &payload));
    } else {
        payload
    };

    let account_id = resolve_account_id(login, &accounts_payload)?;

    let (res_type, payload) = roundtrip_on_socket(
        socket,
        seq,
        payload_type::ACCOUNT_AUTH_REQ,
        json!({
            "ctidTraderAccountId": account_id,
            "accessToken": login.access_token,
        }),
    )?;
    if is_error_payload(res_type)
        && classify_error_payload(Asked::List, &payload).kind == ErrorKind::Unauthorized
        && !refreshed
        && !login.refresh_token.trim().is_empty()
    {
        refresh_tokens_on_socket(socket, login, seq, on_refresh)?;
        let (retry_type, retry_payload) = roundtrip_on_socket(
            socket,
            seq,
            payload_type::ACCOUNT_AUTH_REQ,
            json!({
                "ctidTraderAccountId": account_id,
                "accessToken": login.access_token,
            }),
        )?;
        if is_error_payload(retry_type) {
            return Err(classify_error_payload(Asked::List, &retry_payload));
        }
    } else if is_error_payload(res_type) {
        return Err(classify_error_payload(Asked::List, &payload));
    }

    Ok(account_id)
}

fn refresh_and_reauth_account(
    socket: &mut CTraderSocket,
    login: &mut CTraderCredentials,
    account_id: u64,
    seq: &mut u64,
    on_refresh: Option<&dyn Fn(&CTraderCredentials)>,
) -> Result<(), ProviderError> {
    refresh_tokens_on_socket(socket, login, seq, on_refresh)?;
    let (res_type, payload) = roundtrip_on_socket(
        socket,
        seq,
        payload_type::ACCOUNT_AUTH_REQ,
        json!({
            "ctidTraderAccountId": account_id,
            "accessToken": login.access_token,
        }),
    )?;
    if is_error_payload(res_type) {
        return Err(classify_error_payload(Asked::List, &payload));
    }
    Ok(())
}

fn refresh_tokens_on_socket(
    socket: &mut CTraderSocket,
    login: &mut CTraderCredentials,
    seq: &mut u64,
    on_refresh: Option<&dyn Fn(&CTraderCredentials)>,
) -> Result<(), ProviderError> {
    let (res_type, payload) = roundtrip_on_socket(
        socket,
        seq,
        payload_type::REFRESH_TOKEN_REQ,
        json!({ "refreshToken": login.refresh_token }),
    )?;
    if is_error_payload(res_type) {
        return Err(classify_error_payload(Asked::List, &payload));
    }
    let next_access = payload
        .get("accessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::CTrader, "missing accessToken in refresh reply")
        })?;
    login.access_token = next_access.to_owned();
    if let Some(next_refresh) = payload
        .get("refreshToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        login.refresh_token = next_refresh.to_owned();
    }
    if let Some(cb) = on_refresh {
        cb(login);
    }
    Ok(())
}

fn roundtrip_on_socket(
    socket: &mut CTraderSocket,
    seq: &mut u64,
    req_type: u32,
    payload: Value,
) -> Result<(u32, Value), ProviderError> {
    let msg_id = next_msg_id(seq);
    send_envelope(socket, &msg_id, req_type, payload)?;
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    while Instant::now() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let Some((reply_id, res_type, res_payload)) = decode_envelope(text.as_str()) else {
                    continue;
                };
                if reply_id.as_deref() == Some(msg_id.as_str()) {
                    return Ok((res_type, res_payload));
                }
            }
            Ok(Message::Ping(data)) => {
                let _ = socket.send(Message::Pong(data));
            }
            Ok(Message::Pong(_) | Message::Binary(_) | Message::Frame(_)) => {}
            Ok(Message::Close(_)) => {
                return Err(net_err("cTrader closed socket during handshake"));
            }
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(err) => {
                return Err(net_err(err.to_string()));
            }
        }
    }
    Err(net_err("cTrader handshake timed out"))
}

fn send_envelope(
    socket: &mut CTraderSocket,
    msg_id: &str,
    req_type: u32,
    payload: Value,
) -> Result<(), ProviderError> {
    let text = json!({
        "clientMsgId": msg_id,
        "payloadType": req_type,
        "payload": payload,
    })
    .to_string();
    socket
        .send(Message::Text(text.into()))
        .map_err(|err| net_err(err.to_string()))
}

fn decode_envelope(text: &str) -> Option<(Option<String>, u32, Value)> {
    let value: Value = serde_json::from_str(text).ok()?;
    let res_type = value.get("payloadType").and_then(json_u64)? as u32;
    let msg_id = value
        .get("clientMsgId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let payload = value.get("payload").cloned().unwrap_or_else(|| json!({}));
    Some((msg_id, res_type, payload))
}

fn next_msg_id(seq: &mut u64) -> String {
    let id = *seq;
    *seq = seq.wrapping_add(1);
    format!("dv-{id}")
}
