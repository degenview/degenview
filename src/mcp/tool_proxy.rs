//! A private door for the user's own Claude Code to Doji's tools.
//!
//! Claude Code reaches tools over MCP and takes its server as an HTTP address. Doji's tools are not a
//! server the user turned on (Settings ▸ MCP is theirs: its port, credentials, permissions and
//! seal are not touched here); they are a [`ToolHost`], the same one the API backend calls. This
//! serves that host on a loopback port of its own for the length of one chat, behind a token made
//! for it that lives in memory and in the environment of the one process that gets it.
//!
//! Nothing here decides what Doji may do: the host does (Ask and Act, the permission set, the
//! questions put to the user), exactly as it does for the API backend. A call that waits for the
//! user's answer holds its connection open until it has one, which is why there is no deadline
//! layer like the user's server has.

use crate::mcp::transport::auth::{generate_token, verifier_hex, verifiers_match};
use crate::model::mcp::BindMode;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use degenview_doji::agent::ToolHost;
use degenview_doji::chat::ToolCall;
use rmcp::RoleServer;
use rmcp::ServerHandler;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ResultType, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::Value;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The most a request body may be: a tool's arguments, which are small.
const MAX_BODY_BYTES: usize = 256 * 1024;
/// How long the server may take to come up.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

/// One chat's server. Dropping it closes the port and ends what was in flight.
pub struct ToolProxy {
    port: u16,
    token: String,
    cancel: CancellationToken,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ToolProxy {
    /// Serves `tools` on a free loopback port.
    pub fn start(tools: Arc<dyn ToolHost + Send + Sync>) -> Result<Self, String> {
        let token = generate_token().map_err(|error| error.to_string())?;
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|error| format!("Could not open a local port: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("Could not read the local port: {error}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Could not set the port up: {error}"))?;
        let cancel = CancellationToken::new();
        let (ready, started) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        let thread = {
            let cancel = cancel.clone();
            let verifier = verifier_hex(&token);
            std::thread::Builder::new()
                .name("doji-tools".into())
                .spawn(move || run(listener, port, tools, verifier, cancel, ready))
                .map_err(|error| format!("Could not start the tool server: {error}"))?
        };
        match started.recv_timeout(STARTUP_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                port,
                token,
                cancel,
                thread: Some(thread),
            }),
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(message)
            }
            Err(_) => {
                cancel.cancel();
                let _ = thread.join();
                Err("The tool server did not start".to_owned())
            }
        }
    }

    /// Where Claude Code connects.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// The token its requests carry. Handed to one process through its environment, never written
    /// anywhere.
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for ToolProxy {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    listener: TcpListener,
    port: u16,
    tools: Arc<dyn ToolHost + Send + Sync>,
    verifier: String,
    cancel: CancellationToken,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(format!("Could not start the runtime: {error}")));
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
        let app = router(
            tools,
            verifier,
            BindMode::Loopback.allowed_hosts(port),
            &cancel,
        );
        let _ = ready.send(Ok(()));
        crate::http_server::serve_with(
            listener,
            app,
            crate::http_server::ConnectionLimits::default(),
            None,
            cancel.clone(),
        )
        .await;
    });
    runtime.shutdown_background();
}

fn router(
    tools: Arc<dyn ToolHost + Send + Sync>,
    verifier: String,
    allowed_hosts: Vec<String>,
    cancel: &CancellationToken,
) -> Router {
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(allowed_hosts)
        .enforce_origin_validation()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_max_request_body_bytes(MAX_BODY_BYTES)
        .with_cancellation_token(cancel.child_token());
    let service = StreamableHttpService::new(
        move || {
            Ok(ProxyServer {
                tools: tools.clone(),
            })
        },
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new()
        .route_service("/mcp", service)
        // Nothing, not even a 404, is answered without the token.
        .layer(middleware::from_fn_with_state(
            Arc::new(verifier),
            require_token,
        ))
}

async fn require_token(
    State(verifier): State<Arc<String>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| verifier_hex(token.trim()));
    match presented {
        Some(presented) if verifiers_match(&verifier, &presented) => next.run(request).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// Ends the call in flight when the request is dropped (Claude Code hung up or stopped).
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone)]
struct ProxyServer {
    tools: Arc<dyn ToolHost + Send + Sync>,
}

impl ServerHandler for ProxyServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("doji", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self.tools.clone();
        let specs = tokio::task::spawn_blocking(move || tools.specs())
            .await
            .map_err(|_| ErrorData::internal_error("The tool list could not be read", None))?;
        let tools = specs
            .into_iter()
            .map(|spec| {
                let schema = match spec.input_schema {
                    Value::Object(object) => object,
                    _ => serde_json::Map::new(),
                };
                Tool::new(spec.name, spec.description, Arc::new(schema))
            })
            .collect();
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools,
            meta: None,
            next_cursor: None,
            // What may be called changes with the mode, at any moment.
            ttl_ms: Some(0),
            cache_scope: Some(CacheScope::Private),
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let call = ToolCall {
            id: String::new(),
            name: request.name.to_string(),
            input: Value::Object(request.arguments.unwrap_or_default()),
        };
        let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
        let flag = cancel.0.clone();
        let tools = self.tools.clone();
        let outcome = tokio::task::spawn_blocking(move || tools.run(&call, &flag))
            .await
            .map_err(|_| ErrorData::internal_error("The tool call failed", None))?;
        drop(cancel);
        let mut content = vec![ContentBlock::text(outcome.content)];
        for image in outcome.images {
            content.push(ContentBlock::image(image.data, image.media_type));
        }
        Ok(CallToolResponse::Complete(if outcome.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }))
    }
}
