//! A Model Context Protocol server.
//!
//! Disabled by default; when enabled it listens on `127.0.0.1` unless the user names a network
//! interface (`BindMode`), which is served over TLS only. Every request must carry a bearer token
//! issued in Settings. Tools never touch app state directly: they queue commands
//! through [`bridge`] and the app thread executes them.
//!
//! The app's two local servers, this one and the push API ([`crate::ingest`]), are the only places
//! with an async runtime: each owns a single thread running a current-thread tokio runtime. The
//! rest of the app stays on threads and channels.

pub mod alert;
pub mod audit;
pub mod backtests;
pub mod bridge;
pub mod calendar;
pub mod chart;
pub mod confirm;
pub mod data;
pub mod doji_tools;
pub mod fundamentals;
pub mod inapp;
pub mod indicator;
pub mod market;
pub mod paper;
pub mod pine;
pub mod portfolio;
pub mod replay;
pub mod session_stats;
pub mod snapshot;
pub mod state;
pub mod tool_proxy;
pub mod tools;
pub mod transport;
pub mod types;
mod zero;

#[cfg(test)]
mod tests;

use crate::i18n::tr;
use crate::mcp::bridge::BridgeClient;
use crate::mcp::state::{McpShared, McpStatus};
use crate::mcp::transport::tls::TlsIdentity;
use crate::model::mcp::BindMode;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::thread::JoinHandle;
use tokio_util::sync::CancellationToken;

/// How long [`McpServer::start`] waits for the server thread to own the listener.
const STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// A running listener. Dropping it (or [`McpServer::stop`]) closes the port immediately.
pub struct McpServer {
    shared: Arc<McpShared>,
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

/// Where the server listens and how it is reached.
#[derive(Debug, Clone)]
pub struct Listen {
    pub bind: BindMode,
    /// 0 picks a free port.
    pub port: u16,
    /// The certificate to present. Required for any bind other than loopback.
    pub tls: Option<TlsIdentity>,
}

impl Listen {
    #[cfg(test)]
    pub fn loopback(port: u16) -> Self {
        Self {
            bind: BindMode::Loopback,
            port,
            tls: None,
        }
    }

    /// Whether this configuration may be served at all. The address must be one the user could
    /// have chosen; anything reachable from another machine is refused without TLS, and with a
    /// certificate made for some other address: a bearer token must never cross a network in the
    /// clear, and a client pinning the certificate must be pinning the address it connects to.
    fn check(&self) -> Result<(), String> {
        // `BindMode::Interface` can be written down directly, so the address is judged again here,
        // at the one place that opens the socket: never every interface, never a multicast,
        // broadcast or scope-less link-local address, and loopback only as `Loopback`.
        if let BindMode::Interface(ip) = self.bind {
            match BindMode::interface(ip) {
                Ok(BindMode::Interface(_)) => {}
                Ok(BindMode::Loopback) => {
                    return Err(tr!(
                        "{ip} is this machine's own address: use loopback",
                        ip = ip
                    ));
                }
                Err(error) => return Err(error.message()),
            }
        }
        match (&self.bind, &self.tls) {
            (BindMode::Loopback, _) => Ok(()),
            (BindMode::Interface(_), None) => Err(
                tr!(
                    "Listening on a network interface needs a TLS certificate; refusing to serve bearer tokens over plain HTTP"
                )
                .into(),
            ),
            (BindMode::Interface(ip), Some(tls)) if tls.address() != *ip => Err(tr!(
                "The TLS certificate was made for {made_for}, not {ip}",
                made_for = tls.address(),
                ip = ip
            )),
            (BindMode::Interface(_), Some(_)) => Ok(()),
        }
    }
}

impl McpServer {
    /// Binds `127.0.0.1:port` (0 picks a free port) and serves until stopped. Tests only: the app
    /// goes through [`McpServer::start_listening`].
    #[cfg(test)]
    pub fn start(shared: Arc<McpShared>, bridge: BridgeClient, port: u16) -> Result<Self, String> {
        Self::start_listening(shared, bridge, Listen::loopback(port))
    }

    /// Binds as `listen` says and serves until stopped. Binding happens here so a port conflict
    /// is reported to the caller instead of lost on the thread. A configuration that
    /// [`Listen::check`] refuses never opens a socket.
    pub fn start_listening(
        shared: Arc<McpShared>,
        bridge: BridgeClient,
        listen: Listen,
    ) -> Result<Self, String> {
        shared.set_status(McpStatus::Starting);
        if let Err(message) = listen.check() {
            shared.set_status(McpStatus::Failed(message.clone()));
            return Err(message);
        }
        let acceptor = match &listen.tls {
            Some(identity) => match identity.server_config() {
                Ok(config) => Some(tokio_rustls::TlsAcceptor::from(config)),
                Err(message) => {
                    shared.set_status(McpStatus::Failed(message.clone()));
                    return Err(message);
                }
            },
            None => None,
        };
        let port = listen.port;
        let listener =
            TcpListener::bind(SocketAddr::new(listen.bind.address(), port)).map_err(|error| {
                let message = if error.kind() == std::io::ErrorKind::AddrInUse {
                    tr!("Port {port} is already in use", port = port)
                } else {
                    tr!(
                        "Could not listen on port {port}: {error}",
                        port = port,
                        error = error
                    )
                };
                shared.set_status(McpStatus::Failed(message.clone()));
                message
            })?;
        let fail = |message: String| {
            shared.set_status(McpStatus::Failed(message.clone()));
            message
        };
        let port = listener
            .local_addr()
            .map_err(|error| {
                fail(tr!(
                    "Could not read the listening address: {error}",
                    error = error
                ))
            })?
            .port();
        // After the bind: with port 0 the system has just chosen it.
        let serving = Serving {
            allowed_hosts: listen.bind.allowed_hosts(port),
            tls: acceptor,
        };
        listener.set_nonblocking(true).map_err(|error| {
            fail(tr!(
                "Could not configure the listener: {error}",
                error = error
            ))
        })?;

        let cancel = CancellationToken::new();
        // The server thread reports once the runtime owns the listener (or why it never will).
        // Until then the status stays `Starting`: it is never `Running` on the parent's say-so.
        let (ready, started) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        let thread = {
            let shared = shared.clone();
            let cancel = cancel.clone();
            std::thread::Builder::new()
                .name("mcp-server".into())
                .spawn(move || {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(
                            listener,
                            shared.clone(),
                            bridge,
                            port,
                            serving,
                            cancel.clone(),
                            ready,
                        );
                    }));
                    // A panic is a failure, not a silent end; stopping on purpose is not.
                    if outcome.is_err() && !cancel.is_cancelled() {
                        shared.set_status(McpStatus::Failed(
                            tr!("The MCP server stopped unexpectedly").into(),
                        ));
                    }
                })
                .map_err(|error| {
                    fail(tr!(
                        "Could not start the server thread: {error}",
                        error = error
                    ))
                })?
        };
        match started.recv_timeout(STARTUP_TIMEOUT) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                let _ = thread.join();
                return Err(fail(message));
            }
            Err(_) => {
                // Timed out, or the thread ended before it could answer.
                cancel.cancel();
                let _ = thread.join();
                return Err(fail(tr!("The MCP server did not start").into()));
            }
        }
        Ok(Self {
            shared,
            cancel,
            thread: Some(thread),
        })
    }

    /// Stops accepting and drops open connections at once, and invalidates every queued request
    /// so nothing still waiting can execute afterwards. A request the app already started has
    /// committed and keeps its real outcome.
    pub fn stop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.shared.set_status(McpStatus::Stopping);
        self.shared.bump_generation();
        // A backtest outliving the server would burn CPU for a client that can no longer ask.
        self.shared.backtests().cancel_all();
        self.cancel.cancel();
        let _ = thread.join();
        // Again, now nothing can start a job: one whose script was still compiling when the
        // first call ran would otherwise be left running.
        self.shared.backtests().cancel_all();
        self.shared.set_status(McpStatus::Disabled);
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the server thread needs beyond the socket.
struct Serving {
    /// The `Host` values a request may carry.
    allowed_hosts: Vec<String>,
    tls: Option<tokio_rustls::TlsAcceptor>,
}

fn run(
    listener: TcpListener,
    shared: Arc<McpShared>,
    bridge: BridgeClient,
    port: u16,
    serving: Serving,
    cancel: CancellationToken,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(tr!(
                "Could not start the runtime: {error}",
                error = error
            )));
            return;
        }
    };
    runtime.block_on(async {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(error) => {
                let _ = ready.send(Err(format!("Listener error: {error}")));
                return;
            }
        };
        let app = transport::router(
            shared.clone(),
            bridge,
            serving.allowed_hosts,
            cancel.clone(),
        );
        // The runtime owns the listener and the app is built: this is the moment the server is
        // running. Set before answering, so a later failure cannot be overwritten by the caller.
        shared.set_status(McpStatus::Running { port });
        let _ = ready.send(Ok(()));
        transport::serve_with(
            listener,
            app,
            transport::ConnectionLimits::default(),
            serving.tls,
            cancel.clone(),
        )
        .await;
        if !cancel.is_cancelled() {
            shared.set_status(McpStatus::Failed(tr!("Server stopped").into()));
        }
    });
    // Do not wait on anything still parked in a connection: the port is already closed.
    runtime.shutdown_background();
}
