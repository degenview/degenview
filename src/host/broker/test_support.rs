//! How the app's tests connect to the broker crate's mock exchange.
//!
//! The connection works on short intervals so tests are quick, but its two failure detectors do
//! not: `RuntimeConfig::fast` reads a 300 ms stall as the computer having slept, and
//! `StreamTiming::fast` reads 600 ms without data as a dead stream. A loaded machine stalls that
//! long, and the next order was then refused with "Not connected to the broker". The detectors are
//! the broker crate's to test; here they wait longer than any test does.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::Duration;

use degenview_brokers::coinbase::fake::CoinbaseExchange;
use degenview_brokers::{
    BrokerId, Credentials, Direct, Env, MemorySecretStore, Network, Route, RuntimeConfig,
    SecretStore, SecretStoreError, StreamTiming,
};
use degenview_market_core::lock::lock;

use crate::service::work_queue::JOB_DEADLINE;

/// Past every wait in a test, so a slow machine is never taken for a lost connection.
const LOST: Duration = Duration::from_secs(120);

/// The environment of a connection to `exchange`.
pub(crate) fn env(exchange: &CoinbaseExchange) -> Env {
    let mut stream = StreamTiming::fast();
    stream.max_silence = LOST;
    Env::default()
        .with_loopback_base_url(exchange.rest.url())
        .with_loopback_ws_url(exchange.stream.url.clone())
        .with_stream_timing(stream)
        .with_request_gap(Duration::from_millis(2))
}

/// The connection's own intervals, for `BrokerHost::new`.
pub(crate) fn runtime(config: RuntimeConfig) -> RuntimeConfig {
    let mut config = config.fast();
    config.wake_gap = LOST;
    config
}

/// Holds background work while a test draws frames, to show that no frame does that work or waits
/// for it. No clock is involved in the verdict, so a loaded machine cannot change it: the thread
/// that makes the gate is the interface thread and fails the test if it comes here, and frames
/// drawn while the gate is closed can only finish if they wait for nothing behind it.
pub(crate) struct Gate {
    interface: ThreadId,
    state: Mutex<GateState>,
    opened: Condvar,
}

#[derive(Default)]
struct GateState {
    open: bool,
    reached: bool,
    gave_up: bool,
}

impl Gate {
    pub(crate) fn closed() -> Arc<Self> {
        Arc::new(Self {
            interface: thread::current().id(),
            state: Mutex::default(),
            opened: Condvar::new(),
        })
    }

    /// Fails the test when the interface thread is the one doing `work`.
    fn keep_off_the_interface_thread(&self, work: &str) {
        assert_ne!(
            thread::current().id(),
            self.interface,
            "the interface thread {work}"
        );
    }

    /// Waits until the gate is open. A frame that waits for this work would never open it, so after
    /// [`JOB_DEADLINE`] the gate gives up, opens, and remembers that it had to.
    fn pass(&self, work: &str) {
        self.keep_off_the_interface_thread(work);
        let mut state = lock(&self.state);
        state.reached = true;
        let (mut state, wait) = self
            .opened
            .wait_timeout_while(state, JOB_DEADLINE, |state| !state.open)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if wait.timed_out() {
            state.gave_up = true;
            state.open = true;
            self.opened.notify_all();
        }
    }

    pub(crate) fn open(&self) {
        lock(&self.state).open = true;
        self.opened.notify_all();
    }

    /// Whether the work has got as far as the gate.
    pub(crate) fn reached(&self) -> bool {
        lock(&self.state).reached
    }

    /// Whether the gate had to open itself: something that should have gone on was waiting for it.
    pub(crate) fn gave_up(&self) -> bool {
        lock(&self.state).gave_up
    }
}

/// A network on which every request waits at a [`Gate`].
pub(crate) struct GatedNetwork(pub(crate) Arc<Gate>);

impl Network for GatedNetwork {
    fn route(&self, url: &str) -> Route {
        self.0.pass("sent a request to the broker");
        Direct.route(url)
    }

    fn dial(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> std::io::Result<std::net::TcpStream> {
        Direct.dial(host, port, timeout)
    }
}

/// A secret store whose saves wait at a [`Gate`] and which the interface thread may not call.
pub(crate) struct GatedSecrets {
    pub(crate) inner: MemorySecretStore,
    gate: Arc<Gate>,
}

impl GatedSecrets {
    pub(crate) fn new(gate: Arc<Gate>) -> Arc<Self> {
        Arc::new(Self {
            inner: MemorySecretStore::new(),
            gate,
        })
    }
}

impl SecretStore for GatedSecrets {
    fn load(
        &self,
        broker: BrokerId,
        profile: &str,
    ) -> Result<Option<Credentials>, SecretStoreError> {
        self.gate.keep_off_the_interface_thread("read a secret");
        self.inner.load(broker, profile)
    }

    fn save(
        &self,
        broker: BrokerId,
        profile: &str,
        credentials: &Credentials,
    ) -> Result<(), SecretStoreError> {
        self.gate.pass("saved a secret");
        self.inner.save(broker, profile, credentials)
    }

    fn delete(&self, broker: BrokerId, profile: &str) -> Result<(), SecretStoreError> {
        self.gate.keep_off_the_interface_thread("removed a secret");
        self.inner.delete(broker, profile)
    }

    fn is_configured(&self, broker: BrokerId, profile: &str) -> bool {
        self.gate
            .keep_off_the_interface_thread("asked whether a secret is saved");
        self.inner.is_configured(broker, profile)
    }
}
