//! The HTTP surface of the push API, on this computer only. What a request means is
//! [`degenview_data::push`]; here is who may ask, how much and how often.
//!
//! Nothing, not even a 404, is answered without a valid token. A request with an `Origin` is
//! refused (a web page has no business here), and so is one whose `Host` is not this server's own
//! address (a name pointed at this computer).

use super::backend::{Access, Backend, disabled};
use super::journal::Journal;
use super::token;
use crate::http_server::{ConnectionLimits, TokenBucket, retry_after_secs, serve_with};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use degenview_data::push::{self, ApiError, Context, MAX_BODY_BYTES, Outcome};
use degenview_market_core::lock::lock;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tower::limit::ConcurrencyLimitLayer;

/// Requests handled at once. With [`MAX_BODY_BYTES`] this bounds what senders make the app hold.
const MAX_CONCURRENT: usize = 8;
const DEADLINE: Duration = Duration::from_secs(30);
/// Requests one source may make at once, and per second after that. A sender with more to say
/// puts more observations in a request.
const SOURCE_BURST: u32 = 200;
const SOURCE_PER_SEC: f64 = 100.0;
/// Requests with a wrong token let through at once, and per second after that.
const FAILED_BURST: u32 = 20;
const FAILED_PER_SEC: f64 = 2.0;

struct Shared {
    backend: Arc<dyn Backend>,
    journal: Arc<Journal>,
    hosts: [String; 4],
    failed: Mutex<TokenBucket>,
    sources: Mutex<HashMap<String, TokenBucket>>,
    /// Held while a series is added, changed or removed, so that two such requests do not each
    /// start from what the other is about to replace.
    changing: Mutex<()>,
}

pub struct Server {
    port: u16,
    cancel: CancellationToken,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    /// Listens on `127.0.0.1:port` (0 picks a free port) until dropped. Binding happens here, so
    /// a port in use is reported to the caller.
    pub fn start(
        backend: Arc<dyn Backend>,
        journal: Arc<Journal>,
        port: u16,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(MAX_CONCURRENT)
            .build()?;
        let listener = {
            let _entered = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let shared = Arc::new(Shared {
            backend,
            journal,
            // MetaTrader 5 under Wine leaves the port out of `Host`. A bare loopback name is as
            // safe: a page rebound to this computer sends its own domain.
            hosts: [
                format!("127.0.0.1:{port}"),
                format!("localhost:{port}"),
                "127.0.0.1".to_owned(),
                "localhost".to_owned(),
            ],
            failed: Mutex::new(TokenBucket::new(FAILED_BURST, FAILED_PER_SEC)),
            sources: Mutex::default(),
            changing: Mutex::default(),
        });
        let app = Router::new()
            .fallback(answer)
            .with_state(shared)
            .layer(ConcurrencyLimitLayer::new(MAX_CONCURRENT));
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("push-api".to_owned())
            .spawn(move || {
                runtime.block_on(serve_with(
                    listener,
                    app,
                    ConnectionLimits::default(),
                    None,
                    stop,
                ));
                // Not waiting for a request still being carried out: it may be waiting for the
                // settings database, which whoever stops the server can be holding.
                runtime.shutdown_background();
            })?;
        Ok(Self {
            port,
            cancel,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Refused {
    error: ApiError,
    retry_after: Option<u64>,
}

impl From<ApiError> for Refused {
    fn from(error: ApiError) -> Self {
        Self {
            error,
            retry_after: None,
        }
    }
}

fn refused(status: u16, code: &'static str, message: &str) -> Refused {
    ApiError::new(status, code, message).into()
}

fn limited(wait: Duration) -> Refused {
    Refused {
        error: ApiError::new(429, "rate_limited", "too many requests; wait and try again"),
        retry_after: Some(retry_after_secs(wait)),
    }
}

fn reply(status: u16, body: &Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn answer(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let outcome = match tokio::time::timeout(DEADLINE, respond(shared, request)).await {
        Ok(outcome) => outcome,
        Err(_) => Err(refused(408, "timeout", "the request took too long")),
    };
    match outcome {
        Ok((status, body)) => reply(status, &body),
        Err(refusal) => {
            let mut response = reply(refusal.error.status, &refusal.error.body());
            if let Some(seconds) = refusal.retry_after {
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
            }
            response
        }
    }
}

/// The source whose token the request carries.
fn authorize(shared: &Shared, request: &Request) -> Result<Access, Refused> {
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    let found = given.and_then(|given| {
        let verifier = token::verifier(given);
        shared
            .backend
            .sources()
            .into_iter()
            .find(|source| token::matches(&verifier, &source.token_sha256))
    });
    match found {
        Some(source) => Ok(source),
        None => match lock(&shared.failed).take(Instant::now()) {
            Ok(()) => Err(refused(
                401,
                "unauthorized",
                "send the source's token as Authorization: Bearer",
            )),
            Err(wait) => Err(limited(wait)),
        },
    }
}

/// Whether the request names this server: in one `Host` header, and in the request line when
/// that carries an address too (which is then the one HTTP says counts).
fn addressed_here(own: &[String], request: &Request) -> bool {
    let is_own = |name: &str| own.iter().any(|own| own.eq_ignore_ascii_case(name));
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next().filter(|_| hosts.next().is_none());
    host.and_then(|host| host.to_str().ok()).is_some_and(is_own)
        && request
            .uri()
            .authority()
            .is_none_or(|target| is_own(target.as_str()))
}

async fn respond(shared: Arc<Shared>, request: Request) -> Result<(u16, Value), Refused> {
    if request.headers().contains_key(header::ORIGIN) {
        return Err(refused(
            403,
            "origin_refused",
            "requests from web pages are not accepted",
        ));
    }
    if !addressed_here(&shared.hosts, &request) {
        return Err(refused(403, "bad_host", "address the server as 127.0.0.1"));
    }
    let source = authorize(&shared, &request)?;
    if !source.enabled {
        return Err(disabled().into());
    }
    let taken = lock(&shared.sources)
        .entry(source.id.clone())
        .or_insert_with(|| TokenBucket::new(SOURCE_BURST, SOURCE_PER_SEC))
        .take(Instant::now());
    taken.map_err(limited)?;
    let outcome = dispatch(&shared, &source, request).await;
    match &outcome {
        Ok((_, _, written)) => shared.journal.accepted(&source.id, *written),
        Err(refusal) => shared.journal.refused(&source.id, &refusal.error),
    }
    outcome.map(|(status, body, _)| (status, body))
}

/// Reads the body and does what is asked: the status, the answer and how many observations were
/// taken.
async fn dispatch(
    shared: &Arc<Shared>,
    source: &Access,
    request: Request,
) -> Result<(u16, Value, u64), Refused> {
    let (parts, body) = request.into_parts();
    let sends = matches!(parts.method.as_str(), "POST" | "PUT");
    let json = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"));
    if sends && !json {
        return Err(refused(
            415,
            "unsupported_media_type",
            "send Content-Type: application/json",
        ));
    }
    let body = read(body).await?;
    let shared = shared.clone();
    let source = source.clone();
    tokio::task::spawn_blocking(move || {
        carry_out(
            &shared,
            &source,
            push::Request {
                method: parts.method.as_str(),
                path: parts.uri.path(),
                query: parts.uri.query().unwrap_or_default(),
                body: &body,
            },
        )
    })
    .await
    .map_err(|_| refused(500, "internal", "the request could not be handled"))?
}

async fn read(body: Body) -> Result<axum::body::Bytes, Refused> {
    // Fails on a body past the limit, and on one that breaks off.
    axum::body::to_bytes(body, MAX_BODY_BYTES)
        .await
        .map_err(|_| {
            refused(
                413,
                "too_large",
                "a request body holds at most 4 MiB and must arrive whole",
            )
        })
}

fn carry_out(
    shared: &Shared,
    source: &Access,
    request: push::Request<'_>,
) -> Result<(u16, Value, u64), Refused> {
    let changes_series = matches!(request.method, "PUT" | "DELETE");
    let _changing = changes_series.then(|| lock(&shared.changing));
    let observations = shared
        .backend
        .observations()
        .map_err(|error| refused(503, "store_unavailable", &error.to_string()))?;
    let mut outcome = None;
    // Nothing is removed from under the request while it reads and writes, and a change to the
    // source is not taken into use: what the token may do is asked here, not where it was first.
    shared.backend.undisturbed(&mut || {
        outcome = Some(source.still(shared.backend.sources()).and_then(|access| {
            let series = shared.backend.series();
            push::handle(
                request,
                &Context {
                    source: &access.id,
                    permissions: access.permissions,
                    series: &series,
                    store: observations.as_ref(),
                    now_ms: crate::clock::now_ms(),
                },
            )
        }));
    });
    let outcome =
        outcome.ok_or_else(|| refused(500, "internal", "the request could not be handled"))??;
    Ok(match outcome {
        Outcome::Reply(body) => (200, body, 0),
        Outcome::Wrote { body, .. } => {
            let accepted = body["accepted"].as_u64().unwrap_or(0);
            (200, body, accepted)
        }
        Outcome::Register { definition, new } => {
            let described = push::describe(&definition);
            shared.backend.register(source, *definition)?;
            (if new { 201 } else { 200 }, described, 0)
        }
        Outcome::Unregister(code) => {
            shared.backend.unregister(source, &code)?;
            let body = json!({ "symbol": format!("CUSTOM:{code}"), "removed": true });
            (200, body, 0)
        }
        Outcome::Status(symbols) => {
            let tally = shared.journal.tally(&source.id);
            let body = json!({ "symbols": symbols, "requests": tally.counts() });
            (200, body, 0)
        }
        Outcome::Diagnostics => (200, shared.journal.tally(&source.id).report(), 0),
    })
}
