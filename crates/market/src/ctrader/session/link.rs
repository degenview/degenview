//! The thread that talks: connects when there is something to do, keeps the connection alive,
//! sends requests, hands out answers and prices, and connects again when it is lost.

use super::handshake;
use super::subscriptions::{Subscribed, Subscription};
use super::{Command, Latest, Rejection, Shared, Spot, network};
use crate::ctrader::wire::{
    Message, canonical_period, classify_error_payload, envelope, is_error_payload, json_i64,
    json_u64, open_envelope, payload_type,
};
use crate::error::{Asked, ErrorKind};
use crate::ports::credentials::Credentials;
use crate::ports::socket::{Sockets, TextSocket};
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// cTrader asks for a heartbeat this often.
const HEARTBEAT: Duration = Duration::from_secs(10);
/// The server sends heartbeats of its own; this long without anything is a dead connection.
const SILENCE: Duration = Duration::from_secs(45);
const ANSWER: Duration = Duration::from_secs(20);
/// A connection nobody follows or asks anything of is closed after this.
const IDLE: Duration = Duration::from_secs(60);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);
/// Historical requests cTrader takes a second on one connection.
const HISTORY_PER_SECOND: usize = 5;

struct Call {
    request: Option<(u32, Value)>,
    reply: mpsc::Sender<Result<Value, Rejection>>,
    /// Set once the call has been put back for a new connection.
    retried: bool,
}

impl Call {
    fn answer(self, answer: Result<Value, Rejection>) {
        // A caller that gave up is not waiting any more.
        let _ = self.reply.send(answer);
    }
}

struct Watcher {
    wanted: Vec<Subscription>,
    events: mpsc::Sender<Spot>,
    /// Not yet given the prices already known of what it follows.
    is_new: bool,
}

/// Why a connection stopped being served.
enum End {
    Closed,
    Idle,
    Lost(String),
}

struct Open {
    socket: Box<dyn TextSocket>,
    account: u64,
    sent: u64,
    pending: HashMap<String, (Call, Instant)>,
    subscribed: Subscribed,
    last_sent: Instant,
    last_received: Instant,
}

impl Open {
    fn send(&mut self, payload_type: u32, payload: &Value) -> Result<String, String> {
        self.sent += 1;
        let id = format!("dv-{}", self.sent);
        self.socket.send(&envelope(&id, payload_type, payload))?;
        self.last_sent = Instant::now();
        Ok(id)
    }
}

pub(super) struct Link {
    login: CTraderCredentials,
    sockets: Arc<dyn Sockets>,
    credentials: Arc<dyn Credentials>,
    shared: Arc<Shared>,
    commands: mpsc::Receiver<Command>,
    watchers: HashMap<u64, Watcher>,
    waiting: VecDeque<Call>,
    /// When the historical requests of the last second went.
    history: VecDeque<Instant>,
    changed: bool,
}

impl Link {
    pub fn new(
        login: CTraderCredentials,
        sockets: Arc<dyn Sockets>,
        credentials: Arc<dyn Credentials>,
        shared: Arc<Shared>,
        commands: mpsc::Receiver<Command>,
    ) -> Self {
        Self {
            login,
            sockets,
            credentials,
            shared,
            commands,
            watchers: HashMap::new(),
            waiting: VecDeque::new(),
            history: VecDeque::new(),
            changed: false,
        }
    }

    fn closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    pub fn run(mut self) {
        let mut retry = FIRST_RETRY;
        // No connection is attempted before this.
        let mut hold: Option<Instant> = None;
        // Why the last attempt failed: what is asked while holding is answered with it.
        let mut failure: Option<Rejection> = None;
        loop {
            if !self.drain() {
                return;
            }
            if let Some(rejection) = &failure {
                while let Some(call) = self.waiting.pop_front() {
                    call.answer(Err(rejection.clone()));
                }
            }
            let left = hold.map_or(Duration::ZERO, |until| {
                until.saturating_duration_since(Instant::now())
            });
            if !left.is_zero() {
                if !self.wait(Some(left)) {
                    return;
                }
                continue;
            }
            failure = None;
            if self.watchers.is_empty() && self.waiting.is_empty() {
                if !self.wait(None) {
                    return;
                }
                continue;
            }
            match self.connect() {
                Ok(mut open) => {
                    let since = Instant::now();
                    let end = self.serve(&mut open);
                    *lock(&self.shared.latest) = Latest::default();
                    match end {
                        End::Closed => return,
                        End::Idle => {}
                        End::Lost(reason) => {
                            self.put_back(open.pending, &reason);
                            // A connection dropped as soon as it is made is not hammered.
                            if since.elapsed() >= LAST_RETRY {
                                retry = FIRST_RETRY;
                            }
                            hold = Some(Instant::now() + retry);
                            retry = (retry * 2).min(LAST_RETRY);
                        }
                    }
                }
                Err(rejection) => {
                    failure = Some(rejection);
                    hold = Some(Instant::now() + retry);
                    retry = (retry * 2).min(LAST_RETRY);
                }
            }
        }
    }

    /// Blocks for the next command, at most `most`; `false` ends the thread.
    fn wait(&mut self, most: Option<Duration>) -> bool {
        let command = match most {
            Some(most) => match self.commands.recv_timeout(most) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            },
            None => match self.commands.recv() {
                Ok(command) => Some(command),
                Err(_) => return false,
            },
        };
        if let Some(command) = command {
            self.take(command);
        }
        !self.closed()
    }

    /// Takes the commands that have arrived; `false` ends the thread.
    fn drain(&mut self) -> bool {
        loop {
            match self.commands.try_recv() {
                Ok(command) => self.take(command),
                Err(mpsc::TryRecvError::Empty) => return !self.closed(),
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }

    fn take(&mut self, command: Command) {
        match command {
            Command::Call { request, reply } => self.waiting.push_back(Call {
                request,
                reply,
                retried: false,
            }),
            Command::Follow { id, wanted, events } => {
                self.watchers.insert(
                    id,
                    Watcher {
                        wanted,
                        events,
                        is_new: true,
                    },
                );
                self.changed = true;
            }
            Command::Unfollow { id } => {
                self.changed |= self.watchers.remove(&id).is_some();
            }
        }
    }

    fn connect(&mut self) -> Result<Open, Rejection> {
        let shared = &self.shared;
        let credentials = &self.credentials;
        let (socket, account) = handshake::open(
            self.sockets.as_ref(),
            &mut self.login,
            &mut |used, renewed| {
                // Known before it is saved, so a caller reading the new pair keeps this session.
                lock(&shared.tokens)
                    .push((renewed.access_token.clone(), renewed.refresh_token.clone()));
                credentials.renew_ctrader(used, renewed);
            },
        )?;
        *lock(&shared.account) = Some(account);
        self.changed = true;
        Ok(Open {
            socket,
            account,
            sent: 0,
            pending: HashMap::new(),
            subscribed: Subscribed::default(),
            last_sent: Instant::now(),
            last_received: Instant::now(),
        })
    }

    /// Requests that were in flight go on the next connection, once: all of them only read.
    fn put_back(&mut self, pending: HashMap<String, (Call, Instant)>, reason: &str) {
        for (_, (mut call, _)) in pending {
            if call.retried {
                call.answer(Err(network(reason).into()));
            } else {
                call.retried = true;
                self.waiting.push_back(call);
            }
        }
    }

    fn serve(&mut self, open: &mut Open) -> End {
        let mut busy = Instant::now();
        loop {
            if !self.drain() {
                return End::Closed;
            }
            if let Err(reason) = self.write(open) {
                return End::Lost(reason);
            }
            if !self.watchers.is_empty() || !open.pending.is_empty() || !self.waiting.is_empty() {
                busy = Instant::now();
            } else if busy.elapsed() >= IDLE {
                return End::Idle;
            }
            match open.socket.receive() {
                Ok(Some(text)) => {
                    open.last_received = Instant::now();
                    if let Some(message) = open_envelope(&text)
                        && let Err(reason) = self.read(open, message)
                    {
                        return End::Lost(reason);
                    }
                }
                Ok(None) if open.last_received.elapsed() >= SILENCE => {
                    return End::Lost("the cTrader connection went silent".to_owned());
                }
                Ok(None) => {}
                Err(reason) => return End::Lost(reason),
            }
        }
    }

    /// Whatever is due to go out: subscriptions, requests, a heartbeat.
    fn write(&mut self, open: &mut Open) -> Result<(), String> {
        if self.changed {
            self.changed = false;
            let wanted = self
                .watchers
                .values()
                .flat_map(|watcher| watcher.wanted.iter().copied());
            for (payload_type, payload) in open.subscribed.change(open.account, wanted) {
                open.send(payload_type, &payload)?;
            }
            self.forget_unfollowed(&open.subscribed);
            self.greet();
        }

        let mut held = VecDeque::new();
        while let Some(call) = self.waiting.pop_front() {
            let Some((payload_type, mut payload)) = call.request.clone() else {
                call.answer(Ok(Value::Null));
                continue;
            };
            if payload_type == payload_type::GET_TRENDBARS_REQ && !self.history_has_room() {
                held.push_back(call);
                continue;
            }
            payload["ctidTraderAccountId"] = json!(open.account);
            match open.send(payload_type, &payload) {
                Ok(id) => {
                    open.pending.insert(id, (call, Instant::now() + ANSWER));
                }
                Err(reason) => {
                    held.push_back(call);
                    held.append(&mut self.waiting);
                    self.waiting = held;
                    return Err(reason);
                }
            }
        }
        self.waiting = held;

        let now = Instant::now();
        let late: Vec<String> = open
            .pending
            .iter()
            .filter(|(_, (_, deadline))| *deadline <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in late {
            if let Some((call, _)) = open.pending.remove(&id) {
                call.answer(Err(network("cTrader did not answer").into()));
            }
        }

        if open.last_sent.elapsed() >= HEARTBEAT {
            open.send(payload_type::HEARTBEAT_EVENT, &json!({}))?;
        }
        Ok(())
    }

    fn history_has_room(&mut self) -> bool {
        let now = Instant::now();
        while self
            .history
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= Duration::from_secs(1))
        {
            self.history.pop_front();
        }
        let room = self.history.len() < HISTORY_PER_SECOND;
        if room {
            self.history.push_back(now);
        }
        room
    }

    fn forget_unfollowed(&self, subscribed: &Subscribed) {
        let mut latest = lock(&self.shared.latest);
        latest
            .spots
            .retain(|symbol_id, _| subscribed.spots.contains(symbol_id));
        latest
            .bars
            .retain(|key, _| subscribed.trendbars.contains(key));
    }

    /// A watcher joining a symbol already subscribed gets its price now: cTrader sends one only
    /// on subscribing and on a change.
    fn greet(&mut self) {
        let latest = lock(&self.shared.latest);
        for watcher in self.watchers.values_mut().filter(|watcher| watcher.is_new) {
            watcher.is_new = false;
            for subscription in &watcher.wanted {
                if let Some(spot) = latest.spots.get(&subscription.symbol_id()) {
                    let _ = watcher.events.send(spot.clone());
                }
            }
        }
    }

    /// Handles one message; an error says the connection has to be made again.
    fn read(&mut self, open: &mut Open, message: Message) -> Result<(), String> {
        let refused = is_error_payload(message.payload_type)
            .then(|| classify_error_payload(Asked::Markets, &message.payload));
        // The access token expired or was withdrawn: connecting again renews it.
        let expired = refused
            .as_ref()
            .is_some_and(|error| error.kind == ErrorKind::Unauthorized);
        if let Some(id) = &message.id
            && let Some((call, deadline)) = open.pending.remove(id)
        {
            if expired && !call.retried {
                open.pending.insert(id.clone(), (call, deadline));
                return Err("cTrader no longer takes the access token".to_owned());
            }
            call.answer(match refused {
                Some(error) => Err(Rejection {
                    code: message
                        .payload
                        .get("errorCode")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    error,
                }),
                None => Ok(message.payload),
            });
            return Ok(());
        }
        match message.payload_type {
            payload_type::SPOT_EVENT => self.price(&message.payload),
            payload_type::ACCOUNTS_TOKEN_INVALIDATED_EVENT
            | payload_type::CLIENT_DISCONNECT_EVENT
            | payload_type::ACCOUNT_DISCONNECT_EVENT => {
                return Err("cTrader ended the account session".to_owned());
            }
            _ if expired => return Err("cTrader no longer takes the access token".to_owned()),
            _ => {}
        }
        Ok(())
    }

    fn price(&mut self, payload: &Value) {
        let Some(symbol_id) = payload.get("symbolId").and_then(json_i64) else {
            return;
        };
        let trendbars = payload
            .get("trendbar")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let spot = {
            let mut latest = lock(&self.shared.latest);
            let before = latest.spots.get(&symbol_id);
            let spot = Spot {
                symbol_id,
                bid: payload
                    .get("bid")
                    .and_then(json_u64)
                    .filter(|bid| *bid > 0)
                    .or_else(|| before.and_then(|spot| spot.bid)),
                timestamp_ms: payload
                    .get("timestamp")
                    .and_then(json_i64)
                    .or_else(|| before.and_then(|spot| spot.timestamp_ms)),
                trendbars,
            };
            for bar in &spot.trendbars {
                if let Some(period) = bar.get("period").and_then(canonical_period) {
                    latest
                        .bars
                        .insert((symbol_id, period), (bar.clone(), spot.bid));
                }
            }
            latest.spots.insert(
                symbol_id,
                Spot {
                    trendbars: Vec::new(),
                    ..spot.clone()
                },
            );
            spot
        };
        self.watchers.retain(|_, watcher| {
            let follows = watcher
                .wanted
                .iter()
                .any(|subscription| subscription.symbol_id() == symbol_id);
            !follows || watcher.events.send(spot.clone()).is_ok()
        });
    }
}
