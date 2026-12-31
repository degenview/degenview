//! What the app's local servers (MCP and the push API) share: accepting connections with bounds
//! on what a client may send before a request exists, and token buckets.
//!
//! Connections are accepted here rather than by `axum::serve`, which offers no such bounds:
//! [`serve_with`] caps the number of headers, their size, the time a client may take to send them,
//! and the number of open connections.

mod bucket;

pub use bucket::{TokenBucket, retry_after_secs};

use crate::model::mcp::Peer;
use axum::Router;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Whether a server lets go of its port when stopped. `stop_one` starts one, stops it and says
/// whether the port it had could be bound again; it is asked ten times, and half must succeed.
///
/// A port can be taken although the server closed it: the system gave it to another program, or a
/// child process another test is starting holds a copy of the socket until it runs its own program
/// (with processes started without pause, one try in seven). A server that keeps its port has it
/// taken every time, and one that does not wait for it to close nearly every time.
#[cfg(test)]
pub fn port_is_freed(mut stop_one: impl FnMut() -> bool) -> bool {
    (0..10).filter(|_| stop_one()).count() >= 5
}

/// Where a request came from, put in its extensions by [`serve_with`] for the bearer check. The
/// TCP peer (and whether that is this machine), not anything the request says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerAddr(pub Peer);

/// Headers a request may carry. Real clients send under a dozen.
pub const MAX_HEADERS: usize = 64;
/// Bytes of request line and headers together; a larger request is answered 431.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Bytes hyper may buffer while reading a request's head. Above [`MAX_HEADER_BYTES`] so that
/// limit is the one that answers, and the hard bound on a head that never ends.
const MAX_READ_BUFFER: usize = 32 * 1024;
/// How long a client may take to send a request's headers, which also bounds how long an idle
/// keep-alive connection is kept for.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections open at once. More are closed as they arrive. A client needs one or two.
pub const MAX_CONNECTIONS: usize = 128;
/// How long a client may take to finish the TLS handshake. It holds a connection slot meanwhile,
/// so without a bound a client that connects and says nothing would occupy one for good.
pub const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Limits [`serve`] puts on a connection. A struct so tests can shorten the timeout.
#[derive(Clone, Copy, Debug)]
pub struct ConnectionLimits {
    pub max_headers: usize,
    pub max_header_bytes: usize,
    pub header_read_timeout: Duration,
    pub max_connections: usize,
    pub tls_handshake_timeout: Duration,
}

impl Default for ConnectionLimits {
    fn default() -> Self {
        Self {
            max_headers: MAX_HEADERS,
            max_header_bytes: MAX_HEADER_BYTES,
            header_read_timeout: HEADER_READ_TIMEOUT,
            max_connections: MAX_CONNECTIONS,
            tls_handshake_timeout: TLS_HANDSHAKE_TIMEOUT,
        }
    }
}

/// Serves `app` on `listener` until `cancel` fires, then drops every open connection.
///
/// HTTP/1 only. Each connection is its own task holding one of `max_connections` permits; a
/// connection that arrives with none free is closed at once. Dropping this future (or cancelling)
/// stops accepting and ends every connection task.
#[cfg(test)]
pub async fn serve(
    listener: tokio::net::TcpListener,
    app: Router,
    limits: ConnectionLimits,
    cancel: CancellationToken,
) {
    serve_with(listener, app, limits, None, cancel).await;
}

/// [`serve`], with every connection wrapped in TLS first when `tls` is given. A client that does
/// not finish the handshake within `limits.tls_handshake_timeout` is dropped, and its slot freed.
pub async fn serve_with(
    listener: tokio::net::TcpListener,
    app: Router,
    limits: ConnectionLimits,
    tls: Option<tokio_rustls::TlsAcceptor>,
    cancel: CancellationToken,
) {
    let permits = Arc::new(tokio::sync::Semaphore::new(limits.max_connections));
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            () = cancel.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        // Reap finished connections so the set does not grow with every request.
        while connections.try_join_next().is_some() {}
        let stream = match accepted {
            Ok((stream, peer)) => {
                // Local when loopback or the very address the connection arrived on; if that
                // cannot be read, only loopback is.
                let peer = match stream.local_addr() {
                    Ok(own) => Peer::of_connection(peer.ip(), own.ip()),
                    Err(_) => Peer::from_ip(peer.ip()),
                };
                (stream, peer)
            }
            Err(_) => {
                // Out of descriptors or a connection reset before accept: not fatal. Back off
                // briefly so a persistent error does not spin.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let (stream, peer) = stream;
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let _ = stream.set_nodelay(true);
        let app = app.clone();
        let cancel = cancel.clone();
        let tls = tls.clone();
        connections.spawn(async move {
            let _permit = permit;
            match tls {
                None => serve_connection(stream, peer, app, limits, cancel).await,
                Some(acceptor) => {
                    let handshake =
                        tokio::time::timeout(limits.tls_handshake_timeout, acceptor.accept(stream));
                    let stream = tokio::select! {
                        () = cancel.cancelled() => return,
                        handshake = handshake => match handshake {
                            Ok(Ok(stream)) => stream,
                            // A failed or stalled handshake sends nothing back: not even an
                            // HTTP error, which a plain-text client would otherwise get to read.
                            _ => return,
                        },
                    };
                    serve_connection(stream, peer, app, limits, cancel).await;
                }
            }
        });
    }
    connections.shutdown().await;
}

async fn serve_connection<S>(
    stream: S,
    peer: Peer,
    app: Router,
    limits: ConnectionLimits,
    cancel: CancellationToken,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use hyper_util::rt::{TokioIo, TokioTimer};
    use tower::Service;

    let service = hyper::service::service_fn(move |request: axum::http::Request<_>| {
        let mut request = request.map(axum::body::Body::new);
        // Set here, over anything a client could have put in the request's extensions (it cannot:
        // they are not part of HTTP), so the bearer check reads the real socket peer.
        request.extensions_mut().insert(PeerAddr(peer));
        app.clone().call(request)
    });
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(limits.header_read_timeout)
        .max_headers(limits.max_headers)
        .max_header_size(limits.max_header_bytes)
        .max_buf_size(MAX_READ_BUFFER);
    let connection = builder.serve_connection(TokioIo::new(stream), service);
    tokio::select! {
        _ = connection => {}
        () = cancel.cancelled() => {}
    }
}
